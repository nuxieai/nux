//! Shared public-seam adapter for the mechanically translated render contexts.
//!
//! Native device discovery, targets, submission, and readback remain owned by
//! each concrete backend. This module only adapts the pinned generic
//! `RenderContext -> RiveRenderFactory -> RiveRenderer` chain to
//! `nux-render-api`.

use std::any::Any;
use std::cell::{Cell, RefCell};
#[cfg(all(
    feature = "rive-decoders",
    feature = "software-decoders",
    not(target_vendor = "apple")
))]
use std::io::Cursor;
use std::pin::Pin;
use std::rc::Rc;

use nux_render_api::{
    BlendMode, ColorInt, Factory, FillRule, GpuCanvasError, GpuCanvasPipelineShaders,
    GpuCanvasPlan, GpuCanvasShader, GpuCanvasShaderArtifact, GpuCanvasShaderProfile,
    ImageDecodeError, ImageSampler, Mat2D, RawPath, RenderBuffer, RenderBufferFlags,
    RenderBufferType, RenderCanvas as RenderCanvasContract, RenderCanvasError, RenderCanvasFrame,
    RenderGpuCanvasShader, RenderImage, RenderPaint, RenderPath, RenderShader, Renderer,
};
use std::sync::Arc;

use crate::mechanical_port::source::include::rive::gpu_texture_format_hpp::GPUTextureFormat;
use crate::mechanical_port::source::include::rive::refcnt_hpp::{make_rcp, rcp};
use crate::mechanical_port::source::include::rive::renderer_hpp::RendererContract;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_canvas_hpp::RenderCanvas as SourceRenderCanvas;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    FrameDescriptor, RenderContext,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_buffer_hpp::{
    RenderResourceDomain, RiveRenderBufferHandle,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::{
    RiveRenderImage, RiveRenderImageHandle,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_paint_hpp::RiveRenderPaintHandle;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_renderer_hpp::RiveRenderer;
#[cfg(any(
    all(
        feature = "native-webgpu-experimental",
        target_arch = "wasm32",
        target_os = "unknown"
    ),
    all(feature = "native-vulkan-experimental", target_os = "android")
))]
use crate::mechanical_port::source::renderer::include::rive::renderer::texture_hpp::Texture as GpuTexture;
use crate::mechanical_port::source::renderer::src::rive_render_path_hpp::RiveRenderPathHandle;
use crate::{RenderMode, RendererError};

mod ore_context_owner;
use ore_context_owner::OreContextOwnerCache;

/// Shared renderer projection used when a product adapter owns an exact
/// `RiveRenderer` outside the primary onscreen frame wrapper (notably a Lua
/// RenderCanvas frame).
pub(crate) struct ExactSourceRendererAdapter {
    renderer: RiveRenderer,
    resource_domain: RenderResourceDomain,
}

impl ExactSourceRendererAdapter {
    /// # Safety
    /// The context must outlive this adapter and remain in one begun frame
    /// until the adapter is dropped or its owning frame is finished.
    pub(crate) unsafe fn new(
        context: &mut RenderContext,
        resource_domain: RenderResourceDomain,
    ) -> Self {
        Self {
            renderer: unsafe { RiveRenderer::new_from_context(context) },
            resource_domain,
        }
    }
}

impl Renderer for ExactSourceRendererAdapter {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: nux_render_api::LayerMaskMode,
    ) {
        let Some(image) =
            mask.and_then(|image| image.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::applyLayerMask(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                mode,
            );
        }
    }
    fn save(&mut self) {
        <RiveRenderer as RendererContract>::save(&mut self.renderer);
    }

    fn restore(&mut self) {
        <RiveRenderer as RendererContract>::restore(&mut self.renderer);
    }

    fn transform(&mut self, transform: Mat2D) {
        <RiveRenderer as RendererContract>::transform(&mut self.renderer, &transform);
    }

    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        let Some(paint) = paint.as_any().downcast_ref::<RiveRenderPaintHandle>() else {
            return;
        };
        let Some(paint) = paint.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawPath(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
                paint as *const _ as *mut _,
            );
        }
    }

    fn clip_path(&mut self, path: &dyn RenderPath) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::clipPath(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
            );
        }
    }

    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &nux_render_api::StrokeParams) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::clipStroke(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
                params,
            );
        }
    }

    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawImage(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                blend_mode,
                opacity,
            );
        }
    }

    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawImageWithAdditiveness(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                blend_mode,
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
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMesh(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                blend_mode,
                opacity,
            );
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
        instances: Option<&nux_render_api::ImageMeshInstancesHandle>,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMeshInstanced(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                instances,
            );
        }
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
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMeshWithAdditiveness(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                blend_mode,
                opacity,
                additiveness,
            );
        }
    }

    fn modulate_opacity(&mut self, opacity: f32) {
        <RiveRenderer as RendererContract>::modulateOpacity(&mut self.renderer, opacity);
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        <RiveRenderer as RendererContract>::modulateColor(&mut self.renderer, color, replace);
    }

    fn current_transform(&self) -> Option<Mat2D> {
        let mut out = Mat2D::IDENTITY;
        <RiveRenderer as RendererContract>::currentTransform(&self.renderer, &mut out)
            .then_some(out)
    }

    fn current_modulated_opacity(&self) -> Option<f32> {
        let mut out = 1.0;
        <RiveRenderer as RendererContract>::currentModulatedOpacity(&self.renderer, &mut out)
            .then_some(out)
    }
}

#[cfg(feature = "rive-decoders")]
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    BitmapDecodeResult, BitmapDecoderContract, BitmapPixelFormat,
};

#[cfg(feature = "rive-decoders")]
struct ExactBitmapDecoder;

