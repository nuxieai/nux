//! FFI-renderer bridge: Rust `Factory`/`Renderer` implementations that forward
//! every nuxie-render-api trait call to a caller-provided C vtable.
//!
//! The C caller owns every render object it creates: each `make_*` callback
//! returns an opaque `uint64_t` handle chosen by the caller, later mutation
//! and draw callbacks receive that handle back, and the matching `release_*`
//! callback fires exactly once when the Rust side drops the object. Every
//! callback is optional (may be NULL); missing callbacks degrade to no-ops so
//! a zeroed vtable behaves like a null renderer.

use nux::render_api::{Mat2D, RawPath, RawPathRef};
use nux::{
    BlendMode, ColorInt, Factory, FillRule, ImageDecodeError, ImageSampler, RenderBuffer,
    RenderBufferFlags, RenderBufferType, RenderImage, RenderPaint, RenderPaintStyle, RenderPath,
    RenderShader, Renderer, StrokeCap, StrokeJoin,
};
use std::any::Any;
use std::ffi::c_void;
use std::rc::Rc;

/// Borrowed view of a [`RawPath`]: `verbs` holds `NuxPathVerb` values and
/// `points` holds `point_count` interleaved x,y pairs. Only valid for the
/// duration of the callback it is passed to.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxRawPathView {
    pub verbs: *const u8,
    pub verb_count: usize,
    pub points: *const f32,
    pub point_count: usize,
}

/// C mirror of [`ImageSampler`] using the `NuxImageWrap`/`NuxImageFilter`
/// enum values.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxImageSampler {
    pub wrap_x: u8,
    pub wrap_y: u8,
    pub filter: u8,
}

impl From<ImageSampler> for NuxImageSampler {
    fn from(sampler: ImageSampler) -> Self {
        Self {
            wrap_x: sampler.wrap_x as u8,
            wrap_y: sampler.wrap_y as u8,
            filter: sampler.filter as u8,
        }
    }
}

