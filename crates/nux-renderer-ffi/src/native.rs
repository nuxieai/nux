use nux_render_api::{
    BlendMode, ColorInt, Factory, FillRule, ImageDecodeError, ImageSampler, Mat2D, PathVerb,
    RawPath, RawPathRef, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderImage,
    RenderPaint, RenderPaintStyle, RenderPath, RenderShader, Renderer, StrokeCap, StrokeJoin,
    Vec2D,
};
use std::any::Any;
use std::error::Error;
#[cfg(any(target_os = "macos", target_os = "emscripten"))]
use std::ffi::CStr;
use std::fmt;
#[cfg(any(target_os = "macos", target_os = "emscripten"))]
use std::os::raw::c_char;
use std::ptr::NonNull;
use std::rc::Rc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeRendererError {
    CreateContext,
    BeginFrame,
    EndFrame,
    AdapterIdentity,
    MissingRenderer,
    ReadPixels { expected: usize, actual: usize },
}

impl fmt::Display for NativeRendererError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::CreateContext => write!(f, "failed to create native renderer context"),
            Self::BeginFrame => write!(f, "failed to begin native renderer frame"),
            Self::EndFrame => write!(f, "failed to complete native renderer frame"),
            Self::AdapterIdentity => write!(f, "failed to query the native renderer adapter"),
            Self::MissingRenderer => write!(f, "native renderer frame is not open"),
            Self::ReadPixels { expected, actual } => write!(
                f,
                "native renderer returned {actual} pixel bytes, expected {expected}"
            ),
        }
    }
}

impl Error for NativeRendererError {}

pub struct FfiFactory {
    context: Rc<ContextHandle>,
    width: u32,
    height: u32,
}

#[cfg(target_os = "macos")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetalAdapterIdentity {
    pub name: String,
    pub vendor: String,
    pub device: String,
    pub driver: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FfiFrameMetrics {
    pub draw_calls: u64,
    pub logical_flushes: u64,
    pub atomic_strategy_partitions: u64,
    pub backend_work: FfiBackendWorkMetrics,
}

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FfiBackendWorkMetrics {
    pub command_encoders: u64,
    pub render_passes: u64,
    pub bind_groups_created: u64,
    pub bind_group_sets: u64,
    pub texture_bindings: u64,
    pub buffer_upload_calls: u64,
    pub buffer_upload_bytes: u64,
    pub texture_upload_calls: u64,
    pub texture_upload_bytes: u64,
    pub queue_submissions: u64,
    pub gpu_draw_calls: u64,
    pub gpu_draw_instances: u64,
    pub tessellation_spans: u64,
    pub path_patches: u64,
}

/// Keeps the pinned Dawn native archives in the final link when another Rust
/// crate calls the translated WebGPU C ABI directly. It never constructs or
/// routes through the C++ oracle.
#[cfg(all(feature = "dawn", target_os = "macos"))]
#[doc(hidden)]
#[inline(never)]
pub fn dawn_link_anchor() {
    std::hint::black_box(());
}

#[cfg(target_os = "macos")]
pub fn metal_adapter_identity() -> Result<MetalAdapterIdentity, NativeRendererError> {
    let mut identity = FfiAdapterIdentity::default();
    let ok = unsafe { ffi::rive_ffi_metal_adapter_identity(&mut identity) };
    if ok == 0 {
        return Err(NativeRendererError::AdapterIdentity);
    }
    let field = |value: &[c_char]| {
        unsafe { CStr::from_ptr(value.as_ptr()) }
            .to_string_lossy()
            .into_owned()
    };
    Ok(MetalAdapterIdentity {
        name: field(&identity.name),
        vendor: field(&identity.vendor),
        device: field(&identity.device),
        driver: field(&identity.driver),
    })
}

#[cfg(feature = "decode-oracle")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedBitmapRgba {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[cfg(feature = "decode-oracle")]
pub fn decode_bitmap_rgba(data: &[u8]) -> Option<DecodedBitmapRgba> {
    let handle = unsafe { ffi::rive_ffi_decode_bitmap_rgba(data.as_ptr(), data.len()) };
    let handle = NonNull::new(handle)?;
    let bitmap = DecodedBitmapHandle(handle);
    let width = unsafe { ffi::rive_ffi_decoded_bitmap_width(bitmap.as_ptr()) };
    let height = unsafe { ffi::rive_ffi_decoded_bitmap_height(bitmap.as_ptr()) };
    let len = usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)?;
    let mut pixels = vec![0; len];
    let actual = unsafe {
        ffi::rive_ffi_decoded_bitmap_copy_bytes(bitmap.as_ptr(), pixels.as_mut_ptr(), pixels.len())
    };
    (actual == len).then_some(DecodedBitmapRgba {
        width,
        height,
        pixels,
    })
}

#[cfg(feature = "decode-oracle")]
struct DecodedBitmapHandle(NonNull<ffi::DecodedBitmap>);

#[cfg(feature = "decode-oracle")]
impl DecodedBitmapHandle {
    fn as_ptr(&self) -> *mut ffi::DecodedBitmap {
        self.0.as_ptr()
    }
}

#[cfg(feature = "decode-oracle")]
impl Drop for DecodedBitmapHandle {
    fn drop(&mut self) {
        unsafe { ffi::rive_ffi_decoded_bitmap_delete(self.as_ptr()) };
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u32)]
pub enum FfiRenderMode {
    #[default]
    Default = 0,
    Msaa = 1,
    ClockwiseAtomic = 2,
    ClockwiseMsaa1 = 3,
    ClockwiseInkbleed = 4,
}