#[cfg(all(
    feature = "rive-decoders",
    feature = "software-decoders",
    not(target_vendor = "apple")
))]
fn decode_source_png(encoded: &[u8]) -> Option<BitmapDecodeResult> {
    let mut decoder = png::Decoder::new(Cursor::new(encoded));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut decoded = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut decoded).ok()?;
    decoded.truncate(info.buffer_size());
    let mut bytes = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => decoded,
        (png::ColorType::Rgb, png::BitDepth::Eight) => decoded
            .chunks_exact(3)
            .flat_map(|rgb| [rgb[0], rgb[1], rgb[2], 255])
            .collect(),
        (png::ColorType::Grayscale, png::BitDepth::Eight) => decoded
            .into_iter()
            .flat_map(|gray| [gray, gray, gray, 255])
            .collect(),
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => decoded
            .chunks_exact(2)
            .flat_map(|gray_alpha| [gray_alpha[0], gray_alpha[0], gray_alpha[0], gray_alpha[1]])
            .collect(),
        _ => return None,
    };
    for pixel in bytes.chunks_exact_mut(4) {
        let alpha = u16::from(pixel[3]);
        for channel in &mut pixel[..3] {
            *channel = ((u16::from(*channel) * alpha + 127) / 255) as u8;
        }
    }
    Some(BitmapDecodeResult {
        width: info.width,
        height: info.height,
        pixel_format: BitmapPixelFormat::rgbaPremul,
        bytes,
    })
}

#[cfg(feature = "rive-decoders")]
impl BitmapDecoderContract for ExactBitmapDecoder {
    fn decodeBitmap(&mut self, encoded: &[u8]) -> Option<BitmapDecodeResult> {
        #[cfg(all(feature = "software-decoders", not(target_vendor = "apple")))]
        if encoded.starts_with(b"\x89PNG\r\n\x1a\n") {
            return decode_source_png(encoded);
        }
        let decoded = nux_image_codec::decode_image_rgba(encoded)?;
        Some(BitmapDecodeResult {
            width: decoded.width,
            height: decoded.height,
            pixel_format: BitmapPixelFormat::rgbaPremul,
            bytes: decoded.pixels,
        })
    }

    fn convertToRGBAPremul(&mut self, bitmap: &mut BitmapDecodeResult) {
        bitmap.pixel_format = BitmapPixelFormat::rgbaPremul;
    }
}

#[cfg(feature = "rive-decoders")]
pub(crate) fn install_bitmap_decoder(mut context: Pin<&mut RenderContext>) {
    unsafe { Pin::get_unchecked_mut(context.as_mut()) }
        .installBitmapDecoder(Box::new(ExactBitmapDecoder));
}

pub(crate) trait ExactSourceBackend: 'static {
    fn ore_target_desc(&self) -> nux_ore_metal::context::TargetDesc {
        Default::default()
    }
    fn ore_render_target(&mut self) -> Option<nux_ore_metal::context::RenderTargetInfo> {
        None
    }
    fn set_target_preserved(&mut self, _preserved: bool) {}
    fn context_mut(&mut self) -> Pin<&mut RenderContext>;
    fn resize(&mut self, _width: u32, _height: u32) -> Result<(), RendererError> {
        Err(RendererError::Unsupported("backend target resize"))
    }
    fn begin_frame(&mut self, clear_color: u32, mode: RenderMode) -> Result<u64, RendererError>;
    fn finish_frame(&mut self, frame_number: u64) -> Result<Vec<u8>, RendererError>;
    fn finish_frame_without_readback(&mut self, frame_number: u64) -> Result<(), RendererError> {
        self.finish_frame(frame_number).map(drop)
    }
    fn abort_frame(&mut self);

    /// Flushes and suspends an active screen pass while keeping the acquired surface target
    /// alive so an immediate offscreen `RenderCanvas` pass can execute on the same context.
    /// Returns `Ok(true)` if an active screen pass was suspended, or `Ok(false)` when idle.
    fn suspend_screen_frame(&mut self) -> Result<bool, RendererError> {
        Ok(false)
    }

    /// Reopens a suspended screen pass onto the same surface target preserving prior pixels.
    fn resume_screen_frame(&mut self) -> Result<(), RendererError> {
        Ok(())
    }

    /// Restore backend state after a deferred ORE stream has executed inside
    /// an otherwise active presentation frame.
    fn after_deferred_ore_frame(&mut self) {}

    /// Ensures backend graphics state is ready before beginning a 2D pass.
    fn prepare_for_2d_begin(&mut self) {}

    /// Ensures backend graphics state is scrubbed after any inline ORE pass
    /// before flushing a 2D pass.
    fn prepare_for_2d_flush(&mut self) {}

    /// Reserves a non-zero `(current_frame_number, safe_frame_number)` serial
    /// pair for a standalone offscreen canvas flush whose caller passed
    /// default/zero flush serials. Backends whose `GPUResourceManager` reclaims
    /// caught-up frames immediately must advance `current > safe` before
    /// recording so temporary pass resources stay alive until submission.
    fn prepare_standalone_canvas_flush(&mut self) -> Result<(u64, u64), RendererError> {
        Ok((0, 0))
    }

    /// Invoked after `RenderContext::scrubStateAfterOreExecutable` completes.
    fn on_scrubbed_state_after_ore(&mut self) {}

    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        GpuCanvasShaderProfile::WebGpu
    }

    fn make_gpu_canvas_shader_artifact(
        &mut self,
        _artifact: &GpuCanvasShaderArtifact,
        _execution_anchor: Rc<dyn Any>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        Err(GpuCanvasError::unsupported())
    }

    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        _prepared: &Arc<dyn RenderGpuCanvasShader>,
        _execution_anchor: Rc<dyn Any>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        Err(GpuCanvasError::unsupported())
    }

    fn make_gpu_canvas_image_with_pipelines(
        &mut self,
        _pipelines: &[GpuCanvasPipelineShaders],
        _plan: &GpuCanvasPlan,
        _execution_anchor: Rc<dyn Any>,
    ) -> Result<RiveRenderImageHandle, GpuCanvasError> {
        Err(GpuCanvasError::unsupported())
    }
}