/// Caller-provided render vtable mirroring the nuxie-render-api traits.
///
/// Handles are opaque `uint64_t` values chosen by the caller; `0` is passed
/// for "no object" (for example a cleared shader). Transform arguments point
/// at six floats in `[xx, yx, xy, yy, tx, ty]` order. All callbacks may be
/// NULL.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxRenderCallbacks {
    /// Must be initialized to `sizeof(NuxRenderCallbacks)` by the caller.
    pub struct_size: u32,
    pub user_data: *mut c_void,

    // Factory calls.
    pub make_render_path:
        Option<unsafe extern "C" fn(*mut c_void, *const NuxRawPathView, u8) -> u64>,
    pub make_empty_render_path: Option<unsafe extern "C" fn(*mut c_void) -> u64>,
    pub make_render_paint: Option<unsafe extern "C" fn(*mut c_void) -> u64>,
    pub make_linear_gradient: Option<
        unsafe extern "C" fn(*mut c_void, f32, f32, f32, f32, *const u32, *const f32, usize) -> u64,
    >,
    pub make_radial_gradient: Option<
        unsafe extern "C" fn(*mut c_void, f32, f32, f32, *const u32, *const f32, usize) -> u64,
    >,
    pub make_render_buffer: Option<unsafe extern "C" fn(*mut c_void, u8, u8, usize) -> u64>,
    pub decode_image:
        Option<unsafe extern "C" fn(*mut c_void, *const u8, usize, *mut u32, *mut u32) -> u64>,

    // Object releases (paired with the factory calls above).
    pub release_render_path: Option<unsafe extern "C" fn(*mut c_void, u64)>,
    pub release_render_paint: Option<unsafe extern "C" fn(*mut c_void, u64)>,
    pub release_render_shader: Option<unsafe extern "C" fn(*mut c_void, u64)>,
    pub release_render_buffer: Option<unsafe extern "C" fn(*mut c_void, u64)>,
    pub release_render_image: Option<unsafe extern "C" fn(*mut c_void, u64)>,

    // RenderPath mutation.
    pub render_path_rewind: Option<unsafe extern "C" fn(*mut c_void, u64)>,
    pub render_path_fill_rule: Option<unsafe extern "C" fn(*mut c_void, u64, u8)>,
    pub render_path_move_to: Option<unsafe extern "C" fn(*mut c_void, u64, f32, f32)>,
    pub render_path_line_to: Option<unsafe extern "C" fn(*mut c_void, u64, f32, f32)>,
    pub render_path_cubic_to:
        Option<unsafe extern "C" fn(*mut c_void, u64, f32, f32, f32, f32, f32, f32)>,
    pub render_path_close: Option<unsafe extern "C" fn(*mut c_void, u64)>,
    pub render_path_add_raw_path:
        Option<unsafe extern "C" fn(*mut c_void, u64, *const NuxRawPathView)>,
    /// When destination and source are the same handle, the callback must
    /// snapshot the source geometry before mutating the destination.
    pub render_path_add_render_path:
        Option<unsafe extern "C" fn(*mut c_void, u64, u64, *const f32)>,
    pub render_path_add_render_path_backwards:
        Option<unsafe extern "C" fn(*mut c_void, u64, u64, *const f32)>,

    // RenderPaint mutation.
    pub render_paint_style: Option<unsafe extern "C" fn(*mut c_void, u64, u8)>,
    pub render_paint_color: Option<unsafe extern "C" fn(*mut c_void, u64, u32)>,
    pub render_paint_thickness: Option<unsafe extern "C" fn(*mut c_void, u64, f32)>,
    pub render_paint_join: Option<unsafe extern "C" fn(*mut c_void, u64, u32)>,
    pub render_paint_cap: Option<unsafe extern "C" fn(*mut c_void, u64, u32)>,
    pub render_paint_feather: Option<unsafe extern "C" fn(*mut c_void, u64, f32)>,
    pub render_paint_blend_mode: Option<unsafe extern "C" fn(*mut c_void, u64, u8)>,
    pub render_paint_shader: Option<unsafe extern "C" fn(*mut c_void, u64, u64)>,
    pub render_paint_invalidate_stroke: Option<unsafe extern "C" fn(*mut c_void, u64)>,

    // RenderBuffer unmap: receives the staged bytes for the buffer handle.
    pub render_buffer_unmap: Option<unsafe extern "C" fn(*mut c_void, u64, *const u8, usize)>,

    // Renderer calls.
    pub save: Option<unsafe extern "C" fn(*mut c_void)>,
    pub restore: Option<unsafe extern "C" fn(*mut c_void)>,
    pub transform: Option<unsafe extern "C" fn(*mut c_void, *const f32)>,
    pub draw_path: Option<unsafe extern "C" fn(*mut c_void, u64, u64)>,
    pub clip_path: Option<unsafe extern "C" fn(*mut c_void, u64)>,
    pub draw_image: Option<unsafe extern "C" fn(*mut c_void, u64, NuxImageSampler, u8, f32)>,
    #[allow(clippy::type_complexity)]
    pub draw_image_mesh: Option<
        unsafe extern "C" fn(*mut c_void, u64, NuxImageSampler, u64, u64, u64, u32, u32, u8, f32),
    >,
    pub modulate_opacity: Option<unsafe extern "C" fn(*mut c_void, f32)>,
    pub modulate_color: Option<unsafe extern "C" fn(*mut c_void, u32, u32)>,
    /// Optional appended paint transform callback. Missing callbacks retain
    /// the callback renderer's documented null-operation behavior.
    /// The six floats are borrowed only for this call, in the same order as transform.
    pub render_paint_shader_transform: Option<unsafe extern "C" fn(*mut c_void, u64, *const f32)>,
}

/// ABI-v3 prefix that every callback table must provide. Future additive tail
/// fields do not change this minimum.
pub const NUX_RENDER_CALLBACKS_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxRenderCallbacks, modulate_opacity)
        + std::mem::size_of::<Option<unsafe extern "C" fn(*mut c_void, f32)>>();