impl FfiFactory {
    pub fn new_null(width: u32, height: u32) -> Result<Self, NativeRendererError> {
        let context = unsafe { ffi::rive_ffi_context_make_null(width, height) };
        let context = NonNull::new(context).ok_or(NativeRendererError::CreateContext)?;
        Ok(Self {
            context: Rc::new(ContextHandle(context)),
            width,
            height,
        })
    }

    #[cfg(target_os = "macos")]
    pub fn new_metal(width: u32, height: u32) -> Result<Self, NativeRendererError> {
        let context = unsafe { ffi::rive_ffi_context_make_metal(width, height) };
        let context = NonNull::new(context).ok_or(NativeRendererError::CreateContext)?;
        Ok(Self {
            context: Rc::new(ContextHandle(context)),
            width,
            height,
        })
    }

    #[cfg(all(feature = "dawn", any(target_os = "macos", target_os = "emscripten")))]
    pub fn new_dawn(width: u32, height: u32) -> Result<Self, NativeRendererError> {
        let context = unsafe { ffi::rive_ffi_context_make_dawn(width, height) };
        let context = NonNull::new(context).ok_or(NativeRendererError::CreateContext)?;
        Ok(Self {
            context: Rc::new(ContextHandle(context)),
            width,
            height,
        })
    }

    #[cfg(all(feature = "vulkan", target_os = "macos"))]
    pub fn new_vulkan(width: u32, height: u32) -> Result<Self, NativeRendererError> {
        let context = unsafe { ffi::rive_ffi_context_make_vulkan(width, height) };
        let context = NonNull::new(context).ok_or(NativeRendererError::CreateContext)?;
        Ok(Self {
            context: Rc::new(ContextHandle(context)),
            width,
            height,
        })
    }

    #[cfg(all(feature = "webgl2", target_os = "emscripten"))]
    pub fn new_webgl2(width: u32, height: u32) -> Result<Self, NativeRendererError> {
        let context = unsafe { ffi::rive_ffi_context_make_webgl2(width, height) };
        let context = NonNull::new(context).ok_or(NativeRendererError::CreateContext)?;
        Ok(Self {
            context: Rc::new(ContextHandle(context)),
            width,
            height,
        })
    }

    #[cfg(any(target_os = "macos", target_os = "emscripten"))]
    pub fn adapter_name(&self) -> Result<String, NativeRendererError> {
        let mut name = [0 as c_char; 256];
        let required = unsafe {
            ffi::rive_ffi_context_adapter_name(self.context.as_ptr(), name.as_mut_ptr(), name.len())
        };
        if required == 0 || required >= name.len() {
            return Err(NativeRendererError::AdapterIdentity);
        }
        Ok(unsafe { CStr::from_ptr(name.as_ptr()) }
            .to_string_lossy()
            .into_owned())
    }

    pub fn begin_frame(&mut self, clear_color: ColorInt) -> Result<FfiFrame, NativeRendererError> {
        self.begin_frame_with_mode(clear_color, FfiRenderMode::Default)
    }

    pub fn begin_frame_with_mode(
        &mut self,
        clear_color: ColorInt,
        mode: FfiRenderMode,
    ) -> Result<FfiFrame, NativeRendererError> {
        self.begin_frame_with_mode_and_metrics(clear_color, mode, false)
    }

    pub fn begin_frame_with_mode_and_metrics(
        &mut self,
        clear_color: ColorInt,
        mode: FfiRenderMode,
        collect_work_metrics: bool,
    ) -> Result<FfiFrame, NativeRendererError> {
        let ok = unsafe {
            ffi::rive_ffi_context_begin_frame_mode_metrics(
                self.context.as_ptr(),
                self.width,
                self.height,
                clear_color,
                mode as u32,
                u32::from(collect_work_metrics),
            )
        };
        if ok == 0 {
            return Err(NativeRendererError::BeginFrame);
        }
        let renderer = unsafe { ffi::rive_ffi_context_renderer(self.context.as_ptr()) };
        let renderer = NonNull::new(renderer).ok_or(NativeRendererError::MissingRenderer)?;
        Ok(FfiFrame {
            context: Rc::clone(&self.context),
            renderer,
            ended: false,
            mode,
        })
    }

    pub fn read_pixels(&self) -> Result<Vec<u8>, NativeRendererError> {
        let expected = (self.width as usize)
            .saturating_mul(self.height as usize)
            .saturating_mul(4);
        let mut pixels = vec![0; expected];
        let actual = unsafe {
            ffi::rive_ffi_context_read_pixels(
                self.context.as_ptr(),
                pixels.as_mut_ptr(),
                pixels.len(),
            )
        };
        if actual != expected {
            return Err(NativeRendererError::ReadPixels { expected, actual });
        }
        Ok(pixels)
    }
}

struct ContextHandle(NonNull<ffi::Context>);

impl ContextHandle {
    fn as_ptr(&self) -> *mut ffi::Context {
        self.0.as_ptr()
    }
}

impl Drop for ContextHandle {
    fn drop(&mut self) {
        unsafe { ffi::rive_ffi_context_delete(self.as_ptr()) };
    }
}