pub(crate) struct ExactSourceFactoryCore<B: ExactSourceBackend> {
    backend: Rc<RefCell<B>>,
    resource_domain: RenderResourceDomain,
    ore_owner_cache: OreContextOwnerCache,
    render_frame_id: Rc<Cell<u64>>,
}

impl<B: ExactSourceBackend> Clone for ExactSourceFactoryCore<B> {
    fn clone(&self) -> Self {
        Self {
            backend: self.backend.clone(),
            resource_domain: self.resource_domain.clone(),
            ore_owner_cache: self.ore_owner_cache.clone(),
            render_frame_id: Rc::clone(&self.render_frame_id),
        }
    }
}

impl<B: ExactSourceBackend> ExactSourceFactoryCore<B> {
    pub(crate) fn new(backend: B) -> Self {
        Self {
            backend: Rc::new(RefCell::new(backend)),
            resource_domain: RenderResourceDomain::new(),
            ore_owner_cache: OreContextOwnerCache::default(),
            render_frame_id: Rc::new(Cell::new(0)),
        }
    }

    pub(crate) fn begin_frame(
        &self,
        clear_color: u32,
        mode: RenderMode,
    ) -> Result<ExactSourceFrameCore<B>, RendererError> {
        let (renderer, frame_number) = {
            let mut backend = self.backend.borrow_mut();
            let frame_number = backend.begin_frame(clear_color, mode)?;
            let context = unsafe { Pin::get_unchecked_mut(backend.context_mut()) };
            (
                unsafe { RiveRenderer::new_from_context(context) },
                frame_number,
            )
        };
        self.render_frame_id
            .set(self.render_frame_id.get().wrapping_add(1));
        Ok(ExactSourceFrameCore {
            renderer,
            backend: Rc::clone(&self.backend),
            resource_domain: self.resource_domain.clone(),
            frame_number,
            finished: false,
        })
    }

    #[cfg(any(
        target_os = "android",
        feature = "renderer-vulkan",
        all(
            feature = "native-webgpu-experimental",
            target_arch = "wasm32",
            target_os = "unknown"
        )
    ))]
    pub(crate) fn with_backend_mut<T>(&self, callback: impl FnOnce(&mut B) -> T) -> T {
        callback(&mut self.backend.borrow_mut())
    }

    pub(crate) fn resize(&self, width: u32, height: u32) -> Result<(), RendererError> {
        self.backend.borrow_mut().resize(width, height)
    }

    pub(crate) fn after_deferred_ore_frame(&self) {
        self.backend.borrow_mut().after_deferred_ore_frame();
    }

    pub(crate) fn ore_target_desc(&self) -> nux_ore_metal::context::TargetDesc {
        self.backend.borrow().ore_target_desc()
    }

    pub(crate) fn ore_render_target(&self) -> Option<nux_ore_metal::context::RenderTargetInfo> {
        self.backend.borrow_mut().ore_render_target()
    }

    pub(crate) fn set_target_preserved(&self, preserved: bool) {
        self.backend.borrow_mut().set_target_preserved(preserved);
    }

    pub(crate) fn suspend_screen_frame(&self) -> Result<bool, RendererError> {
        self.backend.borrow_mut().suspend_screen_frame()
    }

    pub(crate) fn resume_screen_frame(&self) -> Result<(), RendererError> {
        self.backend.borrow_mut().resume_screen_frame()
    }

    pub(crate) fn upload_rgba8_premul_srgb(
        &self,
        width: u32,
        height: u32,
        row_bytes: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, RendererError> {
        self.upload_rgba8_premul_srgb_within(
            self.max_texture_size(),
            width,
            height,
            row_bytes,
            pixels,
        )
    }

    /// `upload_rgba8_premul_srgb` against `max_dimension`, for a backend whose
    /// device allows more than the render context's number says.
    pub(crate) fn upload_rgba8_premul_srgb_within(
        &self,
        max_dimension: u32,
        width: u32,
        height: u32,
        row_bytes: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, RendererError> {
        let expected_row_bytes = width.checked_mul(4).ok_or_else(|| {
            RendererError::InvalidImageUpload("RGBA8 row byte count overflow".into())
        })?;
        if row_bytes != expected_row_bytes {
            return Err(RendererError::InvalidImageUpload(format!(
                "RGBA8 row_bytes is {row_bytes}, expected {expected_row_bytes}"
            )));
        }
        let expected_len = usize::try_from(row_bytes)
            .ok()
            .and_then(|row| row.checked_mul(height as usize))
            .ok_or_else(|| {
                RendererError::InvalidImageUpload("RGBA8 image byte count overflow".into())
            })?;
        if pixels.len() != expected_len {
            return Err(RendererError::InvalidImageUpload(format!(
                "RGBA8 upload contains {} bytes, expected {expected_len}",
                pixels.len()
            )));
        }

        check_texture_extent_within("RGBA8 image", width, height, max_dimension)?;
        let image = self.with_context(|context| {
            let texture = context.m_impl.contract_mut().makeImageTexture(
                width,
                height,
                1,
                GPUTextureFormat::rgba32,
                pixels,
                1,
                1,
                false,
                false,
            );
            if texture.get().is_null() {
                return Err(RendererError::InvalidImageUpload(
                    "renderer rejected canonical RGBA8 pixels".into(),
                ));
            }
            RiveRenderImageHandle::from_exact(make_rcp(|| unsafe { RiveRenderImage::new(texture) }))
                .map(|image| image.with_immutable_content(true))
                .ok_or_else(|| {
                    RendererError::InvalidImageUpload(
                        "renderer did not publish the uploaded image".into(),
                    )
                })
        })?;
        Ok(Box::new(image.with_execution_domain(
            self.resource_domain.clone(),
            self.execution_anchor(),
        )))
    }

    pub(crate) fn check_texture_extent(
        &self,
        label: &'static str,
        width: u32,
        height: u32,
    ) -> Result<(), RendererError> {
        check_texture_extent_within(label, width, height, self.max_texture_size())
    }

    /// Publish a texture this factory's backend created as an image of this
    /// factory's resource domain, the same shape decoded images take.
    ///
    /// # Safety
    /// `texture` must be non-null and belong to this factory's device.
    #[cfg(any(
        all(
            feature = "native-webgpu-experimental",
            target_arch = "wasm32",
            target_os = "unknown"
        ),
        all(feature = "native-vulkan-experimental", target_os = "android")
    ))]
    pub(crate) unsafe fn adopt_texture(
        &self,
        texture: rcp<GpuTexture>,
    ) -> Result<RiveRenderImageHandle, RendererError> {
        RiveRenderImageHandle::from_exact(make_rcp(|| unsafe { RiveRenderImage::new(texture) }))
            .map(|image| {
                image.with_execution_domain(self.resource_domain.clone(), self.execution_anchor())
            })
            .ok_or_else(|| {
                RendererError::InvalidImageUpload(
                    "renderer did not publish the adopted texture".into(),
                )
            })
    }

    /// Whether `image` was created by this factory's device.
    #[cfg(any(
        all(
            feature = "native-webgpu-experimental",
            target_arch = "wasm32",
            target_os = "unknown"
        ),
        all(feature = "native-vulkan-experimental", target_os = "android")
    ))]
    pub(crate) fn owns_image(&self, image: &RiveRenderImageHandle) -> bool {
        image.belongs_to(&self.resource_domain)
    }

    #[cfg(test)]
    pub(crate) fn with_backend_mut_for_test(&self, callback: impl FnOnce(&mut B)) {
        let mut backend = self.backend.borrow_mut();
        callback(&mut backend);
    }

    fn execution_anchor(&self) -> Rc<dyn Any> {
        Rc::clone(&self.backend) as Rc<dyn Any>
    }

    fn with_context<R>(&self, callback: impl FnOnce(&mut RenderContext) -> R) -> R {
        let mut backend = self.backend.borrow_mut();
        let context = unsafe { Pin::get_unchecked_mut(backend.context_mut()) };
        callback(context)
    }
}