impl Default for NuxRenderCallbacks {
    /// Empty vtable: every callback NULL, which draws like a null renderer.
    fn default() -> Self {
        // SAFETY: except for `struct_size`, every field is nullable (a raw
        // pointer or `Option` of a function pointer), so the all-zero bit
        // pattern is valid.
        let mut callbacks: Self = unsafe { std::mem::zeroed() };
        callbacks.struct_size = u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX);
        callbacks
    }
}

impl NuxRenderCallbacks {
    /// Whether two callback tables address the same foreign resource domain.
    ///
    /// Descriptor address is deliberately absent: the public ABI binds that
    /// address per occurrence, while a scripted File needs one stable Factory
    /// identity. `user_data` is part of the resource domain because callback
    /// handles are opaque to Rust and may be namespaced by that context.
    #[allow(dead_code)]
    pub(crate) fn same_resource_domain(&self, other: &Self) -> bool {
        macro_rules! same_callbacks {
            ($($field:ident),+ $(,)?) => {
                true $(&& self.$field.map(|callback| callback as usize)
                    == other.$field.map(|callback| callback as usize))+
            };
        }

        self.user_data == other.user_data
            && same_callbacks!(
                make_render_path,
                make_empty_render_path,
                make_render_paint,
                make_linear_gradient,
                make_radial_gradient,
                make_render_buffer,
                decode_image,
                release_render_path,
                release_render_paint,
                release_render_shader,
                release_render_buffer,
                release_render_image,
                render_path_rewind,
                render_path_fill_rule,
                render_path_move_to,
                render_path_line_to,
                render_path_cubic_to,
                render_path_close,
                render_path_add_raw_path,
                render_path_add_render_path,
                render_path_add_render_path_backwards,
                render_paint_style,
                render_paint_color,
                render_paint_thickness,
                render_paint_join,
                render_paint_cap,
                render_paint_feather,
                render_paint_blend_mode,
                render_paint_shader,
                render_paint_invalidate_stroke,
                render_buffer_unmap,
                save,
                restore,
                transform,
                draw_path,
                clip_path,
                draw_image,
                draw_image_mesh,
                modulate_opacity,
                modulate_color,
                render_paint_shader_transform,
            )
    }
}

/// Invoke an optional callback that returns nothing.
macro_rules! call {
    ($callbacks:expr, $field:ident $(, $arg:expr)*) => {
        if let Some(callback) = $callbacks.$field {
            // SAFETY: the caller of `nux_artboard_instance_draw` guarantees
            // every non-NULL callback is valid for the duration of the draw.
            unsafe { callback($callbacks.user_data $(, $arg)*) }
        }
    };
}

/// Invoke an optional callback that returns a handle, defaulting to 0.
macro_rules! call_handle {
    ($callbacks:expr, $field:ident $(, $arg:expr)*) => {
        match $callbacks.$field {
            // SAFETY: see `call!`.
            Some(callback) => unsafe { callback($callbacks.user_data $(, $arg)*) },
            None => 0,
        }
    };
}

fn with_raw_path_view<R>(
    path: RawPathRef<'_>,
    action: impl FnOnce(*const NuxRawPathView) -> R,
) -> R {
    // SAFETY: PathVerb is #[repr(u8)], so a verb slice can be viewed as bytes.
    let verbs = path.verbs().as_ptr().cast::<u8>();
    let points = path
        .points()
        .iter()
        .flat_map(|point| [point.x, point.y])
        .collect::<Vec<f32>>();
    let view = NuxRawPathView {
        verbs,
        verb_count: path.verbs().len(),
        points: points.as_ptr(),
        point_count: path.points().len(),
    };
    action(&view)
}

fn render_path_handle(path: &dyn RenderPath) -> u64 {
    path.as_any()
        .downcast_ref::<CallbackRenderPath>()
        .map_or(0, |path| path.handle)
}

fn render_paint_handle(paint: &dyn RenderPaint) -> u64 {
    paint
        .as_any()
        .downcast_ref::<CallbackRenderPaint>()
        .map_or(0, |paint| paint.handle)
}

fn render_shader_handle(shader: Option<&dyn RenderShader>) -> u64 {
    shader
        .and_then(|shader| shader.as_any().downcast_ref::<CallbackRenderShader>())
        .map_or(0, |shader| shader.handle)
}