impl Factory for FfiFactory {
    fn supports_layer_mask(&self) -> bool {
        unsafe { ffi::rive_ffi_context_supports_layer_mask(self.context.as_ptr()) }
    }
    fn make_image_mesh_instances(
        &mut self,
        count: usize,
    ) -> nux_render_api::ImageMeshInstancesHandle {
        let handle = unsafe { ffi::rive_ffi_mesh_instances_make(self.context.as_ptr(), count) };
        Rc::new(std::cell::RefCell::new(FfiMeshInstances {
            handle: non_null(handle, "rive_ffi_mesh_instances_make"),
            storage: nux_render_api::ImageMeshInstancesStorage::new(count),
        }))
    }
    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        let handle = unsafe {
            ffi::rive_ffi_make_render_buffer(
                self.context.as_ptr(),
                buffer_type as u8,
                flags as u8,
                size_in_bytes,
            )
        };
        Box::new(FfiRenderBuffer {
            handle: non_null(handle, "rive_ffi_make_render_buffer"),
            buffer_type,
            flags,
            bytes: vec![0; size_in_bytes],
        })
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
        assert_eq!(colors.len(), stops.len());
        let handle = unsafe {
            ffi::rive_ffi_make_linear_gradient(
                self.context.as_ptr(),
                sx,
                sy,
                ex,
                ey,
                colors.as_ptr(),
                stops.as_ptr(),
                colors.len(),
            )
        };
        Box::new(FfiRenderShader {
            handle: Rc::new(FfiShaderHandle(non_null(
                handle,
                "rive_ffi_make_linear_gradient",
            ))),
        })
    }

    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        assert_eq!(colors.len(), stops.len());
        let handle = unsafe {
            ffi::rive_ffi_make_radial_gradient(
                self.context.as_ptr(),
                cx,
                cy,
                radius,
                colors.as_ptr(),
                stops.as_ptr(),
                colors.len(),
            )
        };
        Box::new(FfiRenderShader {
            handle: Rc::new(FfiShaderHandle(non_null(
                handle,
                "rive_ffi_make_radial_gradient",
            ))),
        })
    }

    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        assert_eq!(colors.len(), stops.len());
        let handle = unsafe {
            ffi::rive_ffi_make_angular_gradient(
                self.context.as_ptr(),
                colors.as_ptr(),
                stops.as_ptr(),
                colors.len(),
            )
        };
        Box::new(FfiRenderShader {
            handle: Rc::new(FfiShaderHandle(non_null(
                handle,
                "rive_ffi_make_angular_gradient",
            ))),
        })
    }

    fn make_render_path(&mut self, raw_path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        let (verbs, points) = raw_path_parts(raw_path.as_ref());
        let handle = unsafe {
            ffi::rive_ffi_make_render_path(
                self.context.as_ptr(),
                verbs.as_ptr(),
                verbs.len(),
                points.as_ptr(),
                points.len(),
                fill_rule as u8,
            )
        };
        Box::new(FfiRenderPath {
            handle: non_null(handle, "rive_ffi_make_render_path"),
        })
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        let handle = unsafe { ffi::rive_ffi_make_empty_render_path(self.context.as_ptr()) };
        Box::new(FfiRenderPath {
            handle: non_null(handle, "rive_ffi_make_empty_render_path"),
        })
    }

    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        let handle = unsafe { ffi::rive_ffi_make_render_paint(self.context.as_ptr()) };
        Box::new(FfiRenderPaint {
            handle: non_null(handle, "rive_ffi_make_render_paint"),
        })
    }

    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        let handle =
            unsafe { ffi::rive_ffi_decode_image(self.context.as_ptr(), data.as_ptr(), data.len()) };
        let handle = NonNull::new(handle).ok_or(ImageDecodeError)?;
        Ok(Box::new(FfiRenderImage {
            size_state: Default::default(),
            handle: Rc::new(FfiImageHandle(handle)),
        }))
    }
}

pub struct FfiFrame {
    context: Rc<ContextHandle>,
    renderer: NonNull<ffi::Renderer>,
    ended: bool,
    mode: FfiRenderMode,
}

impl FfiFrame {
    pub fn draw_count(&self) -> u64 {
        unsafe { ffi::rive_ffi_context_draw_count(self.context.as_ptr()) }
    }

    pub fn end_with_metrics(mut self) -> Result<FfiFrameMetrics, NativeRendererError> {
        let draw_calls = self.draw_count();
        self.close_checked()?;
        let logical_flushes =
            unsafe { ffi::rive_ffi_context_logical_flush_count(self.context.as_ptr()) };
        let mut backend_work = FfiBackendWorkMetrics::default();
        unsafe {
            ffi::rive_ffi_context_backend_work_metrics(self.context.as_ptr(), &mut backend_work)
        };
        Ok(FfiFrameMetrics {
            draw_calls,
            logical_flushes,
            atomic_strategy_partitions: if self.mode == FfiRenderMode::ClockwiseAtomic {
                logical_flushes
            } else {
                0
            },
            backend_work,
        })
    }

    pub fn end(mut self) -> u64 {
        self.close()
    }

    fn close(&mut self) -> u64 {
        let count = self.draw_count();
        let _ = self.close_checked();
        count
    }

    fn close_checked(&mut self) -> Result<u64, NativeRendererError> {
        let count = self.draw_count();
        if !self.ended {
            self.ended = true;
            let succeeded = unsafe { ffi::rive_ffi_context_end_frame(self.context.as_ptr()) };
            if succeeded == 0 {
                return Err(NativeRendererError::EndFrame);
            }
        }
        Ok(count)
    }
}

impl Drop for FfiFrame {
    fn drop(&mut self) {
        self.close();
        unsafe { ffi::rive_ffi_renderer_delete(self.renderer.as_ptr()) };
    }
}