/// Whether a texture of `width` by `height` fits `max_dimension` on each side.
pub(crate) fn check_texture_extent_within(
    label: &'static str,
    width: u32,
    height: u32,
    max_dimension: u32,
) -> Result<(), RendererError> {
    if width == 0 || height == 0 || width > max_dimension || height > max_dimension {
        return Err(RendererError::InvalidTextureExtent {
            label,
            width,
            height,
            max_dimension,
        });
    }
    Ok(())
}

impl<B: ExactSourceBackend> Factory for ExactSourceFactoryCore<B> {
    fn supports_layer_mask(&self) -> bool {
        self.with_context(|context| context.supportsLayerMask())
    }
    fn render_frame_id(&self) -> Option<u64> {
        Some(self.render_frame_id.get())
    }
    fn max_texture_size(&self) -> u32 {
        self.with_context(|context| {
            context
                .m_impl
                .contract()
                .renderContextImpl()
                .platformFeatures()
                .maxTextureSize
        })
    }
    fn is_render_context(&self) -> bool {
        true
    }
    fn ore(&mut self) -> Option<nux_render_api::OreContextHandle> {
        #[cfg(any(
            feature = "native-ore-metal-experimental",
            feature = "native-ore-vulkan-experimental",
            feature = "native-webgpu-experimental",
            feature = "ore-gl"
        ))]
        {
            let context = {
                let mut backend = self.backend.borrow_mut();
                unsafe { Pin::get_unchecked_mut(backend.context_mut()) }.oreHandleExecutable()?
            };
            return Some(
                self.ore_owner_cache
                    .retain(context, self.execution_anchor()),
            );
        }
        #[cfg(not(any(
            feature = "native-ore-metal-experimental",
            feature = "native-ore-vulkan-experimental",
            feature = "native-webgpu-experimental",
            feature = "ore-gl"
        )))]
        None
    }
    fn scrub_state_after_ore(&mut self) {
        self.with_context(RenderContext::scrubStateAfterOreExecutable);
        self.backend.borrow_mut().on_scrubbed_state_after_ore();
    }
    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        self.backend.borrow().gpu_canvas_shader_profile()
    }

    fn make_gpu_canvas_shader(
        &mut self,
        shader: &GpuCanvasShader,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.make_gpu_canvas_shader_artifact(&GpuCanvasShaderArtifact::WebGpu(shader.clone()))
    }

    fn make_gpu_canvas_shader_artifact(
        &mut self,
        artifact: &GpuCanvasShaderArtifact,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        let anchor = self.execution_anchor();
        self.backend
            .borrow_mut()
            .make_gpu_canvas_shader_artifact(artifact, anchor)
    }

    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &Arc<dyn RenderGpuCanvasShader>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        let anchor = self.execution_anchor();
        self.backend
            .borrow_mut()
            .make_gpu_canvas_shader_occurrence(prepared, anchor)
    }

    fn make_gpu_canvas_image_with_pipelines(
        &mut self,
        pipelines: &[GpuCanvasPipelineShaders],
        plan: &GpuCanvasPlan,
    ) -> Result<Box<dyn RenderImage>, GpuCanvasError> {
        let anchor = self.execution_anchor();
        let image = self
            .backend
            .borrow_mut()
            .make_gpu_canvas_image_with_pipelines(pipelines, plan, anchor)?
            .with_execution_domain(self.resource_domain.clone(), self.execution_anchor());
        Ok(Box::new(image))
    }

    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        let source = self.with_context(|context| {
            context.makeRenderBufferHandle(
                source_buffer_type(buffer_type),
                source_buffer_flags(flags),
                size_in_bytes,
            )
        });
        let source = source
            .unwrap_or_else(|| panic!("exact source render-buffer owner was not valid"))
            .with_execution_domain(self.resource_domain.clone(), self.execution_anchor());
        Box::new(source)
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
        Box::new(
            self.with_context(|context| {
                context
                    .riveRenderFactoryMut()
                    .makeLinearGradientHandle(sx, sy, ex, ey, colors, stops)
            })
            .unwrap_or_else(|| panic!("exact source linear-gradient owner was not valid")),
        )
    }

    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        Box::new(
            self.with_context(|context| {
                context
                    .riveRenderFactoryMut()
                    .makeRadialGradientHandle(cx, cy, radius, colors, stops)
            })
            .unwrap_or_else(|| panic!("exact source radial-gradient owner was not valid")),
        )
    }

    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        Box::new(
            self.with_context(|context| {
                context
                    .riveRenderFactoryMut()
                    .makeAngularGradientHandle(colors, stops)
            })
            .unwrap_or_else(|| panic!("exact source angular-gradient owner was not valid")),
        )
    }

    fn make_render_path(&mut self, mut path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        Box::new(
            self.with_context(|context| {
                context
                    .riveRenderFactoryMut()
                    .makeRenderPathHandle(&mut path, fill_rule)
            })
            .unwrap_or_else(|| panic!("exact source render-path owner was not valid")),
        )
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        Box::new(
            self.with_context(|context| context.riveRenderFactoryMut().makeEmptyRenderPathHandle())
                .unwrap_or_else(|| panic!("exact source empty-path owner was not valid")),
        )
    }

    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        Box::new(
            self.with_context(|context| context.riveRenderFactoryMut().makeRenderPaintHandle())
                .unwrap_or_else(|| panic!("exact source paint owner was not valid"))
                .with_execution_domain(self.resource_domain.clone(), self.execution_anchor()),
        )
    }

    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.with_context(|context| context.decodeImageHandle(data))
            .map(|image| {
                image.with_execution_domain(self.resource_domain.clone(), self.execution_anchor())
            })
            .map(|image| Box::new(image) as Box<dyn RenderImage>)
            .ok_or(ImageDecodeError)
    }

    fn make_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvasContract>, RenderCanvasError> {
        let source = self.with_context(|context| context.makeRenderCanvasExecutable(width, height));
        if source.get().is_null() {
            return Err(RenderCanvasError::new(
                "RenderCanvas creation returned null",
            ));
        }
        let mut canvas = ExactSourceRenderCanvas::from_source(source);
        self.attach_canvas_execution(&mut canvas);
        Ok(Box::new(canvas))
    }

    fn make_gpu_canvas_image_view(
        &mut self,
        image: Rc<dyn RenderImage>,
    ) -> Result<Rc<dyn RenderImage>, GpuCanvasError> {
        let Some(source) = image.as_any().downcast_ref::<RiveRenderImageHandle>() else {
            return Err(GpuCanvasError::new(
                "Image is not a GPU-backed RiveRenderImage",
            ));
        };
        if source.source_base_for(&self.resource_domain).is_none() || !source.has_source_texture() {
            return Err(GpuCanvasError::new("Image GPU texture not available"));
        }
        Ok(image)
    }

    fn make_deferred_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvasContract>, RenderCanvasError> {
        Ok(Box::new(ExactSourceRenderCanvas::new(width, height)))
    }

    fn ensure_canvas_backing(&mut self, canvas: &nux_render_api::RenderCanvasHandle) {
        let mut canvas = canvas.borrow_mut();
        if canvas.is_backed() {
            return;
        }
        let Some(canvas) =
            (&mut **canvas as &mut dyn Any).downcast_mut::<ExactSourceRenderCanvas>()
        else {
            return;
        };
        self.with_context(|context| {
            // SAFETY: the exclusive shell borrow retains the source owner.
            context.ensureCanvasBackingExecutable(unsafe { &mut *canvas.source_ptr() });
        });
        if canvas.is_backed() {
            self.attach_canvas_execution(canvas);
        }
    }
}