fn render_image_handle(image: Option<&dyn RenderImage>) -> u64 {
    image
        .and_then(|image| image.as_any().downcast_ref::<CallbackRenderImage>())
        .map_or(0, |image| image.handle)
}

fn render_buffer_handle(buffer: Option<&dyn RenderBuffer>) -> u64 {
    buffer
        .and_then(|buffer| buffer.as_any().downcast_ref::<CallbackRenderBuffer>())
        .map_or(0, |buffer| buffer.handle)
}

pub(crate) struct CallbackRenderPath {
    callbacks: NuxRenderCallbacks,
    handle: u64,
}

impl Drop for CallbackRenderPath {
    fn drop(&mut self) {
        if self.handle != 0 {
            call!(self.callbacks, release_render_path, self.handle);
        }
    }
}

impl RenderPath for CallbackRenderPath {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn rewind(&mut self) {
        call!(self.callbacks, render_path_rewind, self.handle);
    }

    fn fill_rule(&mut self, value: FillRule) {
        call!(
            self.callbacks,
            render_path_fill_rule,
            self.handle,
            value as u8
        );
    }

    fn add_render_path(&mut self, path: &dyn RenderPath, transform: Mat2D) {
        call!(
            self.callbacks,
            render_path_add_render_path,
            self.handle,
            render_path_handle(path),
            transform.0.as_ptr()
        );
    }

    fn add_render_path_self(&mut self, transform: Mat2D) {
        call!(
            self.callbacks,
            render_path_add_render_path,
            self.handle,
            self.handle,
            transform.0.as_ptr()
        );
    }

    fn add_render_path_backwards(&mut self, path: &dyn RenderPath, transform: Mat2D) {
        call!(
            self.callbacks,
            render_path_add_render_path_backwards,
            self.handle,
            render_path_handle(path),
            transform.0.as_ptr()
        );
    }

    fn add_raw_path(&mut self, path: RawPathRef<'_>) {
        with_raw_path_view(path, |view| {
            call!(self.callbacks, render_path_add_raw_path, self.handle, view);
        });
    }

    fn move_to(&mut self, x: f32, y: f32) {
        call!(self.callbacks, render_path_move_to, self.handle, x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        call!(self.callbacks, render_path_line_to, self.handle, x, y);
    }

    fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        call!(
            self.callbacks,
            render_path_cubic_to,
            self.handle,
            ox,
            oy,
            ix,
            iy,
            x,
            y
        );
    }

    fn close(&mut self) {
        call!(self.callbacks, render_path_close, self.handle);
    }
}

pub(crate) struct CallbackRenderPaint {
    callbacks: NuxRenderCallbacks,
    handle: u64,
}

impl Drop for CallbackRenderPaint {
    fn drop(&mut self) {
        if self.handle != 0 {
            call!(self.callbacks, release_render_paint, self.handle);
        }
    }
}

impl RenderPaint for CallbackRenderPaint {
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn style(&mut self, style: RenderPaintStyle) {
        let style = match style {
            RenderPaintStyle::Stroke => 0u8,
            RenderPaintStyle::Fill => 1u8,
        };
        call!(self.callbacks, render_paint_style, self.handle, style);
    }

    fn color(&mut self, value: ColorInt) {
        call!(self.callbacks, render_paint_color, self.handle, value);
    }

    fn thickness(&mut self, value: f32) {
        call!(self.callbacks, render_paint_thickness, self.handle, value);
    }

    fn join(&mut self, value: StrokeJoin) {
        call!(self.callbacks, render_paint_join, self.handle, value as u32);
    }

    fn cap(&mut self, value: StrokeCap) {
        call!(self.callbacks, render_paint_cap, self.handle, value as u32);
    }

    fn feather(&mut self, value: f32) {
        call!(self.callbacks, render_paint_feather, self.handle, value);
    }

    fn blend_mode(&mut self, value: BlendMode) {
        call!(
            self.callbacks,
            render_paint_blend_mode,
            self.handle,
            value as u8
        );
    }