impl Renderer for FfiFrame {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: nux_render_api::LayerMaskMode,
    ) {
        unsafe {
            ffi::rive_ffi_renderer_apply_layer_mask(
                self.renderer.as_ptr(),
                mask.map(ffi_image)
                    .map(|image| image.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                sampler.as_key(),
                mode as u8,
            );
        }
    }
    fn save(&mut self) {
        unsafe { ffi::rive_ffi_renderer_save(self.renderer.as_ptr()) };
    }

    fn restore(&mut self) {
        unsafe { ffi::rive_ffi_renderer_restore(self.renderer.as_ptr()) };
    }

    fn transform(&mut self, transform: Mat2D) {
        unsafe { ffi::rive_ffi_renderer_transform(self.renderer.as_ptr(), transform.into()) };
    }

    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        unsafe {
            ffi::rive_ffi_renderer_draw_path(
                self.renderer.as_ptr(),
                ffi_path(path).handle.as_ptr(),
                ffi_paint(paint).handle.as_ptr(),
            )
        };
    }

    fn clip_path(&mut self, path: &dyn RenderPath) {
        unsafe {
            ffi::rive_ffi_renderer_clip_path(self.renderer.as_ptr(), ffi_path(path).handle.as_ptr())
        };
    }

    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &nux_render_api::StrokeParams) {
        unsafe {
            ffi::rive_ffi_renderer_clip_stroke(
                self.renderer.as_ptr(),
                ffi_path(path).handle.as_ptr(),
                params.thickness,
                params.join as u8,
                params.cap as u8,
            )
        };
    }

    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        unsafe {
            ffi::rive_ffi_renderer_draw_image(
                self.renderer.as_ptr(),
                image
                    .map(ffi_image)
                    .map(|image| image.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                sampler.as_key(),
                blend_mode as u8,
                opacity,
            )
        };
    }

    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        unsafe {
            ffi::rive_ffi_renderer_draw_image_with_additiveness(
                self.renderer.as_ptr(),
                image
                    .map(ffi_image)
                    .map(|image| image.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                sampler.as_key(),
                blend_mode as u8,
                opacity,
                additiveness,
            )
        };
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
        let instances = instances.map(|instances| instances.borrow());
        let instance_ptr = instances
            .as_ref()
            .map(|instances| {
                instances
                    .as_any()
                    .downcast_ref::<FfiMeshInstances>()
                    .expect("FFI renderer requires instances from its factory")
                    .handle
                    .as_ptr() as *const _
            })
            .unwrap_or(std::ptr::null());
        unsafe {
            ffi::rive_ffi_renderer_draw_image_mesh_instanced(
                self.renderer.as_ptr(),
                image
                    .map(ffi_image)
                    .map(|image| image.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                sampler.as_key(),
                vertices
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                uv_coords
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                indices
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                vertex_count,
                index_count,
                instance_ptr,
            )
        };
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
        unsafe {
            ffi::rive_ffi_renderer_draw_image_mesh(
                self.renderer.as_ptr(),
                image
                    .map(ffi_image)
                    .map(|image| image.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                sampler.as_key(),
                vertices
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                uv_coords
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                indices
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                vertex_count,
                index_count,
                blend_mode as u8,
                opacity,
            )
        };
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
        unsafe {
            ffi::rive_ffi_renderer_draw_image_mesh_with_additiveness(
                self.renderer.as_ptr(),
                image
                    .map(ffi_image)
                    .map(|image| image.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                sampler.as_key(),
                vertices
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                uv_coords
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                indices
                    .map(ffi_buffer)
                    .map(|buffer| buffer.handle.as_ptr())
                    .unwrap_or(std::ptr::null_mut()),
                vertex_count,
                index_count,
                blend_mode as u8,
                opacity,
                additiveness,
            )
        };
    }

    fn modulate_opacity(&mut self, opacity: f32) {
        unsafe { ffi::rive_ffi_renderer_modulate_opacity(self.renderer.as_ptr(), opacity) };
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        unsafe {
            ffi::rive_ffi_renderer_modulate_color(self.renderer.as_ptr(), color, u32::from(replace))
        };
    }
}

#[derive(Clone)]
struct FfiRenderShader {
    handle: Rc<FfiShaderHandle>,
}

struct FfiShaderHandle(NonNull<ffi::RenderShader>);
impl std::ops::Deref for FfiShaderHandle {
    type Target = NonNull<ffi::RenderShader>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for FfiShaderHandle {
    fn drop(&mut self) {
        unsafe { ffi::rive_ffi_render_shader_delete(self.0.as_ptr()) };
    }
}

impl RenderShader for FfiRenderShader {
    fn retain_shader(&self) -> Rc<dyn RenderShader> {
        Rc::new(self.clone())
    }
    fn shader_identity(&self) -> usize {
        self.handle.as_ptr() as usize
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
struct FfiRenderImage {
    size_state: nux_render_api::RenderImageSizeState,
    handle: Rc<FfiImageHandle>,
}

struct FfiImageHandle(NonNull<ffi::RenderImage>);
impl std::ops::Deref for FfiImageHandle {
    type Target = NonNull<ffi::RenderImage>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for FfiImageHandle {
    fn drop(&mut self) {
        unsafe { ffi::rive_ffi_render_image_delete(self.0.as_ptr()) };
    }
}

impl RenderImage for FfiRenderImage {
    fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
        &self.size_state
    }
    fn retain_image(&self) -> Rc<dyn RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        self.handle.as_ptr() as usize
    }
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn width(&self) -> u32 {
        self.size_state
            .visible_width(unsafe { ffi::rive_ffi_render_image_width(self.handle.as_ptr()) })
    }

    fn height(&self) -> u32 {
        self.size_state
            .visible_height(unsafe { ffi::rive_ffi_render_image_height(self.handle.as_ptr()) })
    }
}

struct FfiRenderPaint {
    handle: NonNull<ffi::RenderPaint>,
}

impl Drop for FfiRenderPaint {
    fn drop(&mut self) {
        unsafe { ffi::rive_ffi_render_paint_delete(self.handle.as_ptr()) };
    }
}

impl RenderPaint for FfiRenderPaint {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn style(&mut self, style: RenderPaintStyle) {
        let style = match style {
            RenderPaintStyle::Stroke => 0,
            RenderPaintStyle::Fill => 1,
        };
        unsafe { ffi::rive_ffi_render_paint_style(self.handle.as_ptr(), style) };
    }

    fn color(&mut self, value: ColorInt) {
        unsafe { ffi::rive_ffi_render_paint_color(self.handle.as_ptr(), value) };
    }

    fn thickness(&mut self, value: f32) {
        unsafe { ffi::rive_ffi_render_paint_thickness(self.handle.as_ptr(), value) };
    }

    fn join(&mut self, value: StrokeJoin) {
        unsafe { ffi::rive_ffi_render_paint_join(self.handle.as_ptr(), value as u32) };
    }

    fn cap(&mut self, value: StrokeCap) {
        unsafe { ffi::rive_ffi_render_paint_cap(self.handle.as_ptr(), value as u32) };
    }

    fn feather(&mut self, value: f32) {
        unsafe { ffi::rive_ffi_render_paint_feather(self.handle.as_ptr(), value) };
    }
    fn additiveness(&mut self, value: f32) {
        unsafe { ffi::rive_ffi_render_paint_additiveness(self.handle.as_ptr(), value) };
    }

    fn blend_mode(&mut self, value: BlendMode) {
        unsafe { ffi::rive_ffi_render_paint_blend_mode(self.handle.as_ptr(), value as u8) };
    }

    fn shader(&mut self, shader: Option<&dyn RenderShader>) {
        let shader = shader
            .map(ffi_shader)
            .map(|shader| shader.handle.as_ptr())
            .unwrap_or(std::ptr::null_mut());
        unsafe { ffi::rive_ffi_render_paint_shader(self.handle.as_ptr(), shader) };
    }

    fn invalidate_stroke(&mut self) {
        unsafe { ffi::rive_ffi_render_paint_invalidate_stroke(self.handle.as_ptr()) };
    }
    fn shader_transform(&mut self, transform: Mat2D) {
        unsafe {
            ffi::rive_ffi_render_paint_shader_transform(self.handle.as_ptr(), transform.0.as_ptr())
        };
    }
}

struct FfiRenderPath {
    handle: NonNull<ffi::RenderPath>,
}

impl Drop for FfiRenderPath {
    fn drop(&mut self) {
        unsafe { ffi::rive_ffi_render_path_delete(self.handle.as_ptr()) };
    }
}

impl RenderPath for FfiRenderPath {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn rewind(&mut self) {
        unsafe { ffi::rive_ffi_render_path_rewind(self.handle.as_ptr()) };
    }

    fn fill_rule(&mut self, value: FillRule) {
        unsafe { ffi::rive_ffi_render_path_fill_rule(self.handle.as_ptr(), value as u8) };
    }

    fn add_render_path(&mut self, path: &dyn RenderPath, transform: Mat2D) {
        unsafe {
            ffi::rive_ffi_render_path_add_render_path(
                self.handle.as_ptr(),
                ffi_path(path).handle.as_ptr(),
                transform.into(),
            )
        };
    }

    fn add_render_path_self(&mut self, transform: Mat2D) {
        unsafe {
            ffi::rive_ffi_render_path_add_render_path(
                self.handle.as_ptr(),
                self.handle.as_ptr(),
                transform.into(),
            )
        };
    }

    fn add_render_path_backwards(&mut self, path: &dyn RenderPath, transform: Mat2D) {
        unsafe {
            ffi::rive_ffi_render_path_add_render_path_backwards(
                self.handle.as_ptr(),
                ffi_path(path).handle.as_ptr(),
                transform.into(),
            )
        };
    }

    fn add_raw_path(&mut self, path: RawPathRef<'_>) {
        let (verbs, points) = raw_path_parts(path);
        unsafe {
            ffi::rive_ffi_render_path_add_raw_path(
                self.handle.as_ptr(),
                verbs.as_ptr(),
                verbs.len(),
                points.as_ptr(),
                points.len(),
            )
        };
    }

    fn move_to(&mut self, x: f32, y: f32) {
        unsafe { ffi::rive_ffi_render_path_move_to(self.handle.as_ptr(), x, y) };
    }

    fn line_to(&mut self, x: f32, y: f32) {
        unsafe { ffi::rive_ffi_render_path_line_to(self.handle.as_ptr(), x, y) };
    }

    fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        unsafe { ffi::rive_ffi_render_path_cubic_to(self.handle.as_ptr(), ox, oy, ix, iy, x, y) };
    }

    fn close(&mut self) {
        unsafe { ffi::rive_ffi_render_path_close(self.handle.as_ptr()) };
    }
}

struct FfiRenderBuffer {
    handle: NonNull<ffi::RenderBuffer>,
    buffer_type: RenderBufferType,
    flags: RenderBufferFlags,
    bytes: Vec<u8>,
}

/// One persistent upstream resource. Draws retain its C++ rcp; edits keep its
/// source edit counter live across recording and flush, not a per-draw copy.
struct FfiMeshInstances {
    handle: NonNull<ffi::MeshInstances>,
    storage: nux_render_api::ImageMeshInstancesStorage,
}
impl Drop for FfiMeshInstances {
    fn drop(&mut self) {
        unsafe { ffi::rive_ffi_mesh_instances_delete(self.handle.as_ptr()) };
    }
}
impl nux_render_api::ImageMeshInstances for FfiMeshInstances {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn instance_data(&self) -> &[nux_render_api::ImageMeshInstanceData] {
        self.storage.instance_data()
    }
    fn edit(&mut self, count: Option<usize>) -> &mut [nux_render_api::ImageMeshInstanceData] {
        unsafe {
            ffi::rive_ffi_mesh_instances_edit(
                self.handle.as_ptr(),
                i32::from(count.is_some()),
                count.unwrap_or(0),
            )
        };
        self.storage.edit(count)
    }
    fn end_edit(&mut self) {
        // Explicit scalar ABI avoids imposing C++ Mat2D layout on Rust.
        let mut data = Vec::with_capacity(self.storage.count() * 12);
        for instance in self.storage.instance_data() {
            data.extend(instance.transform.0);
            data.extend(instance.uv_translate);
            data.extend(instance.uv_scale);
            data.extend([instance.opacity, instance.additiveness]);
        }
        unsafe { ffi::rive_ffi_mesh_instances_end_edit(self.handle.as_ptr(), data.as_ptr()) };
        self.storage.end_edit();
    }
    fn edit_count(&self) -> usize {
        self.storage.edit_count()
    }
    fn is_editing(&self) -> bool {
        self.storage.is_editing()
    }
}

impl Drop for FfiRenderBuffer {
    fn drop(&mut self) {
        unsafe { ffi::rive_ffi_render_buffer_delete(self.handle.as_ptr()) };
    }
}

impl RenderBuffer for FfiRenderBuffer {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn buffer_type(&self) -> RenderBufferType {
        self.buffer_type
    }

    fn flags(&self) -> RenderBufferFlags {
        self.flags
    }

    fn size_in_bytes(&self) -> usize {
        self.bytes.len()
    }

    fn map_mut(&mut self) -> &mut [u8] {
        &mut self.bytes
    }

    fn unmap(&mut self) {
        unsafe {
            ffi::rive_ffi_render_buffer_write(
                self.handle.as_ptr(),
                self.bytes.as_ptr(),
                self.bytes.len(),
            )
        };
    }
}

fn raw_path_parts(path: RawPathRef<'_>) -> (Vec<u8>, Vec<FfiVec2D>) {
    (
        path.verbs().iter().map(|verb| *verb as u8).collect(),
        path.points().iter().copied().map(Into::into).collect(),
    )
}

fn non_null<T>(ptr: *mut T, function: &str) -> NonNull<T> {
    NonNull::new(ptr).unwrap_or_else(|| panic!("{function} returned null"))
}

fn ffi_shader(shader: &dyn RenderShader) -> &FfiRenderShader {
    shader
        .as_any()
        .downcast_ref::<FfiRenderShader>()
        .expect("nuxie-renderer-ffi requires FfiRenderShader")
}

fn ffi_image(image: &dyn RenderImage) -> &FfiRenderImage {
    image
        .as_any()
        .downcast_ref::<FfiRenderImage>()
        .expect("nuxie-renderer-ffi requires FfiRenderImage")
}

fn ffi_paint(paint: &dyn RenderPaint) -> &FfiRenderPaint {
    paint
        .as_any()
        .downcast_ref::<FfiRenderPaint>()
        .expect("nuxie-renderer-ffi requires FfiRenderPaint")
}

fn ffi_path(path: &dyn RenderPath) -> &FfiRenderPath {
    path.as_any()
        .downcast_ref::<FfiRenderPath>()
        .expect("nuxie-renderer-ffi requires FfiRenderPath")
}

fn ffi_buffer(buffer: &dyn RenderBuffer) -> &FfiRenderBuffer {
    buffer
        .as_any()
        .downcast_ref::<FfiRenderBuffer>()
        .expect("nuxie-renderer-ffi requires FfiRenderBuffer")
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FfiVec2D {
    x: f32,
    y: f32,
}

impl From<Vec2D> for FfiVec2D {
    fn from(value: Vec2D) -> Self {
        Self {
            x: value.x,
            y: value.y,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FfiMat2D {
    values: [f32; 6],
}

#[cfg(target_os = "macos")]
#[repr(C)]
struct FfiAdapterIdentity {
    name: [c_char; 256],
    vendor: [c_char; 64],
    device: [c_char; 64],
    driver: [c_char; 256],
}

#[cfg(target_os = "macos")]
impl Default for FfiAdapterIdentity {
    fn default() -> Self {
        Self {
            name: [0; 256],
            vendor: [0; 64],
            device: [0; 64],
            driver: [0; 256],
        }
    }
}

impl From<Mat2D> for FfiMat2D {
    fn from(value: Mat2D) -> Self {
        Self { values: value.0 }
    }
}

mod ffi {
    #[cfg(target_os = "macos")]
    use super::FfiAdapterIdentity;
    use super::{FfiBackendWorkMetrics, FfiMat2D, FfiVec2D};
    use std::ffi::c_void;

    pub type Context = c_void;
    pub type Renderer = c_void;
    pub type RenderPath = c_void;
    pub type RenderPaint = c_void;
    pub type RenderShader = c_void;
    pub type RenderImage = c_void;
    #[cfg(feature = "decode-oracle")]
    pub type DecodedBitmap = c_void;
    pub type RenderBuffer = c_void;
    pub type MeshInstances = c_void;

    unsafe extern "C" {
        pub fn rive_ffi_mesh_instances_make(
            context: *mut Context,
            count: usize,
        ) -> *mut MeshInstances;
        pub fn rive_ffi_mesh_instances_delete(instances: *mut MeshInstances);
        pub fn rive_ffi_mesh_instances_edit(
            instances: *mut MeshInstances,
            resize: i32,
            count: usize,
        );
        pub fn rive_ffi_mesh_instances_end_edit(instances: *mut MeshInstances, data: *const f32);
        pub fn rive_ffi_renderer_draw_image_mesh_instanced(
            renderer: *mut Renderer,
            image: *const RenderImage,
            sampler: u8,
            vertices: *const RenderBuffer,
            uv_coords: *const RenderBuffer,
            indices: *const RenderBuffer,
            vertex_count: u32,
            index_count: u32,
            instances: *const MeshInstances,
        );
        pub fn rive_ffi_context_make_null(width: u32, height: u32) -> *mut Context;
        pub fn rive_ffi_context_make_metal(width: u32, height: u32) -> *mut Context;
        #[cfg(all(feature = "dawn", any(target_os = "macos", target_os = "emscripten")))]
        pub fn rive_ffi_context_make_dawn(width: u32, height: u32) -> *mut Context;
        #[cfg(all(feature = "vulkan", target_os = "macos"))]
        pub fn rive_ffi_context_make_vulkan(width: u32, height: u32) -> *mut Context;
        #[cfg(all(feature = "webgl2", target_os = "emscripten"))]
        pub fn rive_ffi_context_make_webgl2(width: u32, height: u32) -> *mut Context;
        pub fn rive_ffi_context_delete(context: *mut Context);
        pub fn rive_ffi_context_begin_frame_mode_metrics(
            context: *mut Context,
            width: u32,
            height: u32,
            clear_color: u32,
            mode: u32,
            collect_work_metrics: u32,
        ) -> i32;
        pub fn rive_ffi_context_end_frame(context: *mut Context) -> i32;
        pub fn rive_ffi_context_read_pixels(
            context: *mut Context,
            out: *mut u8,
            len: usize,
        ) -> usize;
        pub fn rive_ffi_context_draw_count(context: *mut Context) -> u64;
        pub fn rive_ffi_context_logical_flush_count(context: *mut Context) -> u64;
        pub fn rive_ffi_context_backend_work_metrics(
            context: *mut Context,
            out: *mut FfiBackendWorkMetrics,
        );
        #[cfg(any(target_os = "macos", target_os = "emscripten"))]
        pub fn rive_ffi_context_adapter_name(
            context: *mut Context,
            out: *mut std::os::raw::c_char,
            len: usize,
        ) -> usize;
        #[cfg(target_os = "macos")]
        pub fn rive_ffi_metal_adapter_identity(identity: *mut FfiAdapterIdentity) -> i32;
        pub fn rive_ffi_context_renderer(context: *mut Context) -> *mut Renderer;
        pub fn rive_ffi_renderer_delete(renderer: *mut Renderer);

        pub fn rive_ffi_make_linear_gradient(
            context: *mut Context,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: *const u32,
            stops: *const f32,
            count: usize,
        ) -> *mut RenderShader;
        pub fn rive_ffi_make_radial_gradient(
            context: *mut Context,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: *const u32,
            stops: *const f32,
            count: usize,
        ) -> *mut RenderShader;
        pub fn rive_ffi_make_angular_gradient(
            context: *mut Context,
            colors: *const u32,
            stops: *const f32,
            count: usize,
        ) -> *mut RenderShader;
        pub fn rive_ffi_render_shader_delete(shader: *mut RenderShader);

        pub fn rive_ffi_make_render_path(
            context: *mut Context,
            verbs: *const u8,
            verb_count: usize,
            points: *const FfiVec2D,
            point_count: usize,
            fill_rule: u8,
        ) -> *mut RenderPath;
        pub fn rive_ffi_make_empty_render_path(context: *mut Context) -> *mut RenderPath;
        pub fn rive_ffi_render_path_delete(path: *mut RenderPath);
        pub fn rive_ffi_render_path_rewind(path: *mut RenderPath);
        pub fn rive_ffi_render_path_fill_rule(path: *mut RenderPath, fill_rule: u8);
        pub fn rive_ffi_render_path_add_render_path(
            path: *mut RenderPath,
            source: *mut RenderPath,
            transform: FfiMat2D,
        );
        pub fn rive_ffi_render_path_add_render_path_backwards(
            path: *mut RenderPath,
            source: *mut RenderPath,
            transform: FfiMat2D,
        );
        pub fn rive_ffi_render_path_add_raw_path(
            path: *mut RenderPath,
            verbs: *const u8,
            verb_count: usize,
            points: *const FfiVec2D,
            point_count: usize,
        );
        pub fn rive_ffi_render_path_move_to(path: *mut RenderPath, x: f32, y: f32);
        pub fn rive_ffi_render_path_line_to(path: *mut RenderPath, x: f32, y: f32);
        pub fn rive_ffi_render_path_cubic_to(
            path: *mut RenderPath,
            ox: f32,
            oy: f32,
            ix: f32,
            iy: f32,
            x: f32,
            y: f32,
        );
        pub fn rive_ffi_render_path_close(path: *mut RenderPath);

        pub fn rive_ffi_make_render_paint(context: *mut Context) -> *mut RenderPaint;
        pub fn rive_ffi_render_paint_delete(paint: *mut RenderPaint);
        pub fn rive_ffi_render_paint_style(paint: *mut RenderPaint, style: u8);
        pub fn rive_ffi_render_paint_color(paint: *mut RenderPaint, color: u32);
        pub fn rive_ffi_render_paint_thickness(paint: *mut RenderPaint, thickness: f32);
        pub fn rive_ffi_render_paint_join(paint: *mut RenderPaint, join: u32);
        pub fn rive_ffi_render_paint_cap(paint: *mut RenderPaint, cap: u32);
        pub fn rive_ffi_render_paint_feather(paint: *mut RenderPaint, feather: f32);
        pub fn rive_ffi_render_paint_additiveness(paint: *mut RenderPaint, additiveness: f32);
        pub fn rive_ffi_render_paint_blend_mode(paint: *mut RenderPaint, blend_mode: u8);
        pub fn rive_ffi_render_paint_shader(paint: *mut RenderPaint, shader: *mut RenderShader);
        pub fn rive_ffi_render_paint_shader_transform(
            paint: *mut RenderPaint,
            transform: *const f32,
        );
        pub fn rive_ffi_render_paint_invalidate_stroke(paint: *mut RenderPaint);

        pub fn rive_ffi_decode_image(
            context: *mut Context,
            bytes: *const u8,
            len: usize,
        ) -> *mut RenderImage;
        pub fn rive_ffi_render_image_delete(image: *mut RenderImage);
        pub fn rive_ffi_render_image_width(image: *mut RenderImage) -> u32;
        pub fn rive_ffi_render_image_height(image: *mut RenderImage) -> u32;
        #[cfg(feature = "decode-oracle")]
        pub fn rive_ffi_decode_bitmap_rgba(bytes: *const u8, len: usize) -> *mut DecodedBitmap;
        #[cfg(feature = "decode-oracle")]
        pub fn rive_ffi_decoded_bitmap_delete(bitmap: *mut DecodedBitmap);
        #[cfg(feature = "decode-oracle")]
        pub fn rive_ffi_decoded_bitmap_width(bitmap: *mut DecodedBitmap) -> u32;
        #[cfg(feature = "decode-oracle")]
        pub fn rive_ffi_decoded_bitmap_height(bitmap: *mut DecodedBitmap) -> u32;
        #[cfg(feature = "decode-oracle")]
        pub fn rive_ffi_decoded_bitmap_copy_bytes(
            bitmap: *mut DecodedBitmap,
            out: *mut u8,
            len: usize,
        ) -> usize;

        pub fn rive_ffi_make_render_buffer(
            context: *mut Context,
            buffer_type: u8,
            flags: u8,
            size_in_bytes: usize,
        ) -> *mut RenderBuffer;
        pub fn rive_ffi_render_buffer_delete(buffer: *mut RenderBuffer);
        pub fn rive_ffi_render_buffer_write(
            buffer: *mut RenderBuffer,
            bytes: *const u8,
            len: usize,
        );

        pub fn rive_ffi_renderer_save(renderer: *mut Renderer);
        pub fn rive_ffi_renderer_restore(renderer: *mut Renderer);
        pub fn rive_ffi_renderer_transform(renderer: *mut Renderer, transform: FfiMat2D);
        pub fn rive_ffi_renderer_draw_path(
            renderer: *mut Renderer,
            path: *mut RenderPath,
            paint: *mut RenderPaint,
        );
        pub fn rive_ffi_renderer_clip_path(renderer: *mut Renderer, path: *mut RenderPath);
        pub fn rive_ffi_renderer_clip_stroke(
            renderer: *mut Renderer,
            path: *mut RenderPath,
            thickness: f32,
            join: u8,
            cap: u8,
        );
        pub fn rive_ffi_renderer_draw_image(
            renderer: *mut Renderer,
            image: *mut RenderImage,
            sampler: u8,
            blend_mode: u8,
            opacity: f32,
        );
        pub fn rive_ffi_renderer_apply_layer_mask(
            renderer: *mut Renderer,
            mask: *mut RenderImage,
            sampler: u8,
            mode: u8,
        );
        pub fn rive_ffi_context_supports_layer_mask(context: *const Context) -> bool;

        pub fn rive_ffi_renderer_draw_image_with_additiveness(
            renderer: *mut Renderer,
            image: *mut RenderImage,
            sampler: u8,
            blend_mode: u8,
            opacity: f32,
            additiveness: f32,
        );
        pub fn rive_ffi_renderer_draw_image_mesh(
            renderer: *mut Renderer,
            image: *mut RenderImage,
            sampler: u8,
            vertices: *mut RenderBuffer,
            uv_coords: *mut RenderBuffer,
            indices: *mut RenderBuffer,
            vertex_count: u32,
            index_count: u32,
            blend_mode: u8,
            opacity: f32,
        );

        pub fn rive_ffi_renderer_draw_image_mesh_with_additiveness(
            renderer: *mut Renderer,
            image: *mut RenderImage,
            sampler: u8,
            vertices: *mut RenderBuffer,
            uv_coords: *mut RenderBuffer,
            indices: *mut RenderBuffer,
            vertex_count: u32,
            index_count: u32,
            blend_mode: u8,
            opacity: f32,
            additiveness: f32,
        );
        pub fn rive_ffi_renderer_modulate_opacity(renderer: *mut Renderer, opacity: f32);
        pub fn rive_ffi_renderer_modulate_color(renderer: *mut Renderer, color: u32, replace: u32);
    }
}

#[allow(dead_code)]
fn _path_verb_values_are_cxx_compatible() {
    let _ = PathVerb::Move as u8;
}