impl<B: ExactSourceBackend> ExactSourceFactoryCore<B> {
    fn attach_canvas_execution(&self, canvas: &mut ExactSourceRenderCanvas) {
        canvas.install_backing(
            Box::new(ExactSourceCanvasBacking {
                source: canvas.ref_source(),
                backend: self.backend.clone(),
                resource_domain: self.resource_domain.clone(),
            }),
            self.resource_domain.clone(),
            self.execution_anchor(),
        );
    }
}

/// Device-free source canvas/image identity shared by all backend adapters.
/// Only the replaying device installs an execution owner after GPU backing.
pub(crate) struct ExactSourceRenderCanvas {
    source: rcp<SourceRenderCanvas>,
    image: Rc<RiveRenderImageHandle>,
    backing: Option<Box<dyn RenderCanvasContract>>,
}

impl ExactSourceRenderCanvas {
    pub(crate) fn new_deferred(
        retirer: std::sync::Arc<crate::deferred::cmd::deferred_canvas::CanvasRetirer>,
        width: u32,
        height: u32,
    ) -> Self {
        Self::from_source(make_rcp(|| {
            SourceRenderCanvas::new_deferred(retirer, width, height)
        }))
    }
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self::from_source(make_rcp(|| SourceRenderCanvas::new(width, height)))
    }
    fn from_source(source: rcp<SourceRenderCanvas>) -> Self {
        assert!(!source.get().is_null());
        let image = RiveRenderImageHandle::from_exact(unsafe { &*source.get() }.ref_render_image())
            .expect("source canvas retains a nonnull image");
        Self {
            source,
            image: Rc::new(image),
            backing: None,
        }
    }
    pub(crate) fn source_ptr(&self) -> *mut SourceRenderCanvas {
        self.source.get()
    }
    pub(crate) fn ref_source(&self) -> rcp<SourceRenderCanvas> {
        self.source.clone()
    }
    pub(crate) fn install_backing(
        &mut self,
        backing: Box<dyn RenderCanvasContract>,
        domain: RenderResourceDomain,
        guard: Rc<dyn Any>,
    ) {
        assert!(self.is_backed());
        assert!(self.backing.is_none(), "canvas execution already installed");
        self.image.attach_execution_domain(domain, guard);
        self.backing = Some(backing);
    }
}