    fn shader(&mut self, shader: Option<&dyn RenderShader>) {
        call!(
            self.callbacks,
            render_paint_shader,
            self.handle,
            render_shader_handle(shader)
        );
    }

    fn invalidate_stroke(&mut self) {
        call!(self.callbacks, render_paint_invalidate_stroke, self.handle);
    }
    fn shader_transform(&mut self, transform: Mat2D) {
        call!(
            self.callbacks,
            render_paint_shader_transform,
            self.handle,
            transform.0.as_ptr()
        );
    }
}

#[derive(Clone)]
pub(crate) struct CallbackRenderShader(Rc<CallbackShaderOwner>);
pub(crate) struct CallbackShaderOwner {
    callbacks: NuxRenderCallbacks,
    handle: u64,
}

impl std::ops::Deref for CallbackRenderShader {
    type Target = CallbackShaderOwner;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for CallbackShaderOwner {
    fn drop(&mut self) {
        if self.handle != 0 {
            call!(self.callbacks, release_render_shader, self.handle);
        }
    }
}

impl RenderShader for CallbackRenderShader {
    fn retain_shader(&self) -> Rc<dyn RenderShader> {
        Rc::new(self.clone())
    }
    fn shader_identity(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Clone)]
pub(crate) struct CallbackRenderImage(Rc<CallbackImageOwner>);
pub(crate) struct CallbackImageOwner {
    size_state: nux::render_api::RenderImageSizeState,
    callbacks: NuxRenderCallbacks,
    handle: u64,
    width: u32,
    height: u32,
}

impl std::ops::Deref for CallbackRenderImage {
    type Target = CallbackImageOwner;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for CallbackImageOwner {
    fn drop(&mut self) {
        if self.handle != 0 {
            call!(self.callbacks, release_render_image, self.handle);
        }
    }
}

impl RenderImage for CallbackRenderImage {
    fn image_size_state(&self) -> &nux::render_api::RenderImageSizeState {
        &self.size_state
    }
    fn retain_image(&self) -> Rc<dyn RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
    fn as_any(&self) -> &dyn Any {
        self
    }

    fn width(&self) -> u32 {
        self.size_state.visible_width(self.width)
    }

    fn height(&self) -> u32 {
        self.size_state.visible_height(self.height)
    }
}

pub(crate) struct CallbackRenderBuffer {
    callbacks: NuxRenderCallbacks,
    handle: u64,
    buffer_type: RenderBufferType,
    flags: RenderBufferFlags,
    bytes: Vec<u8>,
}

impl Drop for CallbackRenderBuffer {
    fn drop(&mut self) {
        if self.handle != 0 {
            call!(self.callbacks, release_render_buffer, self.handle);
        }
    }
}

impl RenderBuffer for CallbackRenderBuffer {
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
        call!(
            self.callbacks,
            render_buffer_unmap,
            self.handle,
            self.bytes.as_ptr(),
            self.bytes.len()
        );
    }
}

/// [`Factory`] implementation forwarding object creation to the C vtable.
pub(crate) struct CallbackFactory {
    callbacks: NuxRenderCallbacks,
}

impl CallbackFactory {
    pub(crate) fn new(callbacks: NuxRenderCallbacks) -> Self {
        Self { callbacks }
    }
}

impl Factory for CallbackFactory {
    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        let handle = call_handle!(
            self.callbacks,
            make_render_buffer,
            buffer_type as u8,
            flags as u8,
            size_in_bytes
        );
        Box::new(CallbackRenderBuffer {
            callbacks: self.callbacks,
            handle,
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
        let count = colors.len().min(stops.len());
        let handle = call_handle!(
            self.callbacks,
            make_linear_gradient,
            sx,
            sy,
            ex,
            ey,
            colors.as_ptr(),
            stops.as_ptr(),
            count
        );
        Box::new(CallbackRenderShader(Rc::new(CallbackShaderOwner {
            callbacks: self.callbacks,
            handle,
        })))
    }

    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        let count = colors.len().min(stops.len());
        let handle = call_handle!(
            self.callbacks,
            make_radial_gradient,
            cx,
            cy,
            radius,
            colors.as_ptr(),
            stops.as_ptr(),
            count
        );
        Box::new(CallbackRenderShader(Rc::new(CallbackShaderOwner {
            callbacks: self.callbacks,
            handle,
        })))
    }