impl RenderCanvasContract for ExactSourceRenderCanvas {
    fn width(&self) -> u32 {
        unsafe { &*self.source.get() }.width()
    }
    fn height(&self) -> u32 {
        unsafe { &*self.source.get() }.height()
    }
    fn is_backed(&self) -> bool {
        unsafe { &*self.source.get() }.isBacked()
    }
    fn render_image(&self) -> Rc<dyn RenderImage> {
        self.image.clone()
    }
    fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
        // The replay executor owns the backend-specific ORE projection. In
        // particular Metal publishes its typed bridge, not a source-canvas
        // address. Image identity remains owned independently by the shell.
        self.backing.as_ref()?.ore_texture_info()
    }
    fn begin_frame_with_mode(
        &mut self,
        clear_color: ColorInt,
        mode: nux_render_api::RenderCanvasFrameMode,
    ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
        self.backing
            .as_mut()
            .ok_or_else(|| RenderCanvasError::new("RenderCanvas has no backing"))?
            .begin_frame_with_mode(clear_color, mode)
    }
}

struct ExactSourceCanvasBacking<B: ExactSourceBackend> {
    source: rcp<SourceRenderCanvas>,
    backend: Rc<RefCell<B>>,
    resource_domain: RenderResourceDomain,
}

impl<B: ExactSourceBackend> ExactSourceCanvasBacking<B> {
    fn source_ref(&self) -> &SourceRenderCanvas {
        // SAFETY: construction rejects the nullable source allocation and the
        // retained rcp owns it for this complete borrow.
        unsafe { &*self.source.get() }
    }
}

impl<B: ExactSourceBackend> RenderCanvasContract for ExactSourceCanvasBacking<B> {
    fn is_backed(&self) -> bool {
        self.source_ref().isBacked()
    }
    fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
        let mut info = self.render_image().ore_texture_info()?;
        info.canvas = self.source.get().cast();
        Some(info)
    }
    fn width(&self) -> u32 {
        self.source_ref().width()
    }

    fn height(&self) -> u32 {
        self.source_ref().height()
    }

    fn render_image(&self) -> Rc<dyn RenderImage> {
        let image = RiveRenderImageHandle::from_exact(self.source_ref().ref_render_image())
            .expect("a source RenderCanvas always owns a nonnull render image")
            .with_execution_domain(
                self.resource_domain.clone(),
                Rc::clone(&self.backend) as Rc<dyn Any>,
            );
        Rc::new(image)
    }

    fn begin_frame_with_mode(
        &mut self,
        clear_color: ColorInt,
        mode: nux_render_api::RenderCanvasFrameMode,
    ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
        let renderer = {
            let mut backend = self.backend.borrow_mut();
            backend.prepare_for_2d_begin();
            let context = unsafe { Pin::get_unchecked_mut(backend.context_mut()) };
            context.beginFrameExecutable(&FrameDescriptor {
                renderTargetWidth: self.width(),
                renderTargetHeight: self.height(),
                clearColor: clear_color,
                loadAction: if mode.preserve_render_target {
                    crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::LoadAction::preserveRenderTarget
                } else {
                    crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::LoadAction::clear
                },
                msaaSampleCount: mode.msaa_sample_count,
                disableRasterOrdering: mode.disable_raster_ordering,
                clockwiseFillOverride: mode.clockwise_fill_override,
                inkbleedOverride: mode.inkbleed,
                ..FrameDescriptor::default()
            });
            unsafe { RiveRenderer::new_from_context(context) }
        };
        Ok(Box::new(ExactSourceRenderCanvasFrame {
            renderer,
            source: rcp::copy_ctor(&self.source),
            backend: Rc::clone(&self.backend),
            resource_domain: self.resource_domain.clone(),
            mode,
            suspended: false,
        }))
    }
}

struct ExactSourceRenderCanvasFrame<B: ExactSourceBackend> {
    renderer: RiveRenderer,
    source: rcp<SourceRenderCanvas>,
    backend: Rc<RefCell<B>>,
    resource_domain: RenderResourceDomain,
    mode: nux_render_api::RenderCanvasFrameMode,
    suspended: bool,
}

impl<B: ExactSourceBackend> RenderCanvasFrame for ExactSourceRenderCanvasFrame<B> {
    fn renderer(&mut self) -> &mut dyn Renderer {
        self
    }

    fn finish(self: Box<Self>) -> Result<(), RenderCanvasError> {
        unsafe { self.finish_with_resources(nux_render_api::RenderCanvasFlushResources::default()) }
    }

    unsafe fn finish_with_resources(
        self: Box<Self>,
        resources: nux_render_api::RenderCanvasFlushResources,
    ) -> Result<(), RenderCanvasError> {
        if self.suspended {
            return Ok(());
        }
        let mut backend = self.backend.borrow_mut();
        backend.prepare_for_2d_flush();
        let (current_frame_number, safe_frame_number) = if resources.current_frame_number == 0 {
            match backend.prepare_standalone_canvas_flush() {
                Ok(serials) => serials,
                Err(error) => {
                    unsafe { Pin::get_unchecked_mut(backend.context_mut()) }.abortFrameExecutable();
                    return Err(RenderCanvasError::new(error.to_string()));
                }
            }
        } else {
            (resources.current_frame_number, resources.safe_frame_number)
        };
        let context = unsafe { Pin::get_unchecked_mut(backend.context_mut()) };
        // SAFETY: this frame retains the nonnull source canvas returned by the
        // same context and has exclusive finish ownership of the active frame.
        let canvas = unsafe { &mut *self.source.get() };
        unsafe {
            context.finishRenderCanvasWithResourcesExecutable(
                canvas,
                crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::FlushResources {
                    externalCommandBuffer: resources.external_command_buffer,
                    currentFrameNumber: current_frame_number,
                    safeFrameNumber: safe_frame_number,
                    ..Default::default()
                },
                true,
            );
        }
        Ok(())
    }