    fn make_render_path(&mut self, raw_path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        let handle = with_raw_path_view(raw_path.as_ref(), |view| {
            call_handle!(self.callbacks, make_render_path, view, fill_rule as u8)
        });
        Box::new(CallbackRenderPath {
            callbacks: self.callbacks,
            handle,
        })
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        let handle = call_handle!(self.callbacks, make_empty_render_path);
        Box::new(CallbackRenderPath {
            callbacks: self.callbacks,
            handle,
        })
    }

    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        let handle = call_handle!(self.callbacks, make_render_paint);
        Box::new(CallbackRenderPaint {
            callbacks: self.callbacks,
            handle,
        })
    }

    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        let mut width = 0u32;
        let mut height = 0u32;
        let Some(decode_image) = self.callbacks.decode_image else {
            return Ok(Box::new(CallbackRenderImage(Rc::new(CallbackImageOwner {
                size_state: Default::default(),
                callbacks: self.callbacks,
                handle: 0,
                width,
                height,
            }))));
        };
        // SAFETY: Factory calls run only while the caller-owned callback table is valid.
        let handle = unsafe {
            decode_image(
                self.callbacks.user_data,
                data.as_ptr(),
                data.len(),
                &mut width,
                &mut height,
            )
        };
        if handle == 0 {
            return Err(ImageDecodeError);
        }
        Ok(Box::new(CallbackRenderImage(Rc::new(CallbackImageOwner {
            size_state: Default::default(),
            callbacks: self.callbacks,
            handle,
            width,
            height,
        }))))
    }
}

/// [`Renderer`] implementation forwarding draw calls to the C vtable.
pub(crate) struct CallbackRenderer {
    callbacks: NuxRenderCallbacks,
}

impl CallbackRenderer {
    pub(crate) fn new(callbacks: NuxRenderCallbacks) -> Self {
        Self { callbacks }
    }
}

impl Renderer for CallbackRenderer {
    fn save(&mut self) {
        call!(self.callbacks, save);
    }

    fn restore(&mut self) {
        call!(self.callbacks, restore);
    }