    fn suspend_pass(&mut self) -> Result<(), RenderCanvasError> {
        if self.suspended {
            return Ok(());
        }
        let mut backend = self.backend.borrow_mut();
        backend.prepare_for_2d_flush();
        let (current_frame_number, safe_frame_number) =
            match backend.prepare_standalone_canvas_flush() {
                Ok(serials) => serials,
                Err(error) => {
                    unsafe { Pin::get_unchecked_mut(backend.context_mut()) }.abortFrameExecutable();
                    self.suspended = true;
                    return Err(RenderCanvasError::new(error.to_string()));
                }
            };
        let context = unsafe { Pin::get_unchecked_mut(backend.context_mut()) };
        // SAFETY: this frame retains the nonnull source canvas and owns the active pass.
        let canvas = unsafe { &mut *self.source.get() };
        unsafe {
            context.finishRenderCanvasWithResourcesExecutable(
                canvas,
                crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::FlushResources {
                    currentFrameNumber: current_frame_number,
                    safeFrameNumber: safe_frame_number,
                    ..Default::default()
                },
                true,
            );
        }
        self.suspended = true;
        Ok(())
    }

    fn resume_pass(&mut self) -> Result<(), RenderCanvasError> {
        if !self.suspended {
            return Ok(());
        }
        let mut backend = self.backend.borrow_mut();
        backend.prepare_for_2d_begin();
        // SAFETY: this frame retains the nonnull source canvas for its lifetime.
        let (width, height) = unsafe {
            let canvas = &*self.source.get();
            (canvas.width(), canvas.height())
        };
        let context = unsafe { Pin::get_unchecked_mut(backend.context_mut()) };
        context.beginFrameExecutable(&FrameDescriptor {
            renderTargetWidth: width,
            renderTargetHeight: height,
            clearColor: 0,
            loadAction: crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::LoadAction::preserveRenderTarget,
            msaaSampleCount: self.mode.msaa_sample_count,
            disableRasterOrdering: self.mode.disable_raster_ordering,
            clockwiseFillOverride: self.mode.clockwise_fill_override,
            inkbleedOverride: self.mode.inkbleed,
            ..FrameDescriptor::default()
        });
        self.suspended = false;
        Ok(())
    }
}

impl<B: ExactSourceBackend> Renderer for ExactSourceRenderCanvasFrame<B> {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: nux_render_api::LayerMaskMode,
    ) {
        let Some(image) =
            mask.and_then(|image| image.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::applyLayerMask(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                mode,
            );
        }
    }
    fn save(&mut self) {
        <RiveRenderer as RendererContract>::save(&mut self.renderer);
    }

    fn restore(&mut self) {
        <RiveRenderer as RendererContract>::restore(&mut self.renderer);
    }

    fn transform(&mut self, transform: Mat2D) {
        <RiveRenderer as RendererContract>::transform(&mut self.renderer, &transform);
    }

    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        let Some(paint) = paint.as_any().downcast_ref::<RiveRenderPaintHandle>() else {
            return;
        };
        let Some(paint) = paint.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawPath(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
                paint as *const _ as *mut _,
            );
        }
    }

    fn clip_path(&mut self, path: &dyn RenderPath) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::clipPath(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
            );
        }
    }

    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &nux_render_api::StrokeParams) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::clipStroke(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
                params,
            );
        }
    }

    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawImage(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                blend_mode,
                opacity,
            );
        }
    }

    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawImageWithAdditiveness(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                blend_mode,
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
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMesh(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                blend_mode,
                opacity,
            );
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
        instances: Option<&nux_render_api::ImageMeshInstancesHandle>,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMeshInstanced(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                instances,
            );
        }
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
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMeshWithAdditiveness(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                blend_mode,
                opacity,
                additiveness,
            );
        }
    }

    fn modulate_opacity(&mut self, opacity: f32) {
        <RiveRenderer as RendererContract>::modulateOpacity(&mut self.renderer, opacity);
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        <RiveRenderer as RendererContract>::modulateColor(&mut self.renderer, color, replace);
    }

    fn current_transform(&self) -> Option<Mat2D> {
        let mut out = Mat2D::IDENTITY;
        <RiveRenderer as RendererContract>::currentTransform(&self.renderer, &mut out)
            .then_some(out)
    }

    fn current_modulated_opacity(&self) -> Option<f32> {
        let mut out = 1.0;
        <RiveRenderer as RendererContract>::currentModulatedOpacity(&self.renderer, &mut out)
            .then_some(out)
    }
}

pub(crate) struct ExactSourceFrameCore<B: ExactSourceBackend> {
    renderer: RiveRenderer,
    backend: Rc<RefCell<B>>,
    resource_domain: RenderResourceDomain,
    frame_number: u64,
    finished: bool,
}

impl<B: ExactSourceBackend> ExactSourceFrameCore<B> {
    #[cfg(target_os = "android")]
    pub(crate) fn finish_with<T>(
        mut self,
        callback: impl FnOnce(&mut B, u64) -> Result<T, RendererError>,
    ) -> Result<T, RendererError> {
        let result = callback(&mut self.backend.borrow_mut(), self.frame_number);
        self.finished = result.is_ok();
        result
    }

    pub(crate) fn finish(mut self) -> Result<Vec<u8>, RendererError> {
        let result = self.backend.borrow_mut().finish_frame(self.frame_number);
        self.finished = result.is_ok();
        result
    }

    pub(crate) fn finish_without_readback(mut self) -> Result<(), RendererError> {
        let result = self
            .backend
            .borrow_mut()
            .finish_frame_without_readback(self.frame_number);
        self.finished = result.is_ok();
        result
    }
}

impl<B: ExactSourceBackend> Drop for ExactSourceFrameCore<B> {
    fn drop(&mut self) {
        if !self.finished {
            self.backend.borrow_mut().abort_frame();
        }
    }
}

impl<B: ExactSourceBackend> Renderer for ExactSourceFrameCore<B> {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: nux_render_api::LayerMaskMode,
    ) {
        let Some(image) =
            mask.and_then(|image| image.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::applyLayerMask(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                mode,
            );
        }
    }
    fn save(&mut self) {
        <RiveRenderer as RendererContract>::save(&mut self.renderer);
    }

    fn restore(&mut self) {
        <RiveRenderer as RendererContract>::restore(&mut self.renderer);
    }

    fn transform(&mut self, transform: Mat2D) {
        <RiveRenderer as RendererContract>::transform(&mut self.renderer, &transform);
    }

    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        let Some(paint) = paint.as_any().downcast_ref::<RiveRenderPaintHandle>() else {
            return;
        };
        let Some(paint) = paint.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawPath(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
                paint as *const _ as *mut _,
            );
        }
    }

    fn clip_path(&mut self, path: &dyn RenderPath) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::clipPath(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
            );
        }
    }

    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &nux_render_api::StrokeParams) {
        let Some(path) = path.as_any().downcast_ref::<RiveRenderPathHandle>() else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::clipStroke(
                &mut self.renderer,
                path.source_base() as *const _ as *mut _,
                params,
            );
        }
    }

    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawImage(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                blend_mode,
                opacity,
            );
        }
    }

    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        unsafe {
            <RiveRenderer as RendererContract>::drawImageWithAdditiveness(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                blend_mode,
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
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMesh(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                blend_mode,
                opacity,
            );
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
        instances: Option<&nux_render_api::ImageMeshInstancesHandle>,
    ) {
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMeshInstanced(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                instances,
            );
        }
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
        let Some(image) =
            image.and_then(|value| value.as_any().downcast_ref::<RiveRenderImageHandle>())
        else {
            return;
        };
        let Some(vertices) =
            vertices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(uv_coords) =
            uv_coords.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(indices) =
            indices.and_then(|value| value.as_any().downcast_ref::<RiveRenderBufferHandle>())
        else {
            return;
        };
        let Some(image) = image.source_base_for(&self.resource_domain) else {
            return;
        };
        if !vertices.belongs_to(&self.resource_domain)
            || !uv_coords.belongs_to(&self.resource_domain)
            || !indices.belongs_to(&self.resource_domain)
        {
            return;
        }
        unsafe {
            <RiveRenderer as RendererContract>::drawImageMeshWithAdditiveness(
                &mut self.renderer,
                image as *const _,
                source_image_sampler(sampler),
                vertices.source_owner_unchecked(),
                uv_coords.source_owner_unchecked(),
                indices.source_owner_unchecked(),
                vertex_count,
                index_count,
                blend_mode,
                opacity,
                additiveness,
            );
        }
    }

    fn modulate_opacity(&mut self, opacity: f32) {
        <RiveRenderer as RendererContract>::modulateOpacity(&mut self.renderer, opacity);
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        <RiveRenderer as RendererContract>::modulateColor(&mut self.renderer, color, replace);
    }

    fn current_transform(&self) -> Option<Mat2D> {
        let mut out = Mat2D::IDENTITY;
        <RiveRenderer as RendererContract>::currentTransform(&self.renderer, &mut out)
            .then_some(out)
    }

    fn current_modulated_opacity(&self) -> Option<f32> {
        let mut out = 1.0;
        <RiveRenderer as RendererContract>::currentModulatedOpacity(&self.renderer, &mut out)
            .then_some(out)
    }
}

fn source_buffer_type(
    value: RenderBufferType,
) -> crate::mechanical_port::source::include::rive::renderer_hpp::RenderBufferType {
    match value {
        RenderBufferType::Index => {
            crate::mechanical_port::source::include::rive::renderer_hpp::RenderBufferType::index
        }
        RenderBufferType::Vertex => {
            crate::mechanical_port::source::include::rive::renderer_hpp::RenderBufferType::vertex
        }
    }
}

fn source_buffer_flags(
    value: RenderBufferFlags,
) -> crate::mechanical_port::source::include::rive::renderer_hpp::RenderBufferFlags {
    match value {
        RenderBufferFlags::None => crate::mechanical_port::source::include::rive::renderer_hpp::RenderBufferFlags::none,
        RenderBufferFlags::MappedOnceAtInitialization => crate::mechanical_port::source::include::rive::renderer_hpp::RenderBufferFlags::mappedOnceAtInitialization,
    }
}

fn source_image_sampler(
    value: ImageSampler,
) -> crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler {
    use crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::{
        ImageFilter, ImageSampler as SourceImageSampler, ImageWrap,
    };
    SourceImageSampler {
        wrapX: match value.wrap_x {
            nux_render_api::ImageWrap::Clamp => ImageWrap::clamp,
            nux_render_api::ImageWrap::Repeat => ImageWrap::repeat,
            nux_render_api::ImageWrap::Mirror => ImageWrap::mirror,
        },
        wrapY: match value.wrap_y {
            nux_render_api::ImageWrap::Clamp => ImageWrap::clamp,
            nux_render_api::ImageWrap::Repeat => ImageWrap::repeat,
            nux_render_api::ImageWrap::Mirror => ImageWrap::mirror,
        },
        filter: match value.filter {
            nux_render_api::ImageFilter::Bilinear => ImageFilter::bilinear,
            nux_render_api::ImageFilter::Nearest => ImageFilter::nearest,
        },
    }
}