    fn transform(&mut self, transform: Mat2D) {
        call!(self.callbacks, transform, transform.0.as_ptr());
    }

    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        call!(
            self.callbacks,
            draw_path,
            render_path_handle(path),
            render_paint_handle(paint)
        );
    }

    fn clip_path(&mut self, path: &dyn RenderPath) {
        call!(self.callbacks, clip_path, render_path_handle(path));
    }

    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        call!(
            self.callbacks,
            draw_image,
            render_image_handle(image),
            NuxImageSampler::from(sampler),
            blend_mode as u8,
            opacity
        );
    }

    #[allow(clippy::too_many_arguments)]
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
        call!(
            self.callbacks,
            draw_image_mesh,
            render_image_handle(image),
            NuxImageSampler::from(sampler),
            render_buffer_handle(vertices),
            render_buffer_handle(uv_coords),
            render_buffer_handle(indices),
            vertex_count,
            index_count,
            blend_mode as u8,
            opacity
        );
    }

    fn modulate_opacity(&mut self, opacity: f32) {
        call!(self.callbacks, modulate_opacity, opacity);
    }

    fn modulate_color(&mut self, color: ColorInt, replace: bool) {
        call!(self.callbacks, modulate_color, color, u32::from(replace));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATH_HANDLE: u64 = 37;

    unsafe extern "C" fn capture_modulation(user_data: *mut c_void, color: u32, replace: u32) {
        // SAFETY: the test retains the capture for the callback's duration.
        unsafe { *user_data.cast::<(u32, u32)>() = (color, replace) };
    }

    unsafe extern "C" fn capture_shader_transform(
        user_data: *mut c_void,
        paint: u64,
        matrix: *const f32,
    ) {
        assert_eq!(paint, 91);
        // SAFETY: the test retains the capture and the callback borrows six floats.
        unsafe { *user_data.cast::<[f32; 6]>() = *matrix.cast::<[f32; 6]>() };
    }

    #[test]
    fn shader_transform_forwards_and_requires_its_complete_callback_tail() {
        let mut capture = [0.0f32; 6];
        let mut callbacks = NuxRenderCallbacks {
            user_data: (&mut capture as *mut [f32; 6]).cast(),
            render_paint_shader_transform: Some(capture_shader_transform),
            ..NuxRenderCallbacks::default()
        };
        let full = unsafe { crate::read_render_callbacks(&callbacks) }.unwrap();
        let mut paint = CallbackRenderPaint {
            callbacks: full,
            handle: 91,
        };
        paint.shader_transform(Mat2D([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]));
        assert_eq!(capture, [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        for size in NUX_RENDER_CALLBACKS_V3_MIN_SIZE..=std::mem::size_of::<NuxRenderCallbacks>() {
            callbacks.struct_size = size as u32;
            let prefix = unsafe { crate::read_render_callbacks(&callbacks) }.unwrap();
            assert_eq!(
                prefix.render_paint_shader_transform.is_some(),
                size == std::mem::size_of::<NuxRenderCallbacks>()
            );
        }
    }

    #[test]
    fn color_modulation_forwards_and_reads_only_complete_callback_tails() {
        let mut capture = (0u32, 0u32);
        let mut callbacks = NuxRenderCallbacks {
            user_data: (&mut capture as *mut (u32, u32)).cast(),
            modulate_color: Some(capture_modulation),
            ..NuxRenderCallbacks::default()
        };
        let full = unsafe { crate::read_render_callbacks(&callbacks) }.unwrap();
        let mut renderer = CallbackRenderer::new(full);
        renderer.modulate_color(0x80402010, true);
        assert_eq!(capture, (0x80402010, 1));
        renderer.modulate_color(0xffaabbcc, false);
        assert_eq!(capture, (0xffaabbcc, 0));
        for size in NUX_RENDER_CALLBACKS_V3_MIN_SIZE..=std::mem::size_of::<NuxRenderCallbacks>() {
            callbacks.struct_size = size as u32;
            let prefix = unsafe { crate::read_render_callbacks(&callbacks) }.unwrap();
            assert_eq!(
                prefix.modulate_color.is_some(),
                size >= std::mem::offset_of!(NuxRenderCallbacks, render_paint_shader_transform)
            );
        }
        let mut different = full;
        different.modulate_color = None;
        assert!(!full.same_resource_domain(&different));
    }

    #[derive(Default)]
    struct AppendCapture {
        destination: u64,
        source: u64,
        transform: [f32; 6],
    }

    unsafe extern "C" fn make_empty_path(_user_data: *mut c_void) -> u64 {
        PATH_HANDLE
    }

    unsafe extern "C" fn capture_append(
        user_data: *mut c_void,
        destination: u64,
        source: u64,
        transform: *const f32,
    ) {
        // SAFETY: the test owns both pointers for the duration of the callback.
        let capture = unsafe { &mut *user_data.cast::<AppendCapture>() };
        capture.destination = destination;
        capture.source = source;
        capture
            .transform
            .copy_from_slice(unsafe { std::slice::from_raw_parts(transform, 6) });
    }

    #[test]
    fn self_append_forwards_same_handle_and_original_transform() {
        let mut capture = AppendCapture::default();
        let callbacks = NuxRenderCallbacks {
            user_data: (&mut capture as *mut AppendCapture).cast::<c_void>(),
            make_empty_render_path: Some(make_empty_path),
            render_path_add_render_path: Some(capture_append),
            ..NuxRenderCallbacks::default()
        };
        let mut factory = CallbackFactory::new(callbacks);
        let mut path = factory.make_empty_render_path();
        let transform = Mat2D([2.0, 0.5, -0.25, 3.0, 5.0, 6.0]);

        path.add_render_path_self(transform);

        assert_eq!(capture.destination, PATH_HANDLE);
        assert_eq!(capture.source, PATH_HANDLE);
        assert_eq!(capture.transform, transform.0);
    }
}
