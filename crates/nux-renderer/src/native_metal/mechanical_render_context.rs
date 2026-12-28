//! Product bridge from the mechanically translated generic render context to
//! the mechanically translated Metal execution engine.
//!
//! This owner deliberately does not introduce another shader scheduler or
//! compiler. `MechanicalMetalHost` routes the source engine's compilation
//! callbacks into the one mechanically translated Metal context.

#![allow(dead_code)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]

use core::ffi::c_void;
use core::mem::ManuallyDrop;
use core::pin::Pin;
use core::ptr::NonNull;
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;
#[cfg(feature = "native-ore-metal-experimental")]
use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandQueue, MTLDevice, MTLPixelFormat,
    MTLResource, MTLTexture, MTLTextureType, MTLTextureUsage,
};

use crate::mechanical_metal_implementation as mechanical_metal;
use crate::mechanical_port::source::include::rive::gpu_texture_format_hpp::GPUTextureFormat;
use crate::mechanical_port::source::include::rive::factory_hpp::FactoryContract;
use crate::mechanical_port::source::include::rive::refcnt_hpp::{make_rcp, rcp};
use crate::mechanical_port::source::include::rive::renderer_hpp::{
    RenderBuffer, RenderBufferFlags, RenderBufferType,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
    FlushDescriptor, StorageBufferStructure,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    DitherMode, FlushResources, FrameDescriptor, LoadAction, RenderContext,
};
#[cfg(feature = "rive-decoders")]
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    BitmapDecodeResult, BitmapDecoderContract, BitmapPixelFormat,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_impl_hpp::{
    RenderContextImpl, RenderContextImplContract,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_canvas_hpp::RenderCanvas;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::OreContext;
#[cfg(feature = "native-ore-metal-experimental")]
use nux_ore_metal::metal::context::ContextMetal as OreContextMetal;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_target_hpp::RenderTarget;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_buffer_hpp::{RenderResourceDomain, RiveRenderBufferHandle};
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImageHandle;
use crate::mechanical_port::source::renderer::src::gradient_hpp::GradientShader;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_paint_hpp::RiveRenderPaintHandle;
use crate::mechanical_port::source::renderer::src::rive_render_path_hpp::RiveRenderPathHandle;
use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImage;
use crate::mechanical_port::source::renderer::include::rive::renderer::texture_hpp::Texture;
use crate::mechanical_port::source::renderer::include::rive::renderer::metal::render_context_metal_impl_h::{
    ContextOptions as SourceContextOptions,
    ShaderCompilationMode as SourceContextShaderCompilationMode,
};
use crate::{RenderMode, RendererError};

use super::MechanicalMetalHost;
use super::context_options::{NativeMetalContextOptions, ShaderCompilationMode};
use super::objc2_execution::{ActualMetalExecutionInventory, Objc2MetalExecution};
use super::source_capabilities::MetalCapabilitySelection;

use mechanical_metal::source_execution::{
    Handle, METAL_BUFFER_RING_SIZE, MetalExecution, PixelFormat, RenderContextMetal,
    RenderTargetMetal,
};

type PostFlushContinuation = Box<dyn FnOnce(Result<(), String>) + Send + 'static>;

const FLUSH_UNIFORM_RING: &str = "flushUniform";
const PATH_RING: &str = "path";
const PAINT_AUX_RING: &str = "paintAux";
const CONTOUR_RING: &str = "contour";
const GRAD_SPAN_RING: &str = "gradSpan";
const TESS_VERTEX_SPAN_RING: &str = "tessSpan";
const TRIANGLE_RING: &str = "triangle";
const IMAGE_RECT_INSTANCE_RING: &str = "imageRectInstance";
const IMAGE_MESH_INSTANCE_RING: &str = "imageMeshInstance";

#[cfg(test)]
std::thread_local! {
    /// One-shot unwind injection after the real source `postFlush` has armed
    /// its raw ring callback but before `flushExecutable` returns.
    static PANIC_AFTER_POST_FLUSH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// One-shot unwind injection right BEFORE `prepareToFlush` locks a ring slot.
    static PANIC_BEFORE_PREPARE_FLUSH: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn inject_panic_after_post_flush_once() {
    PANIC_AFTER_POST_FLUSH.with(|slot| slot.set(true));
}

#[cfg(test)]
fn take_panic_after_post_flush() -> bool {
    PANIC_AFTER_POST_FLUSH.with(|slot| slot.replace(false))
}

#[cfg(test)]
fn inject_panic_before_prepare_flush_once() {
    PANIC_BEFORE_PREPARE_FLUSH.with(|slot| slot.set(true));
}

#[cfg(test)]
fn take_panic_before_prepare_flush() -> bool {
    PANIC_BEFORE_PREPARE_FLUSH.with(|slot| slot.replace(false))
}

fn source_compilation_mode(mode: ShaderCompilationMode) -> SourceContextShaderCompilationMode {
    match mode {
        ShaderCompilationMode::AllowAsynchronous => {
            SourceContextShaderCompilationMode::allowAsynchronous
        }
        ShaderCompilationMode::AlwaysSynchronous => {
            SourceContextShaderCompilationMode::alwaysSynchronous
        }
        ShaderCompilationMode::OnlyUbershaders => {
            SourceContextShaderCompilationMode::onlyUbershaders
        }
    }
}

fn source_context_options(options: NativeMetalContextOptions) -> SourceContextOptions {
    SourceContextOptions {
        shaderCompilationMode: source_compilation_mode(options.shader_compilation_mode),
        disableFramebufferReads: options.disable_framebuffer_reads,
        #[cfg(feature = "with-rive-tools")]
        synthesizedFailureType: match options.synthesized_failure_type {
            super::context_options::NativeMetalSynthesizedFailureType::None => {
                crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::SynthesizedFailureType::none
            }
            super::context_options::NativeMetalSynthesizedFailureType::UbershaderLoad => {
                crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::SynthesizedFailureType::ubershaderLoad
            }
            super::context_options::NativeMetalSynthesizedFailureType::ShaderCompilation => {
                crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::SynthesizedFailureType::shaderCompilation
            }
            super::context_options::NativeMetalSynthesizedFailureType::PipelineCreation => {
                crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::SynthesizedFailureType::pipelineCreation
            }
        },
    }
}

#[cfg(feature = "rive-decoders")]
struct MechanicalBitmapDecoder;

#[cfg(feature = "rive-decoders")]
impl BitmapDecoderContract for MechanicalBitmapDecoder {
    fn decodeBitmap(&mut self, encoded: &[u8]) -> Option<BitmapDecodeResult> {
        let decoded = nux_image_codec::decode_image_rgba(encoded)?;
        Some(BitmapDecodeResult {
            width: decoded.width,
            height: decoded.height,
            pixel_format: BitmapPixelFormat::rgbaPremul,
            bytes: decoded.pixels,
        })
    }

    fn convertToRGBAPremul(&mut self, bitmap: &mut BitmapDecodeResult) {
        // The canonical codec already returns premultiplied RGBA8.
        bitmap.pixel_format = BitmapPixelFormat::rgbaPremul;
    }
}

fn target_pixel_format(format: MTLPixelFormat) -> Option<PixelFormat> {
    match format {
        MTLPixelFormat::RGBA8Unorm => Some(PixelFormat::RGBA8Unorm),
        MTLPixelFormat::RGBA8Unorm_sRGB => Some(PixelFormat::RGBA8UnormSrgb),
        MTLPixelFormat::BGRA8Unorm => Some(PixelFormat::BGRA8Unorm),
        MTLPixelFormat::BGRA8Unorm_sRGB => Some(PixelFormat::BGRA8UnormSrgb),
        MTLPixelFormat::RGBA16Float => Some(PixelFormat::RGBA16Float),
        _ => None,
    }
}

pub(super) fn retained_canvas_target_texture(
    canvas: &RenderCanvas,
) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
    let target = canvas.render_target_ref();
    // SAFETY: RenderContextMetal::makeRenderCanvas installs the complete
    // MechanicalRenderTargetOwner allocation behind the source RenderTarget
    // base at offset zero. The source canvas keeps that intrusive owner alive
    // for the duration of this checked borrow.
    let owner = unsafe { &*core::ptr::from_ref(target).cast::<MechanicalRenderTargetOwner>() };
    owner.retained_target_texture()
}

#[repr(C)]
struct MechanicalRenderTargetOwner {
    metal: ManuallyDrop<RenderTargetMetal>,
}

impl MechanicalRenderTargetOwner {
    fn new(
        mut metal: RenderTargetMetal,
        texture: Option<Handle>,
        width: u32,
        height: u32,
        execution: &mut Objc2MetalExecution,
    ) -> Box<Self> {
        // For ordinary external targets, the transient registry creation +1
        // models the caller's assignment expression. `set_target_texture`
        // creates the target member's strong ARC owner, then the transient is
        // retired immediately. RenderCanvas already performed this exact
        // source assignment before reaching the adapter and therefore passes
        // no replacement here.
        if let Some(texture) = texture {
            metal.set_target_texture(execution, (texture != Handle::NIL).then_some(texture));
            execution.retire_handle(texture);
        }
        debug_assert_eq!(metal.base.width(), width);
        debug_assert_eq!(metal.base.height(), height);
        let mut owner = Box::new(Self {
            metal: ManuallyDrop::new(metal),
        });
        owner.metal.base.destroy_complete = destroy_render_target_owner;
        owner
    }

    fn retained_target_texture(&self) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        let native = self.metal.m_targetTexture.as_ref()?.native_object()?;
        let native = unsafe { Retained::retain(core::ptr::from_ref(native).cast_mut()) }?;
        Some(unsafe { Retained::cast_unchecked::<ProtocolObject<dyn MTLTexture>>(native) })
    }

    fn target_texture_ptr(&self) -> Option<*const ProtocolObject<dyn MTLTexture>> {
        let native = self.metal.m_targetTexture.as_ref()?.native_object()?;
        Some(core::ptr::from_ref(native).cast())
    }

    #[cfg(test)]
    fn test_identity(&self) -> RenderTargetTestIdentity {
        let ptr = |handle: &Option<mechanical_metal::source_execution::OwnedMetalHandle>| {
            handle
                .as_ref()
                .and_then(|owned| owned.native_object())
                .map(|obj| core::ptr::from_ref(obj) as usize)
        };
        RenderTargetTestIdentity {
            owner_ptr: core::ptr::from_ref(self) as usize,
            format: self.metal.format(),
            width: self.metal.base.width(),
            height: self.metal.base.height(),
            coverage_pls: ptr(&self.metal.m_coverageMemorylessTexture),
            clip_pls: ptr(&self.metal.m_clipMemorylessTexture),
            scratch_pls: ptr(&self.metal.m_scratchColorMemorylessTexture),
            depth_stencil: ptr(&self.metal.m_depthStencilTexture),
            dst_color: ptr(&self.metal.m_dstColorTexture),
            color_atomic: ptr(&self.metal.m_colorAtomicBuffer),
            coverage_atomic: ptr(&self.metal.m_coverageAtomicBuffer),
            clip_atomic: ptr(&self.metal.m_clipAtomicBuffer),
        }
    }
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RenderTargetTestIdentity {
    owner_ptr: usize,
    format: PixelFormat,
    width: u32,
    height: u32,
    coverage_pls: Option<usize>,
    clip_pls: Option<usize>,
    scratch_pls: Option<usize>,
    depth_stencil: Option<usize>,
    dst_color: Option<usize>,
    color_atomic: Option<usize>,
    coverage_atomic: Option<usize>,
    clip_atomic: Option<usize>,
}

impl Drop for MechanicalRenderTargetOwner {
    fn drop(&mut self) {
        // Every source member invalidates its alias and releases its direct +1
        // from RenderTargetMetal's exact destructor. The adapter owns no
        // source resource and therefore performs no extraction or retirement.
        unsafe { ManuallyDrop::drop(&mut self.metal) };
    }
}

unsafe fn destroy_render_target_owner(base: *mut RenderTarget) {
    unsafe { drop(Box::from_raw(base.cast::<MechanicalRenderTargetOwner>())) };
}

/// Offset-zero implementation of the generic backend contract. The generic
/// context owns this value and drops all source Metal state while the
/// nonowning selector executor is still available.
#[repr(C)]
struct MechanicalRenderContextImpl {
    metal: ManuallyDrop<RenderContextMetal>,
    execution: Objc2MetalExecution,
    completion_slot: Arc<Mutex<Option<PostFlushContinuation>>>,
    in_flight_tracker: Arc<InFlightTracker>,
    #[cfg(feature = "native-ore-metal-experimental")]
    rive_hazard_tracker: nux_ore_metal::metal::context::ExternalRiveHazardTracker,
    #[cfg(feature = "native-ore-metal-experimental")]
    ore_batch_finalizer:
        Rc<RefCell<Option<nux_ore_metal::metal::context::ExternalBatchFinalizer>>>,
    clock_origin: Instant,
}

impl Drop for MechanicalRenderContextImpl {
    fn drop(&mut self) {
        // The host execution registry remains live while the complete
        // translated Metal class releases its derived state and then its
        // RenderContextHelperImpl/RenderContextImpl base. Adapter fields drop
        // only after this source owner is gone.
        unsafe {
            ManuallyDrop::drop(&mut self.metal);
        }
    }
}

// `RenderContextImplOwner` stores the concrete implementation behind the
// source virtual base. The translated Metal owner embeds that base at offset
// zero, so native integration projects the already-pinned owner back through
// the source pointer rather than reaching into the generic owner wrapper.
unsafe fn metal_impl_mut(context: &mut RenderContext) -> &mut MechanicalRenderContextImpl {
    unsafe { &mut *context.impl_ptr().cast::<MechanicalRenderContextImpl>() }
}

unsafe fn metal_impl_ref(context: &RenderContext) -> &MechanicalRenderContextImpl {
    unsafe { &*context.impl_ptr().cast::<MechanicalRenderContextImpl>() }
}

impl MechanicalRenderContextImpl {
    fn replace_command_queue(
        &mut self,
        queue: Option<Retained<ProtocolObject<dyn MTLCommandQueue>>>,
    ) {
        let queue = queue.map(|queue| self.execution.insert_command_queue(queue));
        self.metal.set_command_queue(&mut self.execution, queue);
        if let Some(queue) = queue {
            self.execution.retire_handle(queue);
        }
    }

    fn retained_command_queue(&self) -> Option<Retained<ProtocolObject<dyn MTLCommandQueue>>> {
        let native = self.metal.m_commandQueue.as_ref()?.native_object()?;
        let native = unsafe { Retained::retain(core::ptr::from_ref(native).cast_mut()) }?;
        Some(unsafe { Retained::cast_unchecked::<ProtocolObject<dyn MTLCommandQueue>>(native) })
    }

    fn resize_uniform_ring(&mut self, name: &'static str, capacity: usize) {
        self.metal
            .make_uniform_buffer_ring(&mut self.execution, name, capacity);
    }

    fn resize_storage_ring(&mut self, name: &'static str, capacity: usize) {
        self.metal
            .make_storage_buffer_ring(&mut self.execution, name, capacity);
    }

    fn resize_vertex_ring(&mut self, name: &'static str, capacity: usize) {
        self.metal
            .make_vertex_buffer_ring(&mut self.execution, name, capacity);
    }

    fn map_ring(&mut self, name: &'static str, size: usize) -> *mut c_void {
        // The translated helper owns the nine source rings in declaration
        // order; this adapter only forwards the virtual map call.
        self.metal
            .map_buffer_ring(&mut self.execution, name, size)
            .cast()
    }

    fn unmap_ring(&mut self, name: &'static str, size: usize) {
        let _ = size;
        self.metal.unmap_buffer_ring(name);
    }

    unsafe fn command_handle(command_buffer: *mut c_void) -> Option<Handle> {
        NonNull::new(command_buffer.cast::<Handle>()).map(|pointer| unsafe { *pointer.as_ptr() })
    }
}

impl RenderContextImplContract for MechanicalRenderContextImpl {
    fn renderContextImpl(&self) -> &RenderContextImpl {
        &self.metal.base.base
    }

    fn renderContextImplMut(&mut self) -> &mut RenderContextImpl {
        &mut self.metal.base.base
    }

    fn platformDecodeImageTexture(&mut self, _encodedBytes: &[u8]) -> rcp<Texture> {
        // The pinned Metal implementation leaves this platform hook null;
        // RenderContext::decodeImage owns the Bitmap decoder fallback and its
        // source mip-level policy.
        rcp::new()
    }

    fn makeRenderBuffer(
        &mut self,
        bufferType: RenderBufferType,
        bufferFlags: RenderBufferFlags,
        sizeInBytes: usize,
    ) -> rcp<RenderBuffer> {
        let mapped_once = bufferFlags == RenderBufferFlags::mappedOnceAtInitialization;
        let owner = self.metal.make_render_buffer(
            &mut self.execution,
            bufferType,
            bufferFlags,
            sizeInBytes,
            mapped_once,
        );
        unsafe { rcp::from_ptr(Box::into_raw(Box::new(owner)).cast::<RenderBuffer>()) }
    }

    fn makeImageTexture(
        &mut self,
        width: u32,
        height: u32,
        mipLevelCount: u32,
        format: GPUTextureFormat,
        imageData: &[u8],
        blockWidth: u8,
        blockHeight: u8,
        srgb: bool,
        generateRemainingMips: bool,
    ) -> rcp<Texture> {
        let source_format = match format {
            GPUTextureFormat::rgba32 => mechanical_metal::TextureFormat::rgba32,
            GPUTextureFormat::bc7 => mechanical_metal::TextureFormat::bc7,
            GPUTextureFormat::astc => mechanical_metal::TextureFormat::astc,
            GPUTextureFormat::etc2 => mechanical_metal::TextureFormat::etc2,
            GPUTextureFormat::bc1 => mechanical_metal::TextureFormat::bc1,
            GPUTextureFormat::bc2 => mechanical_metal::TextureFormat::bc2,
            GPUTextureFormat::bc3 => mechanical_metal::TextureFormat::bc3,
        };
        let Some(native) = self.metal.make_image_texture(
            &mut self.execution,
            width,
            height,
            mipLevelCount,
            Arc::from(imageData),
            source_format,
            blockWidth,
            blockHeight,
            srgb,
            generateRemainingMips,
        ) else {
            return rcp::new();
        };
        unsafe { rcp::from_ptr(Box::into_raw(Box::new(native)).cast::<Texture>()) }
    }

    unsafe fn ensureCanvasBacking(&mut self, canvas: *mut RenderCanvas) {
        let canvas = unsafe { &mut *canvas };
        if canvas.isBacked() {
            return;
        }
        let (width, height) = (canvas.width(), canvas.height());
        let Some((texture_metal, target_metal, texture_descriptor)) = self
            .metal
            .make_canvas_backing(&mut self.execution, width, height)
        else {
            return;
        };
        let texture =
            unsafe { rcp::from_ptr(Box::into_raw(Box::new(texture_metal)).cast::<Texture>()) };

        let target_owner = MechanicalRenderTargetOwner::new(
            target_metal,
            None,
            width,
            height,
            &mut self.execution,
        );
        let target = unsafe { rcp::from_ptr(Box::into_raw(target_owner).cast::<RenderTarget>()) };
        canvas.setBacking(texture, target);
        // The canonical source descriptor remains live through setBacking,
        // then its original +1 is released.
        self.execution.owner_event(
            "RC-TD-CANVAS",
            crate::mechanical_port::source::renderer::src::metal::render_context_metal_impl_mm::source_execution::OwnerEventPhase::LastUse,
            texture_descriptor,
        );
        self.execution.retire_handle(texture_descriptor);
        self.execution.owner_event(
            "RC-TD-CANVAS",
            crate::mechanical_port::source::renderer::src::metal::render_context_metal_impl_mm::source_execution::OwnerEventPhase::Release,
            texture_descriptor,
        );
    }

    #[cfg(feature = "native-ore-metal-experimental")]
    fn makeOreContext(&mut self) -> Option<Box<OreContext>> {
        // The source lazily creates its shared queue when ORE is requested
        // before the renderer's first flush.
        let handle = self.metal.make_ore_context(&mut self.execution)?;
        let owner = self.execution.take_ore_context_owner(handle)?;
        let context = owner.downcast::<OreContextMetal>().ok()?;
        let errors = self.in_flight_tracker.error_state();
        context.set_async_error_hook(Some(Arc::new(move |error| {
            errors.record_error(Some(error));
        })));
        context.attach_external_rive_hazard_tracker(Some(self.rive_hazard_tracker.clone()));
        *self.ore_batch_finalizer.borrow_mut() = Some(context.external_batch_finalizer());
        Some(Box::new(OreContext::Metal(Rc::new(RefCell::new(*context)))))
    }

    #[cfg(all(
        not(feature = "native-ore-metal-experimental"),
        any(
            feature = "native-ore-vulkan-experimental",
            feature = "native-webgpu-experimental",
            feature = "ore-gl"
        )
    ))]
    fn makeOreContext(&mut self) -> Option<Box<OreContext>> {
        None
    }

    fn resizeFlushUniformBuffer(&mut self, sizeInBytes: usize) {
        self.resize_uniform_ring(FLUSH_UNIFORM_RING, sizeInBytes);
    }

    fn resizePathBuffer(&mut self, sizeInBytes: usize, _: StorageBufferStructure) {
        self.resize_storage_ring(PATH_RING, sizeInBytes);
    }

    fn resizePaintAuxBuffer(&mut self, sizeInBytes: usize, _: StorageBufferStructure) {
        self.resize_storage_ring(PAINT_AUX_RING, sizeInBytes);
    }

    fn resizeContourBuffer(&mut self, sizeInBytes: usize, _: StorageBufferStructure) {
        self.resize_storage_ring(CONTOUR_RING, sizeInBytes);
    }

    fn resizeGradSpanBuffer(&mut self, sizeInBytes: usize) {
        self.resize_vertex_ring(GRAD_SPAN_RING, sizeInBytes);
    }

    fn resizeTessVertexSpanBuffer(&mut self, sizeInBytes: usize) {
        self.resize_vertex_ring(TESS_VERTEX_SPAN_RING, sizeInBytes);
    }

    fn resizeTriangleVertexBuffer(&mut self, sizeInBytes: usize) {
        self.resize_vertex_ring(TRIANGLE_RING, sizeInBytes);
    }

    fn resizeImageRectInstanceBuffer(&mut self, sizeInBytes: usize) {
        self.resize_vertex_ring(IMAGE_RECT_INSTANCE_RING, sizeInBytes);
    }

    fn resizeImageMeshInstanceBuffer(&mut self, sizeInBytes: usize) {
        self.resize_vertex_ring(IMAGE_MESH_INSTANCE_RING, sizeInBytes);
    }

    fn prepareToFlush(&mut self, _: u64, _: u64) {
        #[cfg(test)]
        if take_panic_before_prepare_flush() {
            panic!("forced unwind before source prepareToFlush");
        }
        self.metal.prepare_to_flush();
    }

    fn mapFlushUniformBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(FLUSH_UNIFORM_RING, size)
    }

    fn mapPathBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(PATH_RING, size)
    }

    fn mapPaintAuxBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(PAINT_AUX_RING, size)
    }

    fn mapContourBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(CONTOUR_RING, size)
    }

    fn mapGradSpanBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(GRAD_SPAN_RING, size)
    }

    fn mapTessVertexSpanBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(TESS_VERTEX_SPAN_RING, size)
    }

    fn mapTriangleVertexBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(TRIANGLE_RING, size)
    }

    fn mapImageRectInstanceBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(IMAGE_RECT_INSTANCE_RING, size)
    }

    fn mapImageMeshInstanceBuffer(&mut self, size: usize) -> *mut c_void {
        self.map_ring(IMAGE_MESH_INSTANCE_RING, size)
    }

    fn unmapFlushUniformBuffer(&mut self, size: usize) {
        self.unmap_ring(FLUSH_UNIFORM_RING, size);
    }

    fn unmapPathBuffer(&mut self, size: usize) {
        self.unmap_ring(PATH_RING, size);
    }

    fn unmapPaintAuxBuffer(&mut self, size: usize) {
        self.unmap_ring(PAINT_AUX_RING, size);
    }

    fn unmapContourBuffer(&mut self, size: usize) {
        self.unmap_ring(CONTOUR_RING, size);
    }

    fn unmapGradSpanBuffer(&mut self, size: usize) {
        self.unmap_ring(GRAD_SPAN_RING, size);
    }

    fn unmapTessVertexSpanBuffer(&mut self, size: usize) {
        self.unmap_ring(TESS_VERTEX_SPAN_RING, size);
    }

    fn unmapTriangleVertexBuffer(&mut self, size: usize) {
        self.unmap_ring(TRIANGLE_RING, size);
    }

    fn unmapImageRectInstanceBuffer(&mut self, size: usize) {
        self.unmap_ring(IMAGE_RECT_INSTANCE_RING, size);
    }

    fn unmapImageMeshInstanceBuffer(&mut self, size: usize) {
        self.unmap_ring(IMAGE_MESH_INSTANCE_RING, size);
    }

    fn resizeGradientTexture(&mut self, width: u32, height: u32) {
        self.metal
            .resize_gradient(&mut self.execution, width, height);
    }

    fn resizeTessellationTexture(&mut self, width: u32, height: u32) {
        self.metal
            .resize_tessellation(&mut self.execution, width, height);
    }

    fn resizeFeatherAtlasTexture(&mut self, width: u32, height: u32) {
        self.metal
            .resize_feather(&mut self.execution, width, height);
    }

    unsafe fn flush(&mut self, descriptor: &FlushDescriptor) {
        let Some(target) = descriptor.renderTarget else {
            return;
        };
        let Some(command) = descriptor
            .externalCommandBuffer
            .and_then(|pointer| unsafe { Self::command_handle(pointer.as_ptr()) })
        else {
            return;
        };
        let target = unsafe { &mut *target.as_ptr().cast::<MechanicalRenderTargetOwner>() };
        unsafe {
            self.metal
                .flush(&mut self.execution, descriptor, &mut target.metal, command);
        }
    }

    unsafe fn postFlush(&mut self, resources: &FlushResources) {
        if let Some(command) = unsafe { Self::command_handle(resources.externalCommandBuffer) } {
            // Install the product completion continuation as part of the
            // source postFlush callback.  It runs only after that callback
            // releases the raw ring-lock pointer; a separately registered
            // command-buffer handler would have no FIFO ordering guarantee.
            let continuation = self
                .completion_slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take()
                .map(|continuation| {
                    let slot = Mutex::new(Some(continuation));
                    Arc::new(move |result: Result<(), String>| {
                        if let Some(callback) = slot
                            .lock()
                            .unwrap_or_else(|poison| poison.into_inner())
                            .take()
                        {
                            callback(result);
                        }
                    }) as Arc<dyn Fn(Result<(), String>) + Send + Sync + 'static>
                });
            unsafe {
                self.metal
                    .post_flush(&mut self.execution, command, continuation)
            };
            #[cfg(test)]
            if take_panic_after_post_flush() {
                panic!("forced unwind after source postFlush callback installation");
            }
        }
    }

    fn makeCommandBuffer(&mut self) -> *mut c_void {
        self.metal
            .make_command_buffer(&mut self.execution)
            .map_or(core::ptr::null_mut(), |handle| {
                Box::into_raw(Box::new(handle)).cast()
            })
    }

    unsafe fn commitCommandBuffer(&mut self, commandBuffer: *mut c_void) {
        let Some(commandBuffer) = NonNull::new(commandBuffer.cast::<Handle>()) else {
            return;
        };
        let handle = unsafe { *Box::from_raw(commandBuffer.as_ptr()) };
        self.metal
            .commit_command_buffer(&mut self.execution, Some(handle));
    }

    fn secondsNow(&self) -> f64 {
        self.clock_origin.elapsed().as_secs_f64()
    }
}

#[derive(Default)]
struct MechanicalCompletionState {
    complete: Mutex<bool>,
    error: Mutex<Option<String>>,
    on_error: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    wake: Condvar,
}

/// CPU-side wait token for the exact source command buffer. The token owns no
/// Metal command object: `commitCommandBuffer` still consumes the retained
/// command-buffer owner, while the source `postFlush` completion block owns
/// only this state until it has released the ring-lock pointer and observed
/// Metal's terminal result.
#[derive(Clone, Default)]
pub(super) struct MechanicalCompletionToken {
    state: Arc<MechanicalCompletionState>,
}

impl MechanicalCompletionToken {
    fn is_complete(&self) -> bool {
        *self
            .state
            .complete
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn error(&self) -> Option<String> {
        self.state
            .error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    fn set_error_hook(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        let fire_now = {
            let complete = self
                .state
                .complete
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if *complete {
                self.state
                    .error
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .is_some()
            } else {
                *self
                    .state
                    .on_error
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner()) = Some(hook.clone());
                false
            }
        };
        if fire_now {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || hook()));
        }
    }

    fn mark_complete(&self, result: Result<(), String>) {
        let failed = result.is_err();
        if let Err(error) = result {
            *self
                .state
                .error
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(error);
        }
        let hook = {
            let mut complete = self
                .state
                .complete
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            *complete = true;
            self.state.wake.notify_all();
            self.state
                .on_error
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take()
        };
        if failed {
            if let Some(hook) = hook {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || hook()));
            }
        }
    }

    pub(super) fn wait(&self) -> Result<(), RendererError> {
        let mut complete = self
            .state
            .complete
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        while !*complete {
            complete = self
                .state
                .wake
                .wait(complete)
                .unwrap_or_else(|poison| poison.into_inner());
        }
        if let Some(error) = self
            .state
            .error
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
        {
            return Err(RendererError::NativeMetal(error));
        }
        Ok(())
    }
}

/// A source frame has already committed its render command before the
/// presentation command is allocated.  Every fallible operation after that
/// point must keep the context/ring completion alive until the committed work
/// has retired; otherwise an error or unwind can drop the frame while the
/// post-flush callback still owns a pointer into its pinned context.
struct CommittedFrameWaitGuard {
    completions: Vec<MechanicalCompletionToken>,
    command: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    tracker: Option<Arc<InFlightTracker>>,
}

impl CommittedFrameWaitGuard {
    #[cfg(test)]
    fn new(completion: MechanicalCompletionToken) -> Self {
        Self {
            completions: vec![completion],
            command: None,
            tracker: None,
        }
    }

    fn with_command(
        completion: MechanicalCompletionToken,
        command: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    ) -> Self {
        Self {
            completions: vec![completion],
            command: Some(command),
            tracker: None,
        }
    }

    fn with_commands(
        completions: Vec<MechanicalCompletionToken>,
        command: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        tracker: Option<Arc<InFlightTracker>>,
    ) -> Self {
        Self {
            completions,
            command: Some(command),
            tracker,
        }
    }

    fn disarm(&mut self) {
        self.completions.clear();
        self.command = None;
        self.tracker = None;
    }
}

impl Drop for CommittedFrameWaitGuard {
    fn drop(&mut self) {
        // Metal documents `waitUntilCompleted` as waiting for the command and
        // all completion handlers. That is the terminal lifetime seam for the
        // raw SourceMutex pointer; a separately published token alone cannot
        // prove all handlers have retired. If an unwind occurs after `postFlush`
        // armed handlers on the command buffer but before `commit_command_buffer`
        // ran (for example during readback encoding or `presentDrawable:`),
        // commit it here so Metal executes every armed handler and unlocks all
        // ring slots instead of deadlocking on `completion.wait()`.
        if let Some(command) = self.command.take() {
            if command.status() == MTLCommandBufferStatus::NotEnqueued {
                command.commit();
            }
            if command.status() != MTLCommandBufferStatus::NotEnqueued {
                command.waitUntilCompleted();
            }
        }
        for completion in self.completions.drain(..) {
            let _ = completion.wait();
        }
        if let Some(tracker) = self.tracker.take() {
            tracker.mark_committed_through_encoded();
        }
    }
}

/// Guarantees a presentation completion callback runs at most once,
/// including on early pre-commit failure or unwind, and contains callback
/// panics so they never escape across Metal's foreign completion thread.
struct OneShotOnDrop(Option<Box<dyn FnOnce() + Send>>);

impl OneShotOnDrop {
    fn run(&mut self) -> Result<(), String> {
        if let Some(callback) = self.0.take() {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(callback)).is_err() {
                return Err("Metal presentation completion callback panicked".into());
            }
        }
        Ok(())
    }
}

impl Drop for OneShotOnDrop {
    fn drop(&mut self) {
        let _ = self.run();
    }
}

struct InFlightSubmission {
    min_flush_serial: u64,
    max_flush_serial: u64,
    is_render: bool,
    command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    completions: Vec<MechanicalCompletionToken>,
}

#[derive(Default)]
struct AsyncErrorInner {
    pending_async_error: Option<String>,
    async_gpu_failed: bool,
}

#[derive(Default)]
struct AsyncErrorState {
    inner: Mutex<AsyncErrorInner>,
}

impl AsyncErrorState {
    fn lock(&self) -> MutexGuard<'_, AsyncErrorInner> {
        self.inner
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn record_error(&self, error: Option<String>) {
        let Some(error) = error else {
            return;
        };
        let mut inner = self.lock();
        inner.async_gpu_failed = true;
        inner.pending_async_error.get_or_insert(error);
    }

    fn clear_pending_if_eq(&self, error: &str) {
        let mut inner = self.lock();
        if inner.pending_async_error.as_deref() == Some(error) {
            inner.pending_async_error = None;
        }
    }

    fn has_error(&self) -> bool {
        let inner = self.lock();
        inner.async_gpu_failed || inner.pending_async_error.is_some()
    }

    fn take_error(&self) -> Option<String> {
        self.lock().pending_async_error.take()
    }
}

#[derive(Default)]
struct InFlightTrackerState {
    encoded_flush_serial: u64,
    committed_flush_serial: u64,
    in_flight: Vec<InFlightSubmission>,
}

/// Shared, `RefCell`-independent tracker for committed Metal submissions and
/// asynchronous GPU failures so `RiveRenderBufferHandle::map_mut`, health
/// queries, and ORE error hooks never bypass synchronization when
/// `MechanicalRenderContext` is mutably borrowed.
#[derive(Default)]
pub(crate) struct InFlightTracker {
    state: Mutex<InFlightTrackerState>,
    errors: Arc<AsyncErrorState>,
}

impl InFlightTracker {
    fn lock(&self) -> MutexGuard<'_, InFlightTrackerState> {
        self.state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn error_state(&self) -> Arc<AsyncErrorState> {
        Arc::clone(&self.errors)
    }

    /// Returns `(encoded_flush_serial, committed_flush_serial)`.
    /// Whenever `encoded > committed`, flushes `(committed + 1)..=encoded`
    /// reside on the current uncommitted `SharedFrameCommandBuffer`.
    pub(crate) fn flush_serial_snapshot(&self) -> (u64, u64) {
        let state = self.lock();
        (state.encoded_flush_serial, state.committed_flush_serial)
    }

    fn record_encoded_render_flush(&self) -> u64 {
        let mut state = self.lock();
        state.encoded_flush_serial = state.encoded_flush_serial.wrapping_add(1);
        state.encoded_flush_serial
    }

    fn mark_committed_through(&self, serial: u64) {
        let mut state = self.lock();
        if serial > state.committed_flush_serial {
            state.committed_flush_serial = serial;
        }
        Self::retire_completed_locked(&mut state);
    }

    fn mark_committed_through_encoded(&self) {
        let mut state = self.lock();
        state.committed_flush_serial = state.encoded_flush_serial;
        Self::retire_completed_locked(&mut state);
    }

    fn retire_completed_locked(state: &mut InFlightTrackerState) {
        state.in_flight.retain(|entry| {
            !entry
                .completions
                .iter()
                .all(MechanicalCompletionToken::is_complete)
        });
    }

    fn retire_completed(&self) {
        let mut state = self.lock();
        Self::retire_completed_locked(&mut state);
    }

    fn push_render_submission(
        &self,
        min_flush_serial: u64,
        max_flush_serial: u64,
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        completions: Vec<MechanicalCompletionToken>,
    ) {
        let mut state = self.lock();
        Self::retire_completed_locked(&mut state);
        if max_flush_serial > state.committed_flush_serial {
            state.committed_flush_serial = max_flush_serial;
        }
        state.in_flight.push(InFlightSubmission {
            min_flush_serial,
            max_flush_serial,
            is_render: true,
            command_buffer,
            completions,
        });
    }

    /// Waits for every committed render command buffer containing any flush
    /// with serial `<= target_serial` (`min_flush_serial <= target_serial`)
    /// without holding the tracker lock across GPU waits.
    /// Each submission records any GPU error once directly into `self.errors`
    /// before `mark_complete`, so waiting/retiring never re-inserts an already
    /// reported error.
    pub(crate) fn wait_until_flush_serial_completed(&self, target_serial: u64) {
        if target_serial == 0 {
            return;
        }
        let mut to_wait = Vec::new();
        {
            let mut state = self.lock();
            let mut index = 0;
            while let Some(entry) = state.in_flight.get(index) {
                if entry.is_render && entry.min_flush_serial <= target_serial {
                    debug_assert!(entry.max_flush_serial >= entry.min_flush_serial);
                    to_wait.push(state.in_flight.remove(index));
                } else {
                    index = index.saturating_add(1);
                }
            }
            Self::retire_completed_locked(&mut state);
        }
        for entry in to_wait {
            if entry.command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                entry.command_buffer.waitUntilCompleted();
            }
            for completion in entry.completions {
                let _ = completion.wait();
            }
        }
    }

    pub(crate) fn drain(&self) {
        let drained = std::mem::take(&mut self.lock().in_flight);
        for entry in drained {
            if entry.command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                entry.command_buffer.waitUntilCompleted();
            }
            for completion in entry.completions {
                let _ = completion.wait();
            }
        }
    }

    pub(crate) fn has_async_gpu_error(&self) -> bool {
        self.errors.has_error()
    }

    pub(crate) fn clear_pending_error_if_eq(&self, error: &str) {
        self.errors.clear_pending_if_eq(error);
    }

    pub(crate) fn take_async_error(&self) -> Option<String> {
        self.retire_completed();
        self.errors.take_error()
    }

    #[cfg(test)]
    fn last_completion(&self) -> Option<MechanicalCompletionToken> {
        self.lock()
            .in_flight
            .last()
            .and_then(|entry| entry.completions.last().cloned())
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.lock().in_flight.is_empty()
    }
}

/// Source completion is the lifetime authority for a committed frame. A
/// presentation failure must never hide a source/ring failure, including when
/// both command buffers report errors.
fn finish_present_result(
    source: Result<(), RendererError>,
    presentation: Result<(), RendererError>,
) -> Result<(), RendererError> {
    match (source, presentation) {
        (Err(source), _) => Err(source),
        (Ok(()), Err(presentation)) => Err(presentation),
        (Ok(()), Ok(())) => Ok(()),
    }
}

#[cfg(test)]
#[allow(clippy::expect_used, clippy::indexing_slicing)]
mod committed_frame_guard_tests {
    use super::{
        CommittedFrameWaitGuard, MechanicalCompletionToken, finish_present_result,
        inject_panic_after_post_flush_once,
    };
    use crate::RendererError;
    use crate::native_metal::NativeMetalFactory;
    use nux_render_api::RenderCanvas;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn committed_guard_waits_for_source_completion_on_unwind_path() {
        let completion = MechanicalCompletionToken::default();
        let signal = completion.clone();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            signal.mark_complete(Ok(()));
        });
        let started = Instant::now();
        {
            let _guard = CommittedFrameWaitGuard::new(completion);
        }
        assert!(started.elapsed() >= Duration::from_millis(10));
        worker.join().unwrap();
    }

    #[test]
    fn product_completion_before_source_unlock_does_not_release_guard() {
        let completion = MechanicalCompletionToken::default();
        let source_unlocked = Arc::new(AtomicBool::new(false));

        // This models the product callback being invoked first. It cannot
        // publish the token: the raw source callback owns publication only
        // after it has released the ring-lock pointer.
        let product_callback = || {
            assert!(!source_unlocked.load(Ordering::Acquire));
        };
        product_callback();

        let source_completion = completion.clone();
        let source_unlocked_for_worker = Arc::clone(&source_unlocked);
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            source_unlocked_for_worker.store(true, Ordering::Release);
            source_completion.mark_complete(Ok(()));
        });

        let started = Instant::now();
        {
            let _guard = CommittedFrameWaitGuard::new(completion);
        }
        assert!(source_unlocked.load(Ordering::Acquire));
        assert!(started.elapsed() >= Duration::from_millis(10));
        worker.join().unwrap();
    }

    #[test]
    fn presentation_result_matrix_preserves_source_first_precedence() {
        let source_error = || Err(RendererError::NativeMetal("source failed".into()));
        let presentation_error = || Err(RendererError::NativeMetal("presentation failed".into()));

        assert!(finish_present_result(Ok(()), Ok(())).is_ok());
        assert!(matches!(
            finish_present_result(Ok(()), presentation_error()),
            Err(RendererError::NativeMetal(message)) if message == "presentation failed"
        ));
        assert!(matches!(
            finish_present_result(source_error(), Ok(())),
            Err(RendererError::NativeMetal(message)) if message == "source failed"
        ));
        assert!(matches!(
            finish_present_result(source_error(), presentation_error()),
            Err(RendererError::NativeMetal(message)) if message == "source failed"
        ));
    }

    #[test]
    fn committed_guard_waits_during_unwind_before_context_can_drop() {
        let completion = MechanicalCompletionToken::default();
        let signal = completion.clone();
        let worker = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            signal.mark_complete(Ok(()));
        });
        let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = CommittedFrameWaitGuard::new(completion);
            panic!("forced presentation allocation unwind");
        }));
        assert!(panic_result.is_err());
        worker.join().unwrap();
    }

    #[test]
    fn real_source_submission_unwind_waits_for_raw_ring_callback() {
        let factory = NativeMetalFactory::new(4, 4).expect("native Metal test factory");
        let frame = factory.begin_frame(0).expect("source frame");
        inject_panic_after_post_flush_once();
        let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = frame.finish_for_benchmark();
        }));
        assert!(
            panic_result.is_err(),
            "actual postFlush unwind was not injected"
        );

        // Cycle the three exact source slots plus one reuse. If recovery had
        // returned before the raw callback unlocked its member pointer, this
        // fourth frame would block or touch a destroyed/still-held slot.
        for _ in 0..4 {
            let frame = factory
                .begin_frame(0)
                .expect("frame after recovered unwind");
            frame
                .finish_for_benchmark()
                .expect("source ring remained reusable after unwind");
        }
    }

    #[test]
    fn canvas_submission_retires_before_the_last_factory_owner_drops() {
        let factory = NativeMetalFactory::new(4, 4).expect("native Metal test factory");
        let weak = Rc::downgrade(&factory.mechanical_context().unwrap());
        let mut canvas = factory.make_metal_render_canvas(4, 4).unwrap();
        canvas.begin_frame(0xff123456).unwrap().finish().unwrap();
        let completion = {
            let mechanical = weak.upgrade().unwrap();
            let mechanical = mechanical.borrow();
            mechanical
                .in_flight_tracker
                .last_completion()
                .expect("committed canvas fence")
        };
        drop(canvas);
        drop(factory);
        assert!(
            weak.upgrade().is_none(),
            "submission must not create an owner cycle"
        );
        assert!(
            completion.is_complete(),
            "source ring callback must retire before context teardown"
        );
    }

    #[test]
    fn canvas_submission_unwind_commits_and_retires_its_armed_callback() {
        let factory = NativeMetalFactory::new(4, 4).expect("native Metal test factory");
        let mut canvas = factory.make_metal_render_canvas(4, 4).unwrap();
        let frame = canvas.begin_frame(0).unwrap();
        inject_panic_after_post_flush_once();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            frame.finish().unwrap();
        }));
        assert!(
            result.is_err(),
            "actual canvas postFlush unwind was not injected"
        );
        assert!(
            factory
                .mechanical_context()
                .unwrap()
                .borrow()
                .in_flight_tracker
                .is_empty()
        );
        for _ in 0..4 {
            canvas.begin_frame(0).unwrap().finish().unwrap();
        }
        drop(canvas);
        drop(factory);
    }

    #[test]
    fn committed_guard_commits_uncommitted_command_buffer_on_unwind() {
        use objc2::rc::autoreleasepool;
        use objc2_metal::{MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandQueue, MTLDevice};

        let factory = NativeMetalFactory::new(4, 4).expect("native Metal test factory");
        let queue = factory
            .retained_metal_device()
            .newCommandQueue()
            .expect("Metal command queue");
        autoreleasepool(|_| {
            let cb = queue.commandBuffer().expect("uncommitted command buffer");
            let token = MechanicalCompletionToken::default();
            let token_for_handler = token.clone();
            let block = block2::RcBlock::new(
                move |_cb: std::ptr::NonNull<
                    objc2::runtime::ProtocolObject<dyn MTLCommandBuffer>,
                >| {
                    token_for_handler.mark_complete(Ok(()));
                },
            );
            unsafe {
                cb.addCompletedHandler(std::ptr::from_ref(&*block).cast_mut());
            }
            assert_eq!(cb.status(), MTLCommandBufferStatus::NotEnqueued);
            let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _guard = CommittedFrameWaitGuard::with_command(token.clone(), cb.clone());
                panic!("simulated unwind before commit_command_buffer");
            }));
            assert!(panic_result.is_err());
            assert!(
                token.is_complete(),
                "Drop must commit a NotEnqueued command buffer so armed handlers retire instead of deadlocking"
            );
            assert_ne!(cb.status(), MTLCommandBufferStatus::NotEnqueued);
        });
    }

    #[test]
    fn frame_command_batch_coalesces_ore_canvases_and_present_into_one_command_buffer() {
        use super::METAL_BUFFER_RING_SIZE;
        use nux_render_api::{BlendMode, Factory, FillRule, ImageSampler, RawPath, RenderPaintStyle, Renderer};
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLDevice, MTLPixelFormat, MTLResourceOptions};
        use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

        let mut factory = NativeMetalFactory::new(16, 16).expect("native Metal test factory");
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(16.0, 16.0));
        layer.setMaximumDrawableCount(3);

        // Build 4 PushIsolation-like canvases (exceeding upstream kBufferRingSize=3
        // in a single frame!) + a solid green path.
        let mut canvases: Vec<_> = (0..4)
            .map(|_| factory.make_metal_render_canvas(16, 16).expect("canvas"))
            .collect();
        let mut raw = RawPath::new();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.line_to(0.0, 16.0);
        raw.close();
        let rect = factory.make_render_path(raw, FillRule::NonZero);
        let mut paint = factory.make_render_paint();
        paint.style(RenderPaintStyle::Fill);
        paint.color(0xff20_c040);

        // 1. Async coalesced batch: ORE + 4 canvases + screen present -> 1 CB!
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            let ore_ready = factory.begin_batch_ore_frame().expect("begin batch ORE");
            if ore_ready {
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
                screen.draw_image(Some(img.as_ref()), ImageSampler::LINEAR_CLAMP, BlendMode::SrcOver, 1.0);
            }
            let done = Arc::new(AtomicBool::new(false));
            let done_cb = Arc::clone(&done);
            screen
                .finish_with_readback_and_completion(
                    None,
                    Some(Box::new(move || {
                        done_cb.store(true, Ordering::Release);
                    })),
                )
                .expect("coalesced async present");
            assert_eq!(
                factory.last_frame_command_buffer_count(),
                1,
                "ORE + 4 PushIsolation canvases + Screen + Present must coalesce into 1 MTLCommandBuffer"
            );
            factory.wait_for_gpu().expect("wait for coalesced frame");
            assert!(done.load(Ordering::Acquire));
        });

        // 2. Readback coalesced batch: ORE + 4 canvases + Screen + Readback + Present -> 1 CB, exact pixels!
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            let stride = 256_usize;
            let readback_buf = factory
                .retained_metal_device()
                .newBufferWithLength_options(stride * 16, MTLResourceOptions::StorageModeShared)
                .expect("readback buffer");
            let readback = crate::native_metal::NativeMetalReadback::new(
                &drawable.texture(),
                &readback_buf,
                stride,
            )
            .expect("valid readback");

            factory.begin_frame_command_batch();
            if factory.begin_batch_ore_frame().expect("begin batch ORE") {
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
            let img = canvases[3].render_image();
            screen.draw_image(
                Some(img.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            screen
                .finish_with_readback(Some(&readback))
                .expect("coalesced readback present");
            assert_eq!(
                factory.last_frame_command_buffer_count(),
                1,
                "Readback frame with ORE + 4 canvases + Screen + Blit + Present must coalesce into 1 CB"
            );
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    objc2_metal::MTLBuffer::contents(&*readback_buf).as_ptr().cast::<u8>(),
                    stride * 16,
                )
            };
            // BGRA8 for ARGB 0xff20_c040 -> [0x40, 0xc0, 0x20, 0xff]
            let px = &bytes[8 * stride + 8 * 4..8 * stride + 8 * 4 + 4];
            assert!((px[0] as i32 - 0x40).abs() <= 2, "B mismatch: {px:?}");
            assert!((px[1] as i32 - 0xc0).abs() <= 2, "G mismatch: {px:?}");
            assert!((px[2] as i32 - 0x20).abs() <= 2, "R mismatch: {px:?}");
            assert_eq!(px[3], 0xff, "A mismatch: {px:?}");
        });

        // 3. Auto-split past `METAL_BUFFER_RING_SIZE` canvases in one frame never deadlocks!
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            for _ in 0..(METAL_BUFFER_RING_SIZE + 2) {
                let mut cf = canvases[0].begin_frame(0xff10_2030).expect("canvas frame");
                cf.renderer().draw_path(rect.as_ref(), paint.as_ref());
                cf.finish().expect("overflow batched canvas");
            }
            let screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen frame");
            screen.finish().expect("overflow batched present");
            assert_eq!(
                factory.last_frame_command_buffer_count(),
                2,
                "exceeding METAL_BUFFER_RING_SIZE flushes must auto-split cleanly into 2 CBs"
            );
            factory.wait_for_gpu().expect("drain split frame");
        });

        // 4. Multiple interleaved ORE slices in one frame share ONE CB & ONE ORE slot!
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            let had_ore = factory.begin_batch_ore_frame().expect("ORE slice 1");
            if had_ore {
                factory.end_batch_ore_frame();
                assert!(factory.begin_batch_ore_frame().expect("ORE slice 2"));
                factory.end_batch_ore_frame();
                assert!(factory.begin_batch_ore_frame().expect("ORE slice 3"));
                factory.end_batch_ore_frame();
                assert!(factory.begin_batch_ore_frame().expect("ORE slice 4"));
                factory.end_batch_ore_frame();
            }
            let screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen frame");
            screen.finish().expect("multi-ORE batched present");
            if had_ore {
                assert_eq!(
                    factory.last_frame_command_buffer_count(),
                    1,
                    "multiple ORE slices in one frame must share 1 MTLCommandBuffer"
                );
            }
            factory.wait_for_gpu().expect("drain multi-ORE frame");
        });

        // 5. Aborting a batch with armed canvases & ORE retires cleanly without stranding ring locks!
        factory.begin_frame_command_batch();
        if factory.begin_batch_ore_frame().expect("ORE before abort") {
            factory.end_batch_ore_frame();
        }
        for canvas in &mut canvases {
            let mut cf = canvas.begin_frame(0xff11_2233).expect("canvas before abort");
            cf.renderer().draw_path(rect.as_ref(), paint.as_ref());
            cf.finish().expect("batched canvas before abort");
        }
        factory.abort_frame_command_batch();
        // Run METAL_BUFFER_RING_SIZE + 3 subsequent flushes to prove 0 ring locks leaked.
        for _ in 0..(METAL_BUFFER_RING_SIZE + 3) {
            canvases[0].begin_frame(0).unwrap().finish().unwrap();
        }
        factory.wait_for_gpu().expect("drain post-abort flushes");
    }

    #[test]
    fn mutable_render_buffer_multi_flush_coalesced_cross_frame_and_intra_frame_safety() {
        use nux_render_api::{
            BlendMode, Factory, ImageSampler, RenderBufferFlags, RenderBufferType, Renderer,
        };
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLBuffer, MTLDevice, MTLPixelFormat, MTLResourceOptions};
        use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

        let mut factory = NativeMetalFactory::new(32, 32).expect("native Metal test factory");
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(32.0, 32.0));
        layer.setMaximumDrawableCount(3);

        let image = factory
            .upload_rgba8_premul_srgb(1, 1, 4, &[255, 64, 32, 255])
            .expect("1x1 image");
        let mut vertices = factory.make_render_buffer(
            RenderBufferType::Vertex,
            RenderBufferFlags::None,
            4 * 2 * std::mem::size_of::<f32>(),
        );
        let mut uvs = factory.make_render_buffer(
            RenderBufferType::Vertex,
            RenderBufferFlags::MappedOnceAtInitialization,
            4 * 2 * std::mem::size_of::<f32>(),
        );
        for (dst, src) in uvs
            .map_mut()
            .chunks_exact_mut(4)
            .zip([0.0_f32, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0])
        {
            dst.copy_from_slice(&src.to_ne_bytes());
        }
        uvs.unmap();
        let mut indices = factory.make_render_buffer(
            RenderBufferType::Index,
            RenderBufferFlags::MappedOnceAtInitialization,
            6 * std::mem::size_of::<u16>(),
        );
        for (dst, src) in indices
            .map_mut()
            .chunks_exact_mut(2)
            .zip([0_u16, 1, 2, 0, 2, 3])
        {
            dst.copy_from_slice(&src.to_ne_bytes());
        }
        indices.unmap();

        let write_quad = |buf: &mut dyn nux_render_api::RenderBuffer, x0: f32, y0: f32, x1: f32, y1: f32| {
            let coords = [x0, y0, x1, y0, x1, y1, x0, y1];
            for (dst, src) in buf.map_mut().chunks_exact_mut(4).zip(coords) {
                dst.copy_from_slice(&src.to_ne_bytes());
            }
            buf.unmap();
        };

        let mut canvases: Vec<_> = (0..4)
            .map(|_| factory.make_metal_render_canvas(32, 32).expect("canvas"))
            .collect();

        // 1. Intra-frame wrap-around (P1 #2 Bug B): 4 flushes in ONE batched
        //    frame mutating the SAME 3-slot RiveRenderBuffer must detect
        //    `required_serial > committed_flush_serial`, auto-split `shared_cb`,
        //    and wait before overwriting slot 0.
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            for (idx, canvas) in canvases.iter_mut().enumerate() {
                let x0 = (idx as f32) * 8.0;
                write_quad(vertices.as_mut(), x0, 0.0, x0 + 8.0, 32.0);
                let mut cf = canvas.begin_frame(0xff00_0000).expect("canvas frame");
                cf.renderer().draw_image_mesh(
                    Some(image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    Some(vertices.as_ref()),
                    Some(uvs.as_ref()),
                    Some(indices.as_ref()),
                    4,
                    6,
                    BlendMode::SrcOver,
                    1.0,
                );
                cf.finish().expect("batched canvas finish");
            }
            let mut screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen frame");
            let img = canvases[0].render_image();
            screen.draw_image(
                Some(img.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            screen.finish().expect("intra-frame split present");
            assert!(
                factory.last_frame_command_buffer_count() >= 2,
                "4-flush wrap of a 3-slot mutable RenderBuffer in one frame must auto-split shared_cb"
            );
            factory.wait_for_gpu().expect("drain intra-frame wrap");
        });

        // 2. Cross-frame 2-flush coalesced pipelining (P1 #2 Bug A): 6 consecutive
        //    pipelined frames, each mutating the same RenderBuffer on BOTH an
        //    offscreen canvas and the screen draw (2 flushes per coalesced CB).
        for frame_idx in 0..6_usize {
            autoreleasepool(|_| {
                let Some(drawable) = layer.nextDrawable() else {
                    return;
                };
                factory.begin_frame_command_batch();
                // Flush 1 (canvas): write left half
                write_quad(vertices.as_mut(), 0.0, 0.0, 16.0, 32.0);
                {
                    let mut cf = canvases[0].begin_frame(0x0000_0000).expect("canvas");
                    cf.renderer().draw_image_mesh(
                        Some(image.as_ref()),
                        ImageSampler::LINEAR_CLAMP,
                        Some(vertices.as_ref()),
                        Some(uvs.as_ref()),
                        Some(indices.as_ref()),
                        4,
                        6,
                        BlendMode::SrcOver,
                        1.0,
                    );
                    cf.finish().expect("canvas finish");
                }
                // Flush 2 (screen): write full quad on the same buffer
                let off = (frame_idx % 2) as f32;
                write_quad(vertices.as_mut(), off, 0.0, 32.0, 32.0);
                let mut screen = factory
                    .begin_drawable_frame(&drawable, 0xff00_0000)
                    .expect("screen");
                screen.draw_image_mesh(
                    Some(image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    Some(vertices.as_ref()),
                    Some(uvs.as_ref()),
                    Some(indices.as_ref()),
                    4,
                    6,
                    BlendMode::SrcOver,
                    1.0,
                );
                if frame_idx == 5 {
                    let stride = 256_usize;
                    let readback_buf = factory
                        .retained_metal_device()
                        .newBufferWithLength_options(stride * 32, MTLResourceOptions::StorageModeShared)
                        .expect("readback buffer");
                    let readback = crate::native_metal::NativeMetalReadback::new(
                        &drawable.texture(),
                        &readback_buf,
                        stride,
                    )
                    .expect("readback");
                    screen
                        .finish_with_readback(Some(&readback))
                        .expect("final readback");
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            readback_buf.contents().as_ptr().cast::<u8>(),
                            stride * 32,
                        )
                    };
                    // RGBA [255, 64, 32, 255] -> BGRA [32, 64, 255, 255]
                    let px = &bytes[16 * stride + 16 * 4..16 * stride + 16 * 4 + 4];
                    assert!((px[0] as i32 - 32).abs() <= 2, "B mismatch: {px:?}");
                    assert!((px[1] as i32 - 64).abs() <= 2, "G mismatch: {px:?}");
                    assert!((px[2] as i32 - 255).abs() <= 2, "R mismatch: {px:?}");
                    assert_eq!(px[3], 255, "A mismatch: {px:?}");
                } else {
                    screen.finish().expect("pipelined present");
                }
                assert_eq!(factory.last_frame_command_buffer_count(), 1);
            });
        }
        factory.wait_for_gpu().expect("drain cross-frame coalesced test");
        assert!(!factory.has_async_gpu_error());
    }

    #[test]
    fn abort_batch_preserves_standalone_ore_and_clears_split_sub_completions() {
        use super::METAL_BUFFER_RING_SIZE;

        let factory = NativeMetalFactory::new(8, 8).expect("native Metal test factory");
        let mut canvas = factory.make_metal_render_canvas(8, 8).expect("canvas");

        // 1. P2 #8: Mid-frame split populates `frame_canvas_completions`;
        //    `abort_frame_command_batch()` must clear them so they cannot bleed
        //    into the next frame.
        factory.begin_frame_command_batch();
        for _ in 0..(METAL_BUFFER_RING_SIZE + 1) {
            canvas.begin_frame(0xff11_2233).unwrap().finish().unwrap();
        }
        assert!(
            !factory
                .mechanical_context()
                .unwrap()
                .borrow()
                .frame_canvas_completions
                .is_empty()
        );
        factory.abort_frame_command_batch();
        assert!(
            factory
                .mechanical_context()
                .unwrap()
                .borrow()
                .frame_canvas_completions
                .is_empty(),
            "abort_frame_command_batch must clear accumulated mid-frame sub-completions"
        );

        // 2. P1 #3: Opening a standalone ORE frame (not external) and calling
        //    `abort_frame_command_batch()` must NOT hijack or zombie ORE's CB.
        let mut opened_standalone = false;
        let _ = factory.with_ore_context(|ore| {
            ore.beginFrame(&nux_render_api::OreFrameDescriptor::new(0, 1));
            opened_standalone = true;
        });
        if opened_standalone {
            factory.abort_frame_command_batch();
            let mut completed_ok = false;
            let _ = factory.with_ore_context(|ore| {
                let sub = ore
                    .end_frame_with_completion()
                    .expect("standalone ORE CB must remain untouched by abort_frame_command_batch");
                assert_eq!(sub.wait(), Ok(()));
                completed_ok = true;
            });
            assert!(completed_ok);
        }
        factory.wait_for_gpu().expect("drain after standalone ORE");
    }

    #[test]
    fn standalone_finish_impl_flushes_active_batch_without_ring_mask_leak() {
        use super::METAL_BUFFER_RING_SIZE;

        let factory = NativeMetalFactory::new(8, 8).expect("native Metal test factory");
        let mut canvas = factory.make_metal_render_canvas(8, 8).expect("canvas");

        // P1 #5: Encode 2 offscreen canvases inside an active batch, then call
        // non-batched `begin_frame` + `finish_for_benchmark` (`finish_impl`).
        factory.begin_frame_command_batch();
        canvas.begin_frame(0xff11_2233).unwrap().finish().unwrap();
        canvas.begin_frame(0xff22_3344).unwrap().finish().unwrap();
        let frame = factory.begin_frame(0xff33_4455).expect("standalone frame");
        frame
            .finish_for_benchmark()
            .expect("standalone finish_impl must flush active shared_cb cleanly");
        assert!(
            factory
                .mechanical_context()
                .unwrap()
                .borrow()
                .shared_cb
                .is_none()
        );
        // Run >METAL_BUFFER_RING_SIZE subsequent flushes to prove neither ring locks nor uncommitted masks leaked.
        for _ in 0..(METAL_BUFFER_RING_SIZE + 3) {
            let f = factory.begin_frame(0).expect("subsequent frame");
            f.finish_for_benchmark().expect("subsequent finish");
        }
        factory.wait_for_gpu().expect("drain");
    }

    #[test]
    fn finish_present_pre_post_flush_unwind_waits_for_prior_canvas_before_completion_callback() {
        use super::{METAL_BUFFER_RING_SIZE, inject_panic_before_prepare_flush_once};
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::MTLPixelFormat;
        use objc2_quartz_core::CAMetalLayer;

        let factory = NativeMetalFactory::new(16, 16).expect("native Metal test factory");
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setDrawableSize(CGSize::new(16.0, 16.0));
        let mut canvas = factory.make_metal_render_canvas(16, 16).expect("canvas");

        // P1 #4 + P2 #7 live end-to-end test:
        // Encode Canvas 1 onto `shared_cb`, then unwind in Screen's
        // `finish_present` BEFORE `prepareToFlush()`. Verify:
        // 1. Canvas 1's ring lock is NOT prematurely double-unlocked;
        // 2. `on_present_complete` fires ONLY AFTER Canvas 1's GPU token has completed!
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            canvas.begin_frame(0xff20_4060).unwrap().finish().unwrap();
            let canvas1_token = factory
                .mechanical_context()
                .unwrap()
                .borrow()
                .shared_cb
                .as_ref()
                .expect("shared_cb armed by canvas 1")
                .rive_tokens[0]
                .clone();
            assert!(!canvas1_token.is_complete());

            let screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen frame");
            let callback_saw_canvas_complete = Arc::new(AtomicBool::new(false));
            let callback_ran = Arc::new(AtomicBool::new(false));
            let saw_cb = Arc::clone(&callback_saw_canvas_complete);
            let ran_cb = Arc::clone(&callback_ran);
            let token_for_cb = canvas1_token.clone();

            inject_panic_before_prepare_flush_once();
            let panic_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = screen.finish_with_readback_and_completion(
                    None,
                    Some(Box::new(move || {
                        saw_cb.store(token_for_cb.is_complete(), Ordering::Release);
                        ran_cb.store(true, Ordering::Release);
                    })),
                );
            }));
            assert!(panic_result.is_err(), "pre-prepareToFlush unwind must fire");
            assert!(
                callback_ran.load(Ordering::Acquire),
                "completion callback must fire exactly once on unwind"
            );
            assert!(
                callback_saw_canvas_complete.load(Ordering::Acquire),
                "on_present_complete must fire strictly AFTER prior canvas GPU retirement (P2 #7)"
            );
        });

        // Cycle >METAL_BUFFER_RING_SIZE subsequent flushes to prove Canvas 1's ring lock retired cleanly (P1 #4).
        for _ in 0..(METAL_BUFFER_RING_SIZE + 3) {
            canvas.begin_frame(0).unwrap().finish().unwrap();
        }
        factory.wait_for_gpu().expect("drain after unwind");
    }

    #[cfg(feature = "native-ore-metal-experimental")]
    #[test]
    fn multi_slice_interleaved_ore_and_rive_canvases_share_one_cb_and_zero_slot_stalls() {
        use super::METAL_BUFFER_RING_SIZE;
        use nux_ore_metal::types::{ClearColor, ColorAttachment, LoadOp, RenderPassDesc, StoreOp};
        use nux_render_api::{
            BlendMode, Factory, FillRule, ImageSampler, RawPath, RenderPaintStyle, Renderer,
        };
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLBuffer, MTLDevice, MTLPixelFormat, MTLResourceOptions};
        use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

        let mut factory = NativeMetalFactory::new(16, 16).expect("native Metal test factory");
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(16.0, 16.0));
        layer.setMaximumDrawableCount(3);

        let mut canvases: Vec<_> = (0..4)
            .map(|_| factory.make_metal_render_canvas(16, 16).expect("canvas"))
            .collect();
        let mut raw = RawPath::new();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.line_to(0.0, 16.0);
        raw.close();
        let rect = factory.make_render_path(raw, FillRule::NonZero);
        let mut paint = factory.make_render_paint();
        paint.style(RenderPaintStyle::Fill);
        paint.color(0xff10_2030);

        // Allocate an ORE render target texture wrapped into a Rive image so
        // ORE slice outputs are genuinely composited onto the final drawable.
        let mut ore_rt_tex = None;
        let mut ore_rt_view = None;
        let _ = factory.with_ore_context(|ore| {
            let tex = ore
                .makeTexture(&nux_ore_metal::types::TextureDesc {
                    width: 16,
                    height: 16,
                    format: nux_ore_metal::types::TextureFormat::rgba8unorm,
                    renderTarget: true,
                    ..nux_ore_metal::types::TextureDesc::default()
                })
                .expect("ORE RT texture");
            let view = ore
                .makeTextureView(&nux_ore_metal::types::TextureViewDesc {
                    texture: Some(&tex),
                    ..nux_ore_metal::types::TextureViewDesc::default()
                })
                .expect("ORE RT view");
            let native = tex
                .downcast_ref::<nux_ore_metal::metal::texture::TextureMetal>()
                .and_then(|t| t.mtlTexture())
                .expect("native MTLTexture");
            ore_rt_tex = Some((tex, native));
            ore_rt_view = Some(view);
        });
        let (_ore_rt_handle, ore_native_tex) = ore_rt_tex.expect("ORE context available");
        let ore_rt_view = ore_rt_view.expect("ORE view");
        let ore_rive_image = factory
            .adopt_metal_image_texture(ore_native_tex, 16, 16)
            .expect("adopt ORE RT as Rive image");

        // 1. 8 interleaved ORE slices + 4 Rive canvases + Screen + Readback ->
        //    1 MTLCommandBuffer, 1 ORE serial, 0 wait_for_slot() stalls, exact pixels!
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            let stride = 256_usize;
            let readback_buf = factory
                .retained_metal_device()
                .newBufferWithLength_options(stride * 16, MTLResourceOptions::StorageModeShared)
                .expect("readback buffer");
            let readback = crate::native_metal::NativeMetalReadback::new(
                &drawable.texture(),
                &readback_buf,
                stride,
            )
            .expect("readback");

            let ore_handle = factory.ore().expect("Factory::ore handle");
            let (serial_before, waits_before) = factory
                .with_ore_context(|ore| (ore.currentSerial(), ore.slot_wait_count()))
                .expect("ORE stats");

            factory.begin_frame_command_batch();
            for slice_idx in 0..8_usize {
                if slice_idx < canvases.len() {
                    let mut cf = canvases[slice_idx]
                        .begin_frame(0xff00_0000)
                        .expect("canvas frame");
                    cf.renderer().draw_path(rect.as_ref(), paint.as_ref());
                    cf.finish().expect("batched canvas finish");
                }
                assert!(factory.begin_batch_ore_frame().expect("ORE slice begin"));
                let is_last = slice_idx == 7;
                let clear = if is_last {
                    ClearColor {
                        r: 0.25,
                        g: 0.75,
                        b: 0.50,
                        a: 1.0,
                    }
                } else {
                    ClearColor {
                        r: (slice_idx as f32) / 10.0,
                        g: 0.1,
                        b: 0.2,
                        a: 1.0,
                    }
                };
                {
                    let mut ore = ore_handle.borrow_mut();
                    let mut pass = ore
                        .beginRenderPass(
                            &RenderPassDesc {
                                colorAttachments: [
                                    ColorAttachment {
                                        view: Some(&ore_rt_view),
                                        loadOp: LoadOp::clear,
                                        storeOp: StoreOp::store,
                                        clearColor: clear,
                                        ..ColorAttachment::default()
                                    },
                                    ColorAttachment::default(),
                                    ColorAttachment::default(),
                                    ColorAttachment::default(),
                                ],
                                ..RenderPassDesc::default()
                            },
                            None,
                        )
                        .expect("ORE render pass on shared CB");
                    pass.finish();
                }
                factory.end_batch_ore_frame();
                // Double `end_batch_ore_frame()` must be a safe idempotent no-op
                // and must NOT prematurely commit `shared_cb`.
                factory.end_batch_ore_frame();
            }

            let mut screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen frame");
            screen.draw_image(
                Some(ore_rive_image.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            screen
                .finish_with_readback(Some(&readback))
                .expect("single-CB 8-slice readback present");

            assert_eq!(
                factory.last_frame_command_buffer_count(),
                1,
                "8 interleaved ORE slices + 4 Rive canvases + Screen + Readback must share 1 CB"
            );
            let (serial_after, waits_after) = factory
                .with_ore_context(|ore| (ore.currentSerial(), ore.slot_wait_count()))
                .expect("ORE stats after");
            assert_eq!(
                serial_after,
                serial_before + 1,
                "all 8 ORE slices on one CB must consume exactly 1 ORE serial"
            );
            assert_eq!(
                waits_after, waits_before,
                "8 intra-frame ORE slices must incur 0 wait_for_slot() stalls"
            );
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    readback_buf.contents().as_ptr().cast::<u8>(),
                    stride * 16,
                )
            };
            // Final slice cleared RGBA (0.25, 0.75, 0.50, 1.0) -> BGRA [128, 191, 64, 255]
            let px = &bytes[8 * stride + 8 * 4..8 * stride + 8 * 4 + 4];
            assert!((px[0] as i32 - 128).abs() <= 2, "B mismatch: {px:?}");
            assert!((px[1] as i32 - 191).abs() <= 2, "G mismatch: {px:?}");
            assert!((px[2] as i32 - 64).abs() <= 2, "R mismatch: {px:?}");
            assert_eq!(px[3], 255, "A mismatch: {px:?}");
        });

        // 2. Mid-frame `METAL_BUFFER_RING_SIZE` Rive overflow WITH suspended ORE
        //    slices splits into exactly 2 CBs (finalizing ORE on CB 1 and resuming
        //    cleanly on CB 2).
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            assert!(factory.begin_batch_ore_frame().expect("ORE slice before split"));
            factory.end_batch_ore_frame();
            for _ in 0..(METAL_BUFFER_RING_SIZE + 1) {
                let mut cf = canvases[0].begin_frame(0xff11_2233).expect("canvas");
                cf.renderer().draw_path(rect.as_ref(), paint.as_ref());
                cf.finish().expect("canvas finish");
            }
            assert!(factory.begin_batch_ore_frame().expect("ORE slice after split 1"));
            factory.end_batch_ore_frame();
            assert!(factory.begin_batch_ore_frame().expect("ORE slice after split 2"));
            factory.end_batch_ore_frame();
            let screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen");
            screen.finish().expect("present after ring-overflow split");
            assert_eq!(
                factory.last_frame_command_buffer_count(),
                2,
                "ring overflow + 3 ORE slices must split into exactly 2 CBs"
            );
            factory.wait_for_gpu().expect("drain ring-overflow split");
        });

        // 3. Aborting mid-batch while ORE is suspended (after 3 slices) OR
        //    actively recording (mid-slice) retires cleanly with 0 leaks.
        factory.begin_frame_command_batch();
        for _ in 0..3 {
            assert!(factory.begin_batch_ore_frame().expect("ORE slice"));
            factory.end_batch_ore_frame();
        }
        factory.abort_frame_command_batch();

        factory.begin_frame_command_batch();
        assert!(factory.begin_batch_ore_frame().expect("active ORE slice"));
        factory.abort_frame_command_batch();

        factory.wait_for_gpu().expect("drain after multi-slice aborts");
        assert!(!factory.has_async_gpu_error());
    }

    #[cfg(feature = "native-ore-metal-experimental")]
    #[test]
    fn shared_cb_preserves_rive_adopted_texture_upload_order_render_buffer_fence_and_ore_borrow_safety() {
        use nux_ore_metal::types::{TextureDataDesc, TextureDesc, TextureFormat, TextureType};
        use nux_render_api::{
            BlendMode, Factory, FillRule, ImageSampler, Mat2D, RawPath, RenderBufferFlags,
            RenderBufferType, RenderCanvas, Renderer,
        };
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLBuffer, MTLDevice, MTLPixelFormat, MTLResourceOptions};
        use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

        let Ok(mut factory) = crate::native_metal::NativeMetalFactory::new(32, 16) else {
            return;
        };
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(32.0, 16.0));
        layer.setMaximumDrawableCount(3);

        // 1. Adopted ORE texture sampled by Rive (NEVER bound by ORE!) must
        //    serialize mid-frame `upload()` via blit on `shared_cb` so Canvas 1
        //    samples RED and Canvas 2 samples BLUE in 1 single CB!
        let (ore_tex, ore_native_tex) = factory
            .with_ore_context(|ore| {
                let tex = ore
                    .makeTexture(&TextureDesc {
                        r#type: TextureType::texture2D,
                        format: TextureFormat::rgba8unorm,
                        width: 4,
                        height: 4,
                        depthOrArrayLayers: 1,
                        numMipmaps: 1,
                        sampleCount: 1,
                        ..TextureDesc::default()
                    })
                    .expect("uploadable ORE texture");
                let native = tex
                    .downcast_ref::<nux_ore_metal::metal::texture::TextureMetal>()
                    .expect("TextureMetal")
                    .mtlTexture()
                    .expect("native MTLTexture");
                (tex, native)
            })
            .expect("ORE context");
        let adopted_image = factory
            .adopt_metal_image_texture(ore_native_tex, 4, 4)
            .expect("adopt uploadable ORE texture into Rive");
        let mut canvas1 = factory.make_metal_render_canvas(16, 16).expect("canvas 1");
        let mut canvas2 = factory.make_metal_render_canvas(16, 16).expect("canvas 2");

        let tex_metal = ore_tex
            .downcast_ref::<nux_ore_metal::metal::texture::TextureMetal>()
            .expect("TextureMetal");
        let upload_solid = |rgba: [u8; 4]| {
            let bytes: Vec<u8> = rgba.iter().copied().cycle().take(4 * 4 * 4).collect();
            tex_metal
                .upload(&TextureDataDesc {
                    data: Some(&bytes),
                    dataSize: bytes.len() as u32,
                    bytesPerRow: 4 * 4,
                    rowsPerImage: 4,
                    mipLevel: 0,
                    layer: 0,
                    x: 0,
                    y: 0,
                    z: 0,
                    width: 4,
                    height: 4,
                    depth: 1,
                })
                .expect("texture upload");
        };

        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            let stride = 256_usize;
            let readback_buf = factory
                .retained_metal_device()
                .newBufferWithLength_options(stride * 16, MTLResourceOptions::StorageModeShared)
                .expect("readback buffer");
            let readback = crate::native_metal::NativeMetalReadback::new(
                &drawable.texture(),
                &readback_buf,
                stride,
            )
            .expect("readback");

            upload_solid([255, 20, 30, 255]); // RED

            factory.begin_frame_command_batch();
            {
                let mut cf1 = canvas1.begin_frame(0xff00_0000).expect("canvas 1");
                cf1.renderer().transform(Mat2D([4.0, 0.0, 0.0, 4.0, 0.0, 0.0]));
                cf1.renderer().draw_image(
                    Some(adopted_image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    BlendMode::SrcOver,
                    1.0,
                );
                cf1.finish().expect("canvas 1 finish");
            }
            // Upload BLUE mid-frame while Canvas 1 is still uncommitted on
            // `shared_cb` (and ORE never bound `ore_tex`!).
            upload_solid([20, 40, 255, 255]); // BLUE
            {
                let mut cf2 = canvas2.begin_frame(0xff00_0000).expect("canvas 2");
                cf2.renderer().transform(Mat2D([4.0, 0.0, 0.0, 4.0, 0.0, 0.0]));
                cf2.renderer().draw_image(
                    Some(adopted_image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    BlendMode::SrcOver,
                    1.0,
                );
                cf2.finish().expect("canvas 2 finish");
            }
            let img1 = canvas1.render_image();
            let img2 = canvas2.render_image();
            let mut screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen");
            screen.draw_image(
                Some(img1.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            screen.save();
            screen.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 16.0, 0.0]));
            screen.draw_image(
                Some(img2.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            screen.restore();
            screen
                .finish_with_readback(Some(&readback))
                .expect("single-CB Rive-adopted upload present");

            assert_eq!(
                factory.last_frame_command_buffer_count(),
                1,
                "interleaved Rive-adopted texture blit upload must stay on 1 CB"
            );
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    readback_buf.contents().as_ptr().cast::<u8>(),
                    stride * 16,
                )
            };
            // Left half (x=8, y=8) must be RED -> BGRA [30, 20, 255, 255]
            let left = &bytes[8 * stride + 8 * 4..8 * stride + 8 * 4 + 4];
            assert_eq!(left, &[30, 20, 255, 255], "Canvas 1 must sample RED, got {left:?}");
            // Right half (x=24, y=8) must be BLUE -> BGRA [255, 40, 20, 255]
            let right = &bytes[8 * stride + 24 * 4..8 * stride + 24 * 4 + 4];
            assert_eq!(right, &[255, 40, 20, 255], "Canvas 2 must sample BLUE, got {right:?}");
        });

        // 2. Mutable `RenderBuffer` wrapping inside `with_ore_context` while
        //    ORE is actively recording after 3 canvas flushes splits cleanly,
        //    resumes ORE, and never asserts or corrupts vertex slots.
        let mut vertices = factory.make_render_buffer(
            RenderBufferType::Vertex,
            RenderBufferFlags::None,
            6 * std::mem::size_of::<f32>(),
        );
        let mut uvs = factory.make_render_buffer(
            RenderBufferType::Vertex,
            RenderBufferFlags::MappedOnceAtInitialization,
            6 * std::mem::size_of::<f32>(),
        );
        for (dst, src) in uvs
            .map_mut()
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip([0.0_f32, 0.0, 1.0, 0.0, 0.0, 1.0])
        {
            *dst = src.to_ne_bytes();
        }
        uvs.unmap();
        let mut indices = factory.make_render_buffer(
            RenderBufferType::Index,
            RenderBufferFlags::MappedOnceAtInitialization,
            3 * std::mem::size_of::<u16>(),
        );
        for (dst, src) in indices
            .map_mut()
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip([0_u16, 1, 2])
        {
            *dst = src.to_ne_bytes();
        }
        indices.unmap();
        let mut raw = RawPath::new();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.close();
        let _ = factory.make_render_path(raw, FillRule::NonZero);

        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            for step in 0..3_usize {
                let v = step as f32;
                for (dst, src) in vertices
                    .map_mut()
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip([v, 0.0, v + 8.0, 0.0, v, 8.0])
                {
                    *dst = src.to_ne_bytes();
                }
                vertices.unmap();
                let mut cf = canvas1.begin_frame(0xff00_0000).expect("mesh canvas");
                cf.renderer().draw_image_mesh(
                    Some(adopted_image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    Some(vertices.as_ref()),
                    Some(uvs.as_ref()),
                    Some(indices.as_ref()),
                    3,
                    3,
                    BlendMode::SrcOver,
                    1.0,
                );
                cf.finish().expect("mesh canvas finish");
            }
            assert!(factory.begin_batch_ore_frame().expect("ORE slice before wrap"));
            let mut recording_in_cb = false;
            factory
                .with_ore_context(|ore| {
                    recording_in_cb = ore.is_recording_external_command_buffer();
                    // Mapping slot 0 (4th map) wraps onto the prior 3 canvas flushes;
                    // `with_ore_context` flushed the uncommitted Rive batch first so
                    // this synchronizes cleanly without debug_assert or corruption!
                    for (dst, src) in vertices
                        .map_mut()
                        .as_chunks_mut::<4>()
                        .0
                        .iter_mut()
                        .zip([4.0_f32, 0.0, 12.0, 0.0, 4.0, 8.0])
                    {
                        *dst = src.to_ne_bytes();
                    }
                    vertices.unmap();
                })
                .expect("with_ore_context must succeed and split before callback");
            assert!(
                recording_in_cb,
                "ORE must resume recording on the post-split shared CB inside with_ore_context"
            );
            factory.end_batch_ore_frame();
            let screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen");
            screen.finish().expect("present after split");
            factory.wait_for_gpu().expect("drain");
        });

        // 3. Suspended ORE finalizes lock-free via `ExternalBatchFinalizer` even
        //    while a caller holds `Factory::ore().borrow()`, allowing both
        //    mutable `RenderBuffer` wraparound splits and presentation to
        //    succeed cleanly!
        let ore_handle = factory.ore().expect("Factory::ore handle");
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            assert!(factory.begin_batch_ore_frame().expect("ORE slice"));
            factory.end_batch_ore_frame();
            for step in 0..3_usize {
                let v = step as f32;
                for (dst, src) in vertices
                    .map_mut()
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip([v, 0.0, v + 8.0, 0.0, v, 8.0])
                {
                    *dst = src.to_ne_bytes();
                }
                vertices.unmap();
                let mut cf = canvas1.begin_frame(0xff00_0000).expect("mesh canvas");
                cf.renderer().draw_image_mesh(
                    Some(adopted_image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    Some(vertices.as_ref()),
                    Some(uvs.as_ref()),
                    Some(indices.as_ref()),
                    3,
                    3,
                    BlendMode::SrcOver,
                    1.0,
                );
                cf.finish().expect("mesh canvas finish");
            }
            {
                let _ore_borrow = ore_handle.borrow();
                // Wrapping slot 0 while holding `ore_handle.borrow()` splits the
                // suspended mixed batch cleanly without failing or corrupting!
                for (dst, src) in vertices
                    .map_mut()
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip([9.0_f32, 0.0, 17.0, 0.0, 9.0, 8.0])
                {
                    *dst = src.to_ne_bytes();
                }
                vertices.unmap();
                let screen = factory
                    .begin_drawable_frame(&drawable, 0xff00_0000)
                    .expect("screen while ORE suspended and borrowed");
                screen
                    .finish()
                    .expect("present must succeed when ORE is suspended even while borrowed");
            }
            factory.wait_for_gpu().expect("drain suspended borrow present");
            assert!(!factory.has_async_gpu_error());
        });

        // 4. Holding a `Factory::ore()` borrow across presentation or abort on
        //    an ACTIVELY RECORDING mixed batch (`rive_flushes > 0`) must fail
        //    cleanly WITHOUT committing `shared_cb` or losing `ore_active`;
        //    once dropped, finalization & presentation succeed with zero error!
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            factory.begin_frame_command_batch();
            {
                let mut cf = canvas1.begin_frame(0xff00_0000).expect("mixed canvas");
                cf.renderer().draw_image(
                    Some(adopted_image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    BlendMode::SrcOver,
                    1.0,
                );
                cf.finish().expect("mixed canvas finish");
            }
            assert!(factory.begin_batch_ore_frame().expect("active ORE slice"));

            {
                let _ore_borrow = ore_handle.borrow();
                let screen = factory
                    .begin_drawable_frame(&drawable, 0xff00_0000)
                    .expect("screen");
                let err = screen
                    .finish()
                    .expect_err("present must fail when active ORE RefCell is borrowed");
                assert!(
                    err.to_string().contains("actively borrowed"),
                    "unexpected error: {err}"
                );
                // Aborting a MIXED batch while ORE is actively borrowed must
                // preserve the uncommitted batch rather than committing without
                // ORE's completion handler, AND starting a new batch while
                // still borrowed must NOT enter a new frame on top of it!
                factory.abort_frame_command_batch();
                factory.begin_frame_command_batch();
                // Wrapping a mutable vertex buffer while holding an active ORE
                // borrow must orphan the slot cleanly without panicking!
                for (dst, src) in vertices
                    .map_mut()
                    .as_chunks_mut::<4>()
                    .0
                    .iter_mut()
                    .zip([1.0_f32, 0.0, 9.0, 0.0, 1.0, 8.0])
                {
                    *dst = src.to_ne_bytes();
                }
                vertices.unmap();
            }

            let screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("retry mixed screen");
            screen
                .finish()
                .expect("retry mixed present must retire prior aborted batch and commit cleanly");
            factory.wait_for_gpu().expect("drain retry mixed present");
            assert!(!factory.has_async_gpu_error());
        });

        // 5. Unrelated newly created ORE textures keep their CPU `replaceRegion`
        //    path even while an ORE render pass is open after a Rive canvas flush!
        {
            use nux_ore_metal::types::{
                ClearColor, ColorAttachment, LoadOp, RenderPassDesc, StoreOp, TextureViewDesc,
            };
            let (unrelated_tex, rt_view) = factory
                .with_ore_context(|ore| {
                    let unrelated = ore
                        .makeTexture(&TextureDesc {
                            r#type: TextureType::texture2D,
                            format: TextureFormat::rgba8unorm,
                            width: 4,
                            height: 4,
                            depthOrArrayLayers: 1,
                            numMipmaps: 1,
                            sampleCount: 1,
                            ..TextureDesc::default()
                        })
                        .expect("unrelated ORE texture");
                    let rt = ore
                        .makeTexture(&TextureDesc {
                            r#type: TextureType::texture2D,
                            format: TextureFormat::rgba8unorm,
                            width: 8,
                            height: 8,
                            depthOrArrayLayers: 1,
                            numMipmaps: 1,
                            sampleCount: 1,
                            renderTarget: true,
                            ..TextureDesc::default()
                        })
                        .expect("rt texture");
                    let view = ore
                        .makeTextureView(&TextureViewDesc {
                            texture: Some(&rt),
                            ..TextureViewDesc::default()
                        })
                        .expect("rt view");
                    (unrelated, view)
                })
                .expect("ORE resources");

            factory.begin_frame_command_batch();
            {
                let mut cf = canvas1.begin_frame(0xff00_0000).expect("canvas before pass");
                cf.renderer().draw_image(
                    Some(adopted_image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    BlendMode::SrcOver,
                    1.0,
                );
                cf.finish().expect("canvas finish");
            }
            assert!(factory.begin_batch_ore_frame().expect("ORE slice"));
            {
                let mut ore = ore_handle.borrow_mut();
                let mut pass = ore
                    .beginRenderPass(
                        &RenderPassDesc {
                            colorAttachments: [
                                ColorAttachment {
                                    view: Some(&rt_view),
                                    loadOp: LoadOp::clear,
                                    storeOp: StoreOp::store,
                                    clearColor: ClearColor::default(),
                                    ..ColorAttachment::default()
                                },
                                ColorAttachment::default(),
                                ColorAttachment::default(),
                                ColorAttachment::default(),
                            ],
                            ..RenderPassDesc::default()
                        },
                        None,
                    )
                    .expect("open ORE render pass");
                let px = [128_u8; 4 * 4 * 4];
                unrelated_tex
                    .downcast_ref::<nux_ore_metal::metal::texture::TextureMetal>()
                    .expect("TextureMetal")
                    .upload(&TextureDataDesc {
                        data: Some(&px),
                        dataSize: px.len() as u32,
                        bytesPerRow: 16,
                        rowsPerImage: 4,
                        mipLevel: 0,
                        layer: 0,
                        x: 0,
                        y: 0,
                        z: 0,
                        width: 4,
                        height: 4,
                        depth: 1,
                    })
                    .expect("unrelated ORE texture upload must succeed even during open render pass after Rive canvas");
                pass.finish();
            }
            factory.end_batch_ore_frame();
            factory.abort_frame_command_batch();
            factory.wait_for_gpu().expect("drain unrelated upload test");
        }

        // 6. Dropping the last adopted `RenderImage` handle AFTER `draw_image`
        //    but BEFORE `canvas.finish()` must STILL serialize a subsequent
        //    mid-frame `upload()` via blit on `shared_cb`, preserving exact
        //    Canvas 1 pixels (and retiring the identity once GPU completes)!
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            let stride = 256_usize;
            let readback_buf = factory
                .retained_metal_device()
                .newBufferWithLength_options(stride * 16, MTLResourceOptions::StorageModeShared)
                .expect("readback buffer");
            let readback = crate::native_metal::NativeMetalReadback::new(
                &drawable.texture(),
                &readback_buf,
                stride,
            )
            .expect("readback");

            upload_solid([240, 30, 40, 255]); // RED
            factory.begin_frame_command_batch();
            {
                let mut cf1 = canvas1.begin_frame(0xff00_0000).expect("canvas 1");
                cf1.renderer().transform(Mat2D([4.0, 0.0, 0.0, 4.0, 0.0, 0.0]));
                cf1.renderer().draw_image(
                    Some(adopted_image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    BlendMode::SrcOver,
                    1.0,
                );
                // Drop the last `RenderImage` handle BEFORE `cf1.finish()`!
                drop(adopted_image);
                cf1.finish().expect("canvas 1 finish after drop");
            }
            // Mid-frame upload AFTER `drop(adopted_image)` must still blit
            // after Canvas 1 on `shared_cb` rather than overwriting via CPU!
            upload_solid([30, 220, 50, 255]); // GREEN
            let img1 = canvas1.render_image();
            let mut screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen");
            screen.draw_image(
                Some(img1.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            screen
                .finish_with_readback(Some(&readback))
                .expect("present after drop-before-finish");
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    readback_buf.contents().as_ptr().cast::<u8>(),
                    stride * 16,
                )
            };
            let px = &bytes[8 * stride + 8 * 4..8 * stride + 8 * 4 + 4];
            assert_eq!(
                px,
                &[40, 30, 240, 255],
                "Canvas 1 must still sample RED after drop-before-finish + mid-frame upload, got {px:?}"
            );
        });
        factory.wait_for_gpu().expect("drain after adopted image drop");
        assert!(!factory.has_async_gpu_error());
    }

    #[test]
    fn replace_target_reuses_render_target_and_allocates_zero_pls_textures_across_drawable_frames() {
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLBuffer, MTLDevice, MTLPixelFormat, MTLResourceOptions};
        use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

        let factory = NativeMetalFactory::new(32, 32).expect("native Metal test factory");
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(32.0, 32.0));
        layer.setMaximumDrawableCount(3);

        let mechanical = factory.mechanical_context().expect("mechanical context");
        let initial_identity = mechanical
            .borrow()
            .target_identity_for_test()
            .expect("initial render target");

        // Warm frame 0 so any one-time lazy context textures (gradient/tess/etc.)
        // are already initialized before measuring steady-state drawable swaps.
        autoreleasepool(|_| {
            let drawable = layer.nextDrawable().expect("warmup drawable");
            let frame = factory
                .begin_drawable_frame(&drawable, 0xff10_2030)
                .expect("warmup frame");
            frame.finish().expect("warmup finish");
        });
        factory.wait_for_gpu().expect("drain warmup frame");

        let allocs_before = mechanical.borrow().texture_allocation_count_for_test();
        let slots_before = mechanical.borrow().registry_slot_count_for_test();
        let warm_identity = mechanical
            .borrow()
            .target_identity_for_test()
            .expect("warm render target");

        let frame_count = 12_usize;
        let stride = 256_usize;
        let readback_buf = factory
            .retained_metal_device()
            .newBufferWithLength_options(stride * 32, MTLResourceOptions::StorageModeShared)
            .expect("readback buffer");

        let mut begin_reused_count = 0_usize;
        let mut finish_reused_count = 0_usize;

        for frame_idx in 0..frame_count {
            let color = if frame_idx % 2 == 0 {
                0xff20_4060
            } else {
                0xff60_3020
            };
            autoreleasepool(|_| {
                let drawable = layer
                    .nextDrawable()
                    .expect("CAMetalLayer must not starve its 3-drawable pool");
                let frame = factory
                    .begin_drawable_frame(&drawable, color)
                    .expect("begin drawable frame");
                if mechanical.borrow().target_identity_for_test() == Some(warm_identity) {
                    begin_reused_count += 1;
                }
                if frame_idx == 0 || frame_idx + 1 == frame_count {
                    let readback = crate::native_metal::NativeMetalReadback::new(
                        &drawable.texture(),
                        &readback_buf,
                        stride,
                    )
                    .expect("valid readback");
                    frame
                        .finish_with_readback(Some(&readback))
                        .expect("finish with readback");
                    let bytes = unsafe {
                        std::slice::from_raw_parts(
                            readback_buf.contents().as_ptr().cast::<u8>(),
                            stride * 32,
                        )
                    };
                    let px = &bytes[16 * stride + 16 * 4..16 * stride + 16 * 4 + 4];
                    let expected = if frame_idx % 2 == 0 {
                        [0x60_u8, 0x40, 0x20, 0xff]
                    } else {
                        [0x20_u8, 0x30, 0x60, 0xff]
                    };
                    assert_eq!(px, &expected, "frame {frame_idx} readback pixel mismatch");
                } else {
                    frame.finish().expect("finish pipelined drawable frame");
                }
                if mechanical.borrow().target_identity_for_test() == Some(warm_identity) {
                    finish_reused_count += 1;
                }
            });
        }
        factory.wait_for_gpu().expect("drain steady-state frames");

        let allocs_after = mechanical.borrow().texture_allocation_count_for_test();
        let slots_after = mechanical.borrow().registry_slot_count_for_test();
        let delta_allocs = allocs_after - allocs_before;
        eprintln!(
            "steady_state_drawable_frames={frame_count} texture_allocs_delta={delta_allocs} begin_reused={begin_reused_count}/{frame_count} finish_reused={finish_reused_count}/{frame_count} registry_slots_before={slots_before} registry_slots_after={slots_after}"
        );
        assert_eq!(
            warm_identity, initial_identity,
            "warmup frame 0 must also reuse the initial RenderTargetMetal"
        );
        assert_eq!(
            begin_reused_count, frame_count,
            "every frame begin must reuse the exact RenderTargetMetal and PLS textures"
        );
        assert_eq!(
            finish_reused_count, frame_count,
            "every frame finish restore must reuse the exact RenderTargetMetal and PLS textures"
        );
        assert_eq!(
            delta_allocs, 0,
            "steady-state drawable frames must allocate 0 auxiliary Metal textures (got {delta_allocs} across {frame_count} frames)"
        );
        assert!(
            slots_after <= slots_before + 4,
            "Objc2MetalExecution registry must reclaim target aliases instead of growing with frame count (before={slots_before}, after={slots_after})"
        );
    }

    #[test]
    fn replace_target_recreates_render_target_on_resize_or_pixel_format_change() {
        use objc2_metal::{MTLDevice, MTLPixelFormat, MTLStorageMode, MTLTextureDescriptor, MTLTextureUsage};

        let mut factory = NativeMetalFactory::new(16, 16).expect("native Metal test factory");
        let device = factory.retained_metal_device();
        let mechanical = factory.mechanical_context().expect("mechanical context");
        let supports_raster_ordering = mechanical
            .borrow()
            .source_capabilities()
            .supports_raster_ordering;

        let make_rt_texture = |width: u32, height: u32, format: MTLPixelFormat| {
            let descriptor = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    format,
                    width as usize,
                    height as usize,
                    false,
                )
            };
            descriptor.setStorageMode(MTLStorageMode::Shared);
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            device
                .newTextureWithDescriptor(&descriptor)
                .expect("allocate test target texture")
        };

        let initial_id = mechanical
            .borrow()
            .target_identity_for_test()
            .expect("initial target");
        let allocs_start = mechanical.borrow().texture_allocation_count_for_test();

        // 1. Same (width, height, format) with a different texture reuses RenderTargetMetal.
        let same_fmt_tex = make_rt_texture(16, 16, MTLPixelFormat::BGRA8Unorm);
        mechanical
            .borrow_mut()
            .replace_target(same_fmt_tex.clone(), 16, 16)
            .expect("same-spec replace_target");
        assert_eq!(
            mechanical.borrow().target_identity_for_test(),
            Some(initial_id)
        );
        assert_eq!(
            mechanical.borrow().texture_allocation_count_for_test(),
            allocs_start
        );

        // 2. Identical texture pointer is an allocation-free no-op.
        mechanical
            .borrow_mut()
            .replace_target(same_fmt_tex, 16, 16)
            .expect("identical-texture replace_target");
        assert_eq!(
            mechanical.borrow().target_identity_for_test(),
            Some(initial_id)
        );
        assert_eq!(
            mechanical.borrow().texture_allocation_count_for_test(),
            allocs_start
        );

        // 3. Invalid inputs fail closed without replacing or mutating the installed target.
        let wrong_size_tex = make_rt_texture(24, 16, MTLPixelFormat::BGRA8Unorm);
        assert!(mechanical
            .borrow_mut()
            .replace_target(wrong_size_tex, 16, 16)
            .is_err());
        let unsupported_fmt_tex = make_rt_texture(16, 16, MTLPixelFormat::R8Unorm);
        assert!(mechanical
            .borrow_mut()
            .replace_target(unsupported_fmt_tex, 16, 16)
            .is_err());
        let non_rt_descriptor = unsafe {
            MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                MTLPixelFormat::BGRA8Unorm,
                16,
                16,
                false,
            )
        };
        non_rt_descriptor.setStorageMode(MTLStorageMode::Shared);
        non_rt_descriptor.setUsage(MTLTextureUsage::ShaderRead);
        let non_rt_tex = device
            .newTextureWithDescriptor(&non_rt_descriptor)
            .expect("non-RT texture");
        assert!(mechanical
            .borrow_mut()
            .replace_target(non_rt_tex, 16, 16)
            .is_err());
        assert_eq!(
            mechanical.borrow().target_identity_for_test(),
            Some(initial_id),
            "rejected replace_target calls must leave existing RenderTargetMetal intact"
        );
        assert_eq!(
            mechanical.borrow().texture_allocation_count_for_test(),
            allocs_start
        );

        // 4. Resize recreates RenderTargetMetal with the new dimensions and renders cleanly.
        factory.resize(40, 24).expect("resize factory");
        let resized_id = mechanical
            .borrow()
            .target_identity_for_test()
            .expect("resized target");
        assert_ne!(
            resized_id.owner_ptr, initial_id.owner_ptr,
            "resize must recreate RenderTargetMetal"
        );
        assert_eq!((resized_id.width, resized_id.height), (40, 24));
        if supports_raster_ordering {
            assert_eq!(
                mechanical.borrow().texture_allocation_count_for_test() - allocs_start,
                3,
                "resize must allocate 3 new memoryless PLS textures"
            );
            assert_ne!(resized_id.coverage_pls, initial_id.coverage_pls);
            assert_ne!(resized_id.clip_pls, initial_id.clip_pls);
            assert_ne!(resized_id.scratch_pls, initial_id.scratch_pls);
        }
        let frame = factory.begin_frame(0xff33_6699).expect("resized frame");
        let pixels = frame.finish().expect("resized readback");
        assert_eq!(pixels.len(), 40 * 24 * 4);
        assert_eq!(&pixels[0..4], &[0x33, 0x66, 0x99, 0xff]);

        // 5. Pixel format change recreates RenderTargetMetal; subsequent swaps in the new format reuse it.
        let allocs_before_fmt = mechanical.borrow().texture_allocation_count_for_test();
        let rgba8_a = make_rt_texture(40, 24, MTLPixelFormat::RGBA8Unorm);
        let rgba8_b = make_rt_texture(40, 24, MTLPixelFormat::RGBA8Unorm);
        mechanical
            .borrow_mut()
            .replace_target(rgba8_a, 40, 24)
            .expect("switch to RGBA8Unorm");
        let rgba8_id = mechanical
            .borrow()
            .target_identity_for_test()
            .expect("RGBA8 target");
        assert_ne!(
            rgba8_id.owner_ptr, resized_id.owner_ptr,
            "format change must recreate RenderTargetMetal"
        );
        assert_eq!(rgba8_id.format, super::PixelFormat::RGBA8Unorm);
        let allocs_after_fmt = mechanical.borrow().texture_allocation_count_for_test();
        if supports_raster_ordering {
            assert_eq!(allocs_after_fmt - allocs_before_fmt, 3);
        }
        mechanical
            .borrow_mut()
            .replace_target(rgba8_b, 40, 24)
            .expect("reuse RGBA8Unorm RenderTargetMetal");
        assert_eq!(
            mechanical.borrow().target_identity_for_test(),
            Some(rgba8_id),
            "second RGBA8Unorm swap must reuse the RGBA8Unorm RenderTargetMetal"
        );
        assert_eq!(
            mechanical.borrow().texture_allocation_count_for_test(),
            allocs_after_fmt
        );

        // 6. Atomic-mode lazy storage buffers are also preserved across same-spec swaps.
        let mut atomic_factory = NativeMetalFactory::new_with_context_options(
            16,
            16,
            crate::NativeMetalContextOptions {
                disable_framebuffer_reads: true,
                ..Default::default()
            },
        )
        .expect("atomic Metal test factory");
        let atomic_mechanical = atomic_factory
            .mechanical_context()
            .expect("atomic mechanical context");
        {
            use nux_render_api::{Factory, FillRule, RawPath, RenderPaintStyle, Renderer};
            let mut raw = RawPath::new();
            raw.move_to(0.0, 0.0);
            raw.line_to(16.0, 0.0);
            raw.line_to(16.0, 16.0);
            raw.line_to(0.0, 16.0);
            raw.close();
            let path = atomic_factory.make_render_path(raw, FillRule::NonZero);
            let mut paint = atomic_factory.make_render_paint();
            paint.style(RenderPaintStyle::Fill);
            paint.color(0xff20_9040);
            let mut atomic_frame0 = atomic_factory
                .begin_frame(0xff10_2030)
                .expect("atomic frame 0");
            atomic_frame0.draw_path(path.as_ref(), paint.as_ref());
            let _ = atomic_frame0.finish().expect("atomic frame 0 finish");
        }
        let atomic_id_after_f0 = atomic_mechanical
            .borrow()
            .target_identity_for_test()
            .expect("atomic target after frame 0");
        assert!(
            atomic_id_after_f0.coverage_atomic.is_some() && atomic_id_after_f0.clip_atomic.is_some(),
            "atomic frame 0 must realize lazy coverage/clip atomic buffers"
        );
        let atomic_allocs_after_f0 = atomic_mechanical.borrow().texture_allocation_count_for_test();
        let atomic_swap_tex = make_rt_texture(16, 16, MTLPixelFormat::BGRA8Unorm);
        atomic_mechanical
            .borrow_mut()
            .replace_target(atomic_swap_tex, 16, 16)
            .expect("atomic same-spec swap");
        assert_eq!(
            atomic_mechanical.borrow().target_identity_for_test(),
            Some(atomic_id_after_f0),
            "atomic swap must preserve RenderTargetMetal and its lazy atomic buffers"
        );
        assert_eq!(
            atomic_mechanical.borrow().texture_allocation_count_for_test(),
            atomic_allocs_after_f0
        );
    }

    #[test]
    fn drawable_and_replaced_target_textures_are_released_cleanly_without_leaks() {
        use objc2::rc::{Weak, autoreleasepool};
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLDevice, MTLPixelFormat, MTLStorageMode, MTLTextureDescriptor, MTLTextureUsage};
        use objc2_quartz_core::CAMetalLayer;

        let factory = NativeMetalFactory::new(16, 16).expect("native Metal test factory");
        let device = factory.retained_metal_device();
        let mechanical = factory.mechanical_context().expect("mechanical context");
        let restore_texture = factory.target_texture.borrow().clone();

        let make_rt_texture = || {
            let descriptor = unsafe {
                MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(
                    MTLPixelFormat::BGRA8Unorm,
                    16,
                    16,
                    false,
                )
            };
            descriptor.setStorageMode(MTLStorageMode::Shared);
            descriptor.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
            device
                .newTextureWithDescriptor(&descriptor)
                .expect("allocate test target texture")
        };

        // 1. Direct in-place swap releases the previous texture immediately.
        let weak_first = autoreleasepool(|_| {
            let first = make_rt_texture();
            let second = make_rt_texture();
            let weak = Weak::new(&*first);
            mechanical
                .borrow_mut()
                .replace_target(first, 16, 16)
                .expect("install first texture");
            assert!(weak.load().is_some(), "installed texture must remain live");
            mechanical
                .borrow_mut()
                .replace_target(second, 16, 16)
                .expect("swap to second texture in-place");
            weak
        });
        assert!(
            weak_first.load().is_none(),
            "in-place set_target_texture swap must immediately release the previous MTLTexture"
        );

        // 2. clear_target_texture detaches m_targetTexture immediately without destroying PLS storage.
        let id_before_clear = mechanical
            .borrow()
            .target_identity_for_test()
            .expect("target before clear");
        let allocs_before_clear = mechanical.borrow().texture_allocation_count_for_test();
        let weak_detached = autoreleasepool(|_| {
            let temp = make_rt_texture();
            let weak = Weak::new(&*temp);
            mechanical
                .borrow_mut()
                .replace_target(temp, 16, 16)
                .expect("install temp texture");
            mechanical.borrow_mut().clear_target_texture();
            weak
        });
        assert!(
            weak_detached.load().is_none(),
            "clear_target_texture must immediately release m_targetTexture"
        );
        assert_eq!(
            mechanical.borrow().target_identity_for_test(),
            Some(id_before_clear),
            "clear_target_texture must keep the RenderTargetMetal and PLS storage alive"
        );
        mechanical
            .borrow_mut()
            .replace_target(restore_texture, 16, 16)
            .expect("reattach restore texture");
        assert_eq!(
            mechanical.borrow().texture_allocation_count_for_test(),
            allocs_before_clear,
            "reattaching after clear_target_texture must allocate 0 textures"
        );

        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(16.0, 16.0));
        layer.setMaximumDrawableCount(3);

        // 3. Normal drawable present detaches the target texture immediately on finish
        //    (before GPU wait) and releases both the drawable and target texture cleanly.
        let (weak_drawable, weak_standalone_tex) = autoreleasepool(|_| {
            let drawable = layer.nextDrawable().expect("present drawable");
            let standalone = make_rt_texture();
            let weak_d = Weak::new(&*drawable);
            let weak_s = Weak::new(&*standalone);
            let frame = factory
                .begin_drawable_frame_parts(drawable.as_ref(), standalone, 0xff11_2233, false)
                .expect("begin present frame");
            drop(drawable);
            frame.finish().expect("finish present frame");
            assert!(
                mechanical
                    .borrow()
                    .target_matches(&factory.target_texture.borrow(), 16, 16),
                "finish must restore offscreen target_texture immediately before GPU wait"
            );
            factory.wait_for_gpu().expect("wait for present");
            (weak_d, weak_s)
        });
        assert!(
            weak_standalone_tex.load().is_none(),
            "finished drawable frame must not retain the previous target MTLTexture"
        );
        assert!(
            weak_drawable.load().is_none(),
            "finished drawable frame must not retain CAMetalDrawable"
        );

        // 4. Direct CAMetalDrawable frame releases the CAMetalDrawable cleanly after present.
        let weak_layer_drawable = autoreleasepool(|_| {
            let drawable = layer.nextDrawable().expect("direct layer drawable");
            let weak_d = Weak::new(&*drawable);
            let frame = factory
                .begin_drawable_frame(&drawable, 0xff22_3344)
                .expect("begin direct drawable frame");
            drop(drawable);
            frame.finish().expect("finish direct drawable frame");
            assert!(
                mechanical
                    .borrow()
                    .target_matches(&factory.target_texture.borrow(), 16, 16),
                "finish must restore offscreen target_texture immediately"
            );
            factory.wait_for_gpu().expect("wait for direct present");
            weak_d
        });
        assert!(
            weak_layer_drawable.load().is_none(),
            "direct CAMetalDrawable frame must not retain CAMetalDrawable past present"
        );

        // 5. Abandoned/dropped drawable frame releases both drawable and texture immediately.
        let (weak_abandoned_d, weak_abandoned_s) = autoreleasepool(|_| {
            let drawable = layer.nextDrawable().expect("abandoned drawable");
            let standalone = make_rt_texture();
            let weak_d = Weak::new(&*drawable);
            let weak_s = Weak::new(&*standalone);
            let frame = factory
                .begin_drawable_frame_parts(drawable.as_ref(), standalone, 0xff44_5566, false)
                .expect("begin abandoned frame");
            drop(drawable);
            drop(frame);
            (weak_d, weak_s)
        });
        assert!(
            weak_abandoned_s.load().is_none(),
            "dropped drawable frame must immediately release target MTLTexture"
        );
        assert!(
            weak_abandoned_d.load().is_none(),
            "dropped drawable frame must immediately release CAMetalDrawable"
        );

        // 6. Failed finish_present (detached queue) releases both drawable and texture immediately.
        let saved_queue = factory.retained_metal_queue();
        factory.set_metal_command_queue(None);
        let (weak_failed_d, weak_failed_s) = autoreleasepool(|_| {
            let drawable = layer.nextDrawable().expect("error-path drawable");
            let standalone = make_rt_texture();
            let weak_d = Weak::new(&*drawable);
            let weak_s = Weak::new(&*standalone);
            let frame = factory
                .begin_drawable_frame_parts(drawable.as_ref(), standalone, 0xff77_8899, false)
                .expect("begin error-path frame");
            drop(drawable);
            assert!(
                frame.finish().is_err(),
                "finish without a command queue must return Err"
            );
            (weak_d, weak_s)
        });
        factory.set_metal_command_queue(saved_queue);
        assert!(
            weak_failed_s.load().is_none(),
            "failed drawable frame must immediately release target MTLTexture"
        );
        assert!(
            weak_failed_d.load().is_none(),
            "failed drawable frame must immediately release CAMetalDrawable"
        );
    }
}

/// Uncommitted per-frame shared Metal command buffer coalescing ORE passes,
/// offscreen `PushIsolation` canvases, the final screen draw, optional
/// readback blit, and `presentDrawable:` into a single `MTLCommandBuffer`.
struct SharedFrameCommandBuffer {
    command_handle: Handle,
    command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    uncommitted_rive_slot_mask: u32,
    rive_flushes: usize,
    min_rive_flush_serial: u64,
    max_rive_flush_serial: u64,
    ore_slices: usize,
    #[cfg(feature = "native-ore-metal-experimental")]
    ore_active: bool,
    /// Set when `abort_frame_command_batch()` had to preserve this batch due to
    /// an active `Factory::ore()` borrow conflict so a subsequent new frame can
    /// never reuse an aborted frame's command buffer or deferred ORE work.
    aborted_pending_retry: bool,
    rive_tokens: Vec<MechanicalCompletionToken>,
    #[cfg(feature = "native-ore-metal-experimental")]
    ore_tokens: Vec<nux_ore_metal::metal::context::MetalSubmissionCompletion>,
}

/// Frame-capable product owner for the mechanical generic/Metal path.
pub(super) struct MechanicalRenderContext {
    render_context: Pin<Box<RenderContext>>,
    target: Option<Box<MechanicalRenderTargetOwner>>,
    width: u32,
    height: u32,
    mode: RenderMode,
    completion_slot: Arc<Mutex<Option<PostFlushContinuation>>>,
    active_frame: bool,
    frame_number: u64,
    frame_queue: Option<Retained<ProtocolObject<dyn MTLCommandQueue>>>,
    resource_domain: RenderResourceDomain,
    deterministic_validation_thresholds: bool,
    #[cfg(test)]
    testing_frame_mode: Option<nux_render_api::RenderCanvasFrameMode>,
    in_flight_tracker: Arc<InFlightTracker>,
    /// Per-frame offscreen `RenderCanvas` and ORE submission completions
    /// collected during replay so both readback and async presentation associate
    /// sub-pass errors strictly with the exact frame that submitted them.
    frame_canvas_completions: Vec<MechanicalCompletionToken>,
    #[cfg(feature = "native-ore-metal-experimental")]
    frame_ore_completions: Vec<nux_ore_metal::metal::context::MetalSubmissionCompletion>,
    frame_batch_active: bool,
    shared_cb: Option<SharedFrameCommandBuffer>,
    frame_command_buffers_committed: usize,
    last_frame_command_buffers_committed: usize,
    #[cfg(feature = "native-ore-metal-experimental")]
    rive_hazard_tracker: nux_ore_metal::metal::context::ExternalRiveHazardTracker,
    #[cfg(feature = "native-ore-metal-experimental")]
    ore_batch_finalizer:
        Rc<RefCell<Option<nux_ore_metal::metal::context::ExternalBatchFinalizer>>>,
}

impl Drop for MechanicalRenderContext {
    fn drop(&mut self) {
        // Source postFlush borrows a mutex in the pinned Metal context.
        // Canvas and pipelined presentation submissions are asynchronous, so
        // the Rust host's final release must retire their callbacks before
        // dropping that context.
        self.abort_frame_command_batch_with_mode(false);
        self.drain_in_flight();
    }
}

impl MechanicalRenderContext {
    pub(super) fn new(
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
        target_texture: Retained<ProtocolObject<dyn MTLTexture>>,
        width: u32,
        height: u32,
        mode: RenderMode,
        options: NativeMetalContextOptions,
    ) -> Result<Self, RendererError> {
        if width == 0 || height == 0 {
            return Err(RendererError::NativeMetal(
                "mechanical Metal target dimensions must be nonzero".into(),
            ));
        }
        let mut context = Self::new_source(device, width, height, mode, options)?;
        context.install_queue_and_target(queue, target_texture, width, height)?;
        Ok(context)
    }

    /// Roots the source RenderContextMetal before queue/target allocation.
    /// Product admission consumes its capability snapshot before calling
    /// `install_queue_and_target`.
    pub(super) fn new_source(
        device: Retained<ProtocolObject<dyn MTLDevice>>,
        width: u32,
        height: u32,
        mode: RenderMode,
        options: NativeMetalContextOptions,
    ) -> Result<Self, RendererError> {
        let mut execution = Objc2MetalExecution::new(device, Box::new(MechanicalMetalHost));
        let device_handle = execution.device_handle();
        let completion_slot = Arc::new(Mutex::new(None));
        let in_flight_tracker = Arc::new(InFlightTracker::default());
        #[cfg(feature = "native-ore-metal-experimental")]
        let rive_hazard_tracker = nux_ore_metal::metal::context::ExternalRiveHazardTracker::new();
        #[cfg(feature = "native-ore-metal-experimental")]
        let ore_batch_finalizer = Rc::new(RefCell::new(None));
        #[cfg(test)]
        mechanical_metal::source_execution::set_next_context_compile_hold_for_test(
            options.compile_hold_for_test,
        );
        let metal = RenderContextMetal::new(
            &mut execution,
            device_handle,
            source_context_options(options),
        );
        let implementation = Box::new(MechanicalRenderContextImpl {
            metal: ManuallyDrop::new(metal),
            execution,
            completion_slot: Arc::clone(&completion_slot),
            in_flight_tracker: Arc::clone(&in_flight_tracker),
            #[cfg(feature = "native-ore-metal-experimental")]
            rive_hazard_tracker: rive_hazard_tracker.clone(),
            #[cfg(feature = "native-ore-metal-experimental")]
            ore_batch_finalizer: Rc::clone(&ore_batch_finalizer),
            clock_origin: Instant::now(),
        });
        #[cfg_attr(not(feature = "rive-decoders"), allow(unused_mut))]
        let mut render_context = RenderContext::from_impl(implementation);
        #[cfg(feature = "rive-decoders")]
        unsafe {
            Pin::get_unchecked_mut(render_context.as_mut())
                .installBitmapDecoder(Box::new(MechanicalBitmapDecoder));
        }
        Ok(Self {
            render_context,
            target: None,
            width,
            height,
            mode,
            completion_slot,
            active_frame: false,
            frame_number: 0,
            frame_queue: None,
            resource_domain: RenderResourceDomain::new(),
            deterministic_validation_thresholds: false,
            #[cfg(test)]
            testing_frame_mode: None,
            in_flight_tracker,
            frame_canvas_completions: Vec::new(),
            #[cfg(feature = "native-ore-metal-experimental")]
            frame_ore_completions: Vec::new(),
            frame_batch_active: false,
            shared_cb: None,
            frame_command_buffers_committed: 0,
            last_frame_command_buffers_committed: 0,
            #[cfg(feature = "native-ore-metal-experimental")]
            rive_hazard_tracker,
            #[cfg(feature = "native-ore-metal-experimental")]
            ore_batch_finalizer,
        })
    }

    pub(super) fn use_deterministic_validation_thresholds(&mut self) {
        self.deterministic_validation_thresholds = true;
    }

    /// Test-only: the source Metal context and its executor, between frames.
    #[cfg(test)]
    pub(super) fn with_source_metal_for_test<R>(
        &mut self,
        f: impl FnOnce(&mut RenderContextMetal, &mut Objc2MetalExecution) -> R,
    ) -> R {
        assert!(!self.active_frame);
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let MechanicalRenderContextImpl {
            metal, execution, ..
        } = unsafe { metal_impl_mut(context) };
        f(metal, execution)
    }

    #[cfg(test)]
    pub(super) fn testing_set_frame_mode(&mut self, mode: nux_render_api::RenderCanvasFrameMode) {
        assert!(!self.active_frame);
        self.testing_frame_mode = Some(mode);
    }

    pub(super) fn uses_deterministic_validation_thresholds(&self) -> bool {
        self.deterministic_validation_thresholds
    }

    pub(super) fn install_queue_and_target(
        &mut self,
        queue: Retained<ProtocolObject<dyn MTLCommandQueue>>,
        target_texture: Retained<ProtocolObject<dyn MTLTexture>>,
        width: u32,
        height: u32,
    ) -> Result<(), RendererError> {
        let format = target_pixel_format(target_texture.pixelFormat()).ok_or_else(|| {
            RendererError::NativeMetal("unsupported mechanical Metal target format".into())
        })?;
        let implementation = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation_metal = unsafe { metal_impl_mut(implementation) };
        let queue_handle = implementation_metal.execution.insert_command_queue(queue);
        implementation_metal
            .metal
            .set_command_queue(&mut implementation_metal.execution, Some(queue_handle));
        implementation_metal.execution.retire_handle(queue_handle);
        let target_texture_handle = implementation_metal
            .execution
            .insert_texture(target_texture);
        let target_metal = implementation_metal.metal.make_render_target(
            &mut implementation_metal.execution,
            format,
            width,
            height,
        );
        self.target = Some(MechanicalRenderTargetOwner::new(
            target_metal,
            Some(target_texture_handle),
            width,
            height,
            &mut implementation_metal.execution,
        ));
        Ok(())
    }

    /// Exact nullable `setCommandQueue` transition. When replacing the queue,
    /// drain all committed work on the previous queue first so distinct Metal
    /// queues cannot race on shared canvas or scratch resources.
    pub(super) fn set_command_queue(
        &mut self,
        queue: Option<Retained<ProtocolObject<dyn MTLCommandQueue>>>,
    ) {
        let current_queue = {
            let context = self.render_context.as_ref().get_ref();
            unsafe { metal_impl_ref(context) }.retained_command_queue()
        };
        let queue_changed = match (current_queue.as_ref(), queue.as_ref()) {
            (Some(a), Some(b)) => Retained::as_ptr(a) != Retained::as_ptr(b),
            (None, None) => false,
            _ => true,
        };
        if queue_changed {
            self.abort_frame_command_batch();
            self.drain_in_flight();
            #[cfg(feature = "native-ore-metal-experimental")]
            {
                let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
                if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref_mut() {
                    // Drain ORE's previous queue and install the exact same
                    // replacement queue so ORE and Rive never split across two
                    // unordered Metal command queues.
                    let updated = ore.borrow_mut().set_command_queue(queue.clone());
                    debug_assert!(
                        updated,
                        "ORE ContextMetal must accept replacement queue on the same device"
                    );
                }
            }
        }
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        unsafe { metal_impl_mut(context) }.replace_command_queue(queue.clone());
        if self.active_frame {
            self.frame_queue = queue;
        }
    }

    pub(super) fn render_context_mut(&mut self) -> Pin<&mut RenderContext> {
        self.render_context.as_mut()
    }
    pub(super) fn supports_layer_mask(&self) -> bool {
        self.render_context.as_ref().get_ref().supportsLayerMask()
    }

    /// Selected native source-factory seam. NativeMetalFrame's later wholesale
    /// routing pass consumes this contract so Gradient/Path/Paint creation is
    /// inherited from this exact RenderContext -> RiveRenderFactory -> Factory
    /// owner rather than a detached helper object.
    pub(super) fn factory_mut(&mut self) -> &mut dyn FactoryContract {
        // SAFETY: projecting to the non-pinned source Factory base does not
        // move RenderContext or any self-referential logical-flush allocation.
        unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) }
    }

    pub(super) fn make_render_buffer_handle(
        &mut self,
        buffer_type: crate::mechanical_port::source::include::rive::renderer_hpp::RenderBufferType,
        flags: crate::mechanical_port::source::include::rive::renderer_hpp::RenderBufferFlags,
        size: usize,
    ) -> Option<RiveRenderBufferHandle> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        Some(context.makeRenderBufferHandle(buffer_type, flags, size)?)
    }

    pub(super) fn make_linear_gradient_handle(
        &mut self,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: &[u32],
        stops: &[f32],
    ) -> Option<GradientShader> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context
            .riveRenderFactoryMut()
            .makeLinearGradientHandle(sx, sy, ex, ey, colors, stops)
    }

    pub(super) fn make_radial_gradient_handle(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[u32],
        stops: &[f32],
    ) -> Option<GradientShader> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context
            .riveRenderFactoryMut()
            .makeRadialGradientHandle(cx, cy, radius, colors, stops)
    }

    pub(super) fn make_angular_gradient_handle(
        &mut self,
        colors: &[u32],
        stops: &[f32],
    ) -> Option<GradientShader> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context
            .riveRenderFactoryMut()
            .makeAngularGradientHandle(colors, stops)
    }

    pub(super) fn make_render_path_handle(
        &mut self,
        path: &mut nux_render_api::RawPath,
        fill_rule: nux_render_api::FillRule,
    ) -> Option<RiveRenderPathHandle> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context
            .riveRenderFactoryMut()
            .makeRenderPathHandle(path, fill_rule)
    }

    pub(super) fn make_empty_render_path_handle(&mut self) -> Option<RiveRenderPathHandle> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context.riveRenderFactoryMut().makeEmptyRenderPathHandle()
    }

    pub(super) fn make_render_paint_handle(&mut self) -> Option<RiveRenderPaintHandle> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context.riveRenderFactoryMut().makeRenderPaintHandle()
    }

    pub(super) fn decode_image_handle(&mut self, bytes: &[u8]) -> Option<RiveRenderImageHandle> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context.decodeImageHandle(bytes)
    }

    pub(super) fn upload_decoded_rgba8_image_handle(
        &mut self,
        width: u32,
        height: u32,
        premul_rgba8: &[u8],
    ) -> Option<RiveRenderImageHandle> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context.makeDecodedImageHandle(width, height, premul_rgba8)
    }

    /// Routes host-decoded premultiplied RGBA8 through the pinned Metal
    /// `makeImageTexture` owner with the source default upload arguments.
    pub(super) fn upload_rgba8_image_handle(
        &mut self,
        width: u32,
        height: u32,
        bytes: Arc<[u8]>,
    ) -> Option<RiveRenderImageHandle> {
        let implementation = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation_metal = unsafe { metal_impl_mut(implementation) };
        let native = implementation_metal.metal.make_image_texture(
            &mut implementation_metal.execution,
            width,
            height,
            1,
            bytes,
            mechanical_metal::TextureFormat::rgba32,
            1,
            1,
            false,
            false,
        )?;
        let texture = unsafe { rcp::from_ptr(Box::into_raw(Box::new(native)).cast::<Texture>()) };
        let image = make_rcp(|| unsafe { RiveRenderImage::new(texture) });
        RiveRenderImageHandle::from_exact(image).map(|h| h.with_immutable_content(true))
    }

    #[cfg(feature = "native-ore-metal-experimental")]
    fn ore_batch_finalizer(
        &self,
    ) -> Option<nux_ore_metal::metal::context::ExternalBatchFinalizer> {
        self.ore_batch_finalizer.borrow().clone()
    }

    pub(super) fn adopt_image_handle(
        &mut self,
        texture: Retained<ProtocolObject<dyn MTLTexture>>,
        width: u32,
        height: u32,
    ) -> Option<(RiveRenderImageHandle, Option<Rc<dyn std::any::Any>>)> {
        let implementation = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation_metal = unsafe { metal_impl_mut(implementation) };
        let handle = implementation_metal
            .execution
            .insert_texture(texture.clone());
        let Some(native) = implementation_metal.metal.adopt_image_texture(
            &mut implementation_metal.execution,
            Some(handle),
            width,
            height,
        ) else {
            unsafe { metal_impl_mut(implementation) }
                .execution
                .retire_handle(handle);
            return None;
        };
        let texture_rcp =
            unsafe { rcp::from_ptr(Box::into_raw(Box::new(native)).cast::<Texture>()) };
        let image = make_rcp(|| unsafe { RiveRenderImage::new(texture_rcp) });
        let handle = RiveRenderImageHandle::from_exact(image)?;
        #[cfg(feature = "native-ore-metal-experimental")]
        let lease: Option<Rc<dyn std::any::Any>> =
            Some(Rc::new(self.rive_hazard_tracker.acquire_adopted_texture(&texture)));
        #[cfg(not(feature = "native-ore-metal-experimental"))]
        let lease: Option<Rc<dyn std::any::Any>> = None;
        Some((handle, lease))
    }

    pub(super) fn begin_frame(&mut self, clear_color: u32) -> Result<(), RendererError> {
        self.begin_frame_with_load_action(clear_color, LoadAction::clear)
    }

    pub(super) fn begin_frame_with_load_action(
        &mut self,
        clear_color: u32,
        load_action: LoadAction,
    ) -> Result<(), RendererError> {
        self.begin_frame_with_dither(
            clear_color,
            load_action,
            DitherMode::interleavedGradientNoise,
        )
    }

    #[cfg(all(test, feature = "with-rive-tools"))]
    pub(super) fn testing_only_set_shader_compilation_mode(
        &mut self,
        mode: SourceContextShaderCompilationMode,
    ) -> SourceContextShaderCompilationMode {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        context
            .m_impl
            .contract_mut()
            .testingOnly_setShaderCompilationMode(mode)
    }

    pub(super) fn begin_frame_with_dither(
        &mut self,
        clear_color: u32,
        load_action: LoadAction,
        dither_mode: DitherMode,
    ) -> Result<(), RendererError> {
        if self.active_frame {
            return Err(RendererError::NativeMetal(
                "mechanical RenderContext already has an active frame".into(),
            ));
        }
        let mut descriptor = FrameDescriptor {
            renderTargetWidth: self.width,
            renderTargetHeight: self.height,
            clearColor: clear_color,
            loadAction: load_action,
            ditherMode: dither_mode,
            ..FrameDescriptor::default()
        };
        if self.deterministic_validation_thresholds {
            descriptor.triangulationThresholds.frameBudgetMs = f32::INFINITY;
        }
        match self.mode {
            RenderMode::RasterOrdering => {}
            RenderMode::Msaa => descriptor.msaaSampleCount = 4,
            RenderMode::ClockwiseMsaa1 => {
                descriptor.msaaSampleCount = 1;
                descriptor.clockwiseFillOverride = true;
            }
            RenderMode::ClockwiseInkbleed => {
                descriptor.msaaSampleCount = 1;
                descriptor.clockwiseFillOverride = true;
                descriptor.inkbleedOverride = true;
            }
            RenderMode::ClockwiseAtomic => {
                descriptor.disableRasterOrdering = true;
                descriptor.clockwiseFillOverride = true;
            }
        }
        // TestingWindow accepts these independent policies per frame. Keep
        // that exact test seam without changing production RenderMode defaults.
        #[cfg(test)]
        if let Some(mode) = self.testing_frame_mode {
            descriptor.disableRasterOrdering = mode.disable_raster_ordering;
            descriptor.msaaSampleCount = mode.msaa_sample_count;
            descriptor.clockwiseFillOverride = mode.clockwise_fill_override;
            descriptor.inkbleedOverride = mode.inkbleed;
        }
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        unsafe { metal_impl_mut(context) }
            .execution
            .reset_execution_inventory();
        context.beginFrameExecutable(&descriptor);
        let context_metal = unsafe { metal_impl_mut(context) };
        self.frame_queue = context_metal.retained_command_queue();
        self.frame_number = self.frame_number.wrapping_add(1);
        self.active_frame = true;
        Ok(())
    }

    pub(super) fn abandon_frame(&mut self) {
        // Exact source inverse of beginFrameExecutable: release pending draw
        // owners, rewind frame arenas, and clear the debug frame guard.
        unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) }.abortFrameExecutable();
        self.active_frame = false;
        self.frame_queue = None;
        self.clear_frame_sub_completions();
    }

    pub(super) fn retained_target_texture(
        &self,
    ) -> Option<Retained<ProtocolObject<dyn MTLTexture>>> {
        self.target.as_ref()?.retained_target_texture()
    }

    pub(super) fn target_matches(
        &self,
        texture: &ProtocolObject<dyn MTLTexture>,
        width: u32,
        height: u32,
    ) -> bool {
        self.width == width
            && self.height == height
            && self.target.as_ref().is_some_and(|target| {
                target.metal.base.width() == width
                    && target.metal.base.height() == height
                    && target
                        .target_texture_ptr()
                        .is_some_and(|current| current == core::ptr::from_ref(texture))
            })
    }

    pub(super) fn dimensions(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(super) fn mode(&self) -> RenderMode {
        self.mode
    }

    pub(super) fn source_capabilities(&self) -> MetalCapabilitySelection {
        let context = self.render_context.as_ref().get_ref();
        let (platform, metal) = unsafe { metal_impl_ref(context) }
            .metal
            .source_capability_snapshot();
        let pipeline_barrier_type = metal.pipelineBarrierType;
        MetalCapabilitySelection {
            max_texture_size: platform.maxTextureSize,
            supports_raster_ordering: platform.supportsRasterOrderingMode,
            supports_atomic_mode: platform.supportsAtomicMode,
            path_id_granularity: u32::from(platform.pathIDGranularity),
            supports_texture_compression_etc2: platform.supportsTextureCompressionETC2,
            supports_texture_compression_astc: platform.supportsTextureCompressionASTC,
            supports_texture_compression_bc: platform.supportsTextureCompressionBC,
            pipeline_barrier_type,
        }
    }

    pub(super) fn set_mode(&mut self, mode: RenderMode) {
        self.mode = mode;
    }

    pub(super) fn is_active_frame(&self) -> bool {
        self.active_frame
    }

    pub(super) fn current_frame_number(&self) -> u64 {
        self.frame_number
    }

    pub(super) fn resource_domain(&self) -> RenderResourceDomain {
        self.resource_domain.clone()
    }

    #[cfg(feature = "native-ore-metal-experimental")]
    pub(super) fn with_ore_context<R>(
        &mut self,
        callback: impl FnOnce(&mut OreContextMetal) -> R,
    ) -> Option<R> {
        // Flush any uncommitted Rive work on `shared_cb` before holding a
        // mutable borrow across `callback`, so mutable `RiveRenderBuffer`
        // slot synchronization invoked inside `callback` never encounters an
        // uncommitted Rive flush it cannot split (preserving the mutable
        // vertex/index buffer fence even while ORE is active). If ORE was
        // actively recording on that shared CB, re-open ORE on a fresh shared
        // CB before invoking `callback` so the caller still observes an active
        // recording command buffer.
        if self
            .shared_cb
            .as_ref()
            .is_some_and(|batch| batch.rive_flushes > 0)
        {
            self.split_shared_cb_preserving_active_ore().ok()?;
        }
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let ore = context.oreExecutable();
        if ore.is_null() {
            return None;
        }
        match unsafe { &mut *ore } {
            OreContext::Metal(context) => {
                let mut borrowed = context.try_borrow_mut().ok()?;
                Some(callback(&mut borrowed))
            }
            #[cfg(feature = "native-ore-vulkan-experimental")]
            OreContext::Vulkan(_) => None,
            #[cfg(feature = "native-webgpu-experimental")]
            OreContext::WGPU(_) => None,
            #[cfg(feature = "ore-gl")]
            OreContext::GL(_) => None,
        }
    }

    pub(super) fn execution_inventory(&self) -> ActualMetalExecutionInventory {
        unsafe { metal_impl_ref(self.render_context.as_ref().get_ref()) }
            .execution
            .snapshot_execution_inventory()
    }

    #[cfg(test)]
    pub(super) fn target_identity_for_test(&self) -> Option<RenderTargetTestIdentity> {
        self.target.as_ref().map(|target| target.test_identity())
    }

    #[cfg(test)]
    pub(super) fn texture_allocation_count_for_test(&self) -> usize {
        unsafe { metal_impl_ref(self.render_context.as_ref().get_ref()) }
            .execution
            .texture_allocation_count()
    }

    #[cfg(test)]
    pub(super) fn registry_slot_count_for_test(&self) -> usize {
        unsafe { metal_impl_ref(self.render_context.as_ref().get_ref()) }
            .execution
            .registry_slot_count()
    }

    /// Detaches the external target texture (`setTargetTexture(nil)`) without
    /// destroying the `RenderTargetMetal` or its auxiliary PLS storage.
    pub(super) fn clear_target_texture(&mut self) {
        if self.active_frame {
            return;
        }
        if let Some(target) = self.target.as_mut() {
            let implementation = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            let implementation_metal = unsafe { metal_impl_mut(implementation) };
            target
                .metal
                .set_target_texture(&mut implementation_metal.execution, None);
        }
    }

    /// Replace the external target texture. Reuses the existing
    /// `RenderTargetMetal` (and its memoryless PLS / depth / atomic storage)
    /// in place via `RenderTargetMetal::set_target_texture` whenever
    /// `(width, height, format)` match, recreating `RenderTargetMetal` only
    /// when no target is installed yet or when dimensions or format change.
    pub(super) fn replace_target(
        &mut self,
        texture: Retained<ProtocolObject<dyn MTLTexture>>,
        width: u32,
        height: u32,
    ) -> Result<(), RendererError> {
        if self.active_frame {
            return Err(RendererError::NativeMetal(
                "cannot replace a mechanical target during an active frame".into(),
            ));
        }
        if width == 0 || height == 0 {
            return Err(RendererError::NativeMetal(
                "mechanical Metal target dimensions must be nonzero".into(),
            ));
        }
        if texture.width() != width as usize || texture.height() != height as usize {
            return Err(RendererError::NativeMetal(format!(
                "mechanical Metal target texture is {}x{}, expected {width}x{height}",
                texture.width(),
                texture.height(),
            )));
        }
        if !texture.usage().contains(MTLTextureUsage::RenderTarget) {
            return Err(RendererError::NativeMetal(
                "mechanical Metal target texture is missing RenderTarget usage".into(),
            ));
        }
        if texture.textureType() != MTLTextureType::Type2D || texture.sampleCount() != 1 {
            return Err(RendererError::NativeMetal(
                "mechanical Metal target texture must be a 2D single-sample texture".into(),
            ));
        }
        let format = target_pixel_format(texture.pixelFormat()).ok_or_else(|| {
            RendererError::NativeMetal("unsupported mechanical Metal target format".into())
        })?;
        let implementation = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation_metal = unsafe { metal_impl_mut(implementation) };
        if !implementation_metal
            .execution
            .device_matches(&texture.device())
        {
            return Err(RendererError::NativeMetal(
                "mechanical Metal target texture belongs to a different MTLDevice".into(),
            ));
        }

        if let Some(target) = self.target.as_mut() {
            if target.metal.base.width() == width
                && target.metal.base.height() == height
                && target.metal.format() == format
            {
                let same_texture = target
                    .metal
                    .target_handle()
                    .is_some_and(|handle| handle != Handle::NIL)
                    && target
                        .target_texture_ptr()
                        .is_some_and(|current| current == core::ptr::from_ref(&*texture));
                if !same_texture {
                    let texture_handle = implementation_metal.execution.insert_texture(texture);
                    target.metal.set_target_texture(
                        &mut implementation_metal.execution,
                        Some(texture_handle),
                    );
                    implementation_metal.execution.retire_handle(texture_handle);
                }
                self.width = width;
                self.height = height;
                return Ok(());
            }
        }

        let texture_handle = implementation_metal.execution.insert_texture(texture);
        let target_metal = implementation_metal.metal.make_render_target(
            &mut implementation_metal.execution,
            format,
            width,
            height,
        );
        self.target = Some(MechanicalRenderTargetOwner::new(
            target_metal,
            Some(texture_handle),
            width,
            height,
            &mut implementation_metal.execution,
        ));
        self.width = width;
        self.height = height;
        Ok(())
    }

    pub(crate) fn in_flight_tracker(&self) -> Arc<InFlightTracker> {
        Arc::clone(&self.in_flight_tracker)
    }

    pub(super) fn has_async_gpu_error(&self) -> bool {
        self.in_flight_tracker.has_async_gpu_error()
    }

    fn drain_in_flight(&mut self) {
        self.in_flight_tracker.drain();
    }

    pub(super) fn clear_frame_sub_completions(&mut self) {
        self.frame_canvas_completions.clear();
        #[cfg(feature = "native-ore-metal-experimental")]
        self.frame_ore_completions.clear();
    }

    /// Starts a per-frame Metal command-buffer batch that coalesces ORE shader
    /// passes (including multiple interleaved ORE slices), `PushIsolation`
    /// offscreen canvases, the final screen draw, optional pixel readback, and
    /// `presentDrawable:` into a single shared `MTLCommandBuffer` (splitting
    /// only when a frame exceeds the Metal flush-ring budget or a mutable
    /// Rive `RenderBuffer` wraps around on the uncommitted command buffer).
    pub(super) fn begin_frame_command_batch(&mut self) {
        self.abort_frame_command_batch();
        // If an earlier aborted batch is still blocked by an active
        // `Factory::ore()` borrow, refuse to enter a new frame on top of it so
        // the aborted CB can never bleed into the new frame.
        if self
            .shared_cb
            .as_ref()
            .is_some_and(|batch| batch.aborted_pending_retry)
        {
            return;
        }
        self.clear_frame_sub_completions();
        self.frame_batch_active = true;
        self.frame_command_buffers_committed = 0;
    }

    /// Splits the active `shared_cb` mid-frame while preserving an actively
    /// recording ORE slice (reopening ORE on a fresh `shared_cb` after the
    /// split so subsequent `beginRenderPass` calls through `Factory::ore()`
    /// continue recording cleanly).
    pub(super) fn split_shared_cb_preserving_active_ore(&mut self) -> Result<(), RendererError> {
        #[cfg(feature = "native-ore-metal-experimental")]
        let resume_recording_after_split = self.shared_cb.as_ref().is_some_and(|batch| {
            let context = self.render_context.as_ref().get_ref();
            if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref() {
                ore.try_borrow().is_ok_and(|ore| {
                    ore.is_recording_external_command_buffer()
                        && ore.is_external_command_buffer_matching(&batch.command_buffer)
                })
            } else {
                false
            }
        });
        #[cfg(not(feature = "native-ore-metal-experimental"))]
        let _resume_recording_after_split = false;

        self.commit_shared_cb_mid_frame()?;
        #[cfg(feature = "native-ore-metal-experimental")]
        if resume_recording_after_split && self.frame_batch_active {
            let _ = self.begin_batch_ore_frame()?;
        }
        Ok(())
    }

    /// Orphans a GPU-in-use mutable `RenderBufferMetal` slot by allocating a
    /// fresh shared `MTLBuffer` backing when an active ORE borrow blocks
    /// splitting the uncommitted `shared_cb`.
    pub(super) fn orphan_render_buffer_slot(
        &mut self,
        buffer: &mut mechanical_metal::source_execution::RenderBufferMetal,
        slot: usize,
    ) -> bool {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation = unsafe { metal_impl_mut(context) };
        buffer.replace_slot_with_fresh_backing(&mut implementation.execution, slot)
    }

    #[cfg(feature = "native-ore-metal-experimental")]
    fn notify_ore_external_committed_on_context(
        context: &mut RenderContext,
        finalizer: Option<&nux_ore_metal::metal::context::ExternalBatchFinalizer>,
    ) {
        if let Some(finalizer) = finalizer {
            finalizer.notify_external_command_buffers_committed();
        }
        if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref_mut() {
            if let Ok(mut ore) = ore.try_borrow_mut() {
                ore.notify_external_command_buffers_committed();
            }
        }
    }

    /// Finalizes any active or suspended external ORE frame attached to `batch`
    /// so ORE installs its single completion handler on `batch.command_buffer`
    /// strictly BEFORE `batch.command_buffer` is committed. Only finalizes
    /// when ORE's external CB matches `batch.command_buffer` so standalone ORE
    /// frames are never hijacked (P1 #3).
    ///
    /// Suspended ORE frames finalize lock-free via `ExternalBatchFinalizer` even
    /// if a caller holds an immutable `Factory::ore()` `RefCell` borrow. Only an
    /// actively-recording ORE slice whose `RefCell<ContextMetal>` is borrowed
    /// returns `Err` (preserving `batch.ore_active == true`).
    #[cfg(feature = "native-ore-metal-experimental")]
    fn finalize_batch_ore_on_cb(
        &mut self,
        batch: &mut SharedFrameCommandBuffer,
    ) -> Result<(), RendererError> {
        if !batch.ore_active {
            return Ok(());
        }
        if let Some(finalizer) = self.ore_batch_finalizer() {
            if let Some(submission) =
                finalizer.finalize_suspended_external_cb(&batch.command_buffer)
            {
                batch.ore_active = false;
                batch.ore_slices = batch.ore_slices.max(1);
                batch.ore_tokens.push(submission);
                return Ok(());
            }
        }
        let submission = {
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref_mut() {
                let mut ore = ore.try_borrow_mut().map_err(|_| {
                    RendererError::NativeMetal(
                        "ORE context is actively borrowed and cannot finalize shared Metal command buffer before commit"
                            .into(),
                    )
                })?;
                ore.is_external_command_buffer_matching(&batch.command_buffer)
                    .then(|| ore.end_frame_external())
                    .flatten()
            } else {
                None
            }
        };
        batch.ore_active = false;
        if let Some(submission) = submission {
            batch.ore_slices = batch.ore_slices.max(1);
            batch.ore_tokens.push(submission);
        }
        Ok(())
    }

    /// Aborts any active per-frame command-buffer batch on early error,
    /// teardown, queue switch, or unwind. If any Rive or ORE work was already
    /// armed on the uncommitted command buffer, finalizes ORE, commits, and
    /// waits for GPU completion so every ring-lock and ORE completion handler
    /// retires cleanly.
    pub(super) fn abort_frame_command_batch(&mut self) {
        self.abort_frame_command_batch_with_mode(true);
    }

    fn abort_frame_command_batch_with_mode(&mut self, preserve_on_ore_borrow_conflict: bool) {
        self.frame_batch_active = false;
        if let Some(batch) = self.shared_cb.take() {
            self.retire_aborted_batch(batch, preserve_on_ore_borrow_conflict);
        } else {
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            unsafe { metal_impl_mut(context) }
                .metal
                .set_uncommitted_ring_mask(0);
        }
        if self.shared_cb.is_none() {
            // Clear any mid-frame split canvas/ORE completions accumulated for
            // the aborted frame so they cannot bleed into the next frame (P2 #8).
            self.clear_frame_sub_completions();
        }
    }

    fn retire_aborted_batch(
        &mut self,
        mut batch: SharedFrameCommandBuffer,
        preserve_on_ore_borrow_conflict: bool,
    ) {
        #[cfg(feature = "native-ore-metal-experimental")]
        let ore_finalize_failed = self.finalize_batch_ore_on_cb(&mut batch).is_err();
        #[cfg(not(feature = "native-ore-metal-experimental"))]
        let ore_finalize_failed = false;

        if ore_finalize_failed {
            if preserve_on_ore_borrow_conflict {
                // Never commit an active ORE shared CB (even a mixed batch with
                // `rive_flushes > 0`) while ORE cannot install its completion
                // handler. Mark it `aborted_pending_retry` and preserve it so
                // neither a new frame nor presentation can reuse it before it
                // is cleanly finalized and retired once the borrow drops.
                batch.aborted_pending_retry = true;
                self.shared_cb = Some(batch);
                return;
            }
            if batch.rive_flushes == 0 {
                #[cfg(feature = "native-ore-metal-experimental")]
                self.rive_hazard_tracker
                    .clear_uncommitted_rive_cb_if_matching(&batch.command_buffer);
                let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
                let implementation = unsafe { metal_impl_mut(context) };
                implementation.metal.set_uncommitted_ring_mask(0);
                implementation.execution.retire_handle(batch.command_handle);
                return;
            }
        }

        let has_ore_work = {
            #[cfg(feature = "native-ore-metal-experimental")]
            {
                batch.ore_slices > 0 || !batch.ore_tokens.is_empty()
            }
            #[cfg(not(feature = "native-ore-metal-experimental"))]
            {
                batch.ore_slices > 0
            }
        };
        #[cfg(feature = "native-ore-metal-experimental")]
        let finalizer = self.ore_batch_finalizer();
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation = unsafe { metal_impl_mut(context) };
        implementation.metal.set_uncommitted_ring_mask(0);
        if batch.rive_flushes > 0 || has_ore_work {
            implementation
                .metal
                .commit_command_buffer(&mut implementation.execution, Some(batch.command_handle));
            #[cfg(feature = "native-ore-metal-experimental")]
            if batch.rive_flushes > 0 {
                self.rive_hazard_tracker
                    .record_committed_rive_cb(batch.command_buffer.clone());
            } else {
                self.rive_hazard_tracker
                    .clear_uncommitted_rive_cb_if_matching(&batch.command_buffer);
            }
            #[cfg(feature = "native-ore-metal-experimental")]
            Self::notify_ore_external_committed_on_context(context, finalizer.as_ref());
            if batch.command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                batch.command_buffer.waitUntilCompleted();
            }
            for token in batch.rive_tokens {
                let _ = token.wait();
            }
            #[cfg(feature = "native-ore-metal-experimental")]
            for ore in batch.ore_tokens {
                let _ = ore.wait();
            }
            self.in_flight_tracker.mark_committed_through_encoded();
        } else {
            #[cfg(feature = "native-ore-metal-experimental")]
            self.rive_hazard_tracker
                .clear_uncommitted_rive_cb_if_matching(&batch.command_buffer);
            implementation.execution.retire_handle(batch.command_handle);
        }
    }

    fn ensure_shared_cb(&mut self) -> Result<(), RendererError> {
        if self
            .shared_cb
            .as_ref()
            .is_some_and(|batch| batch.aborted_pending_retry)
        {
            if let Some(aborted) = self.shared_cb.take() {
                self.retire_aborted_batch(aborted, true);
            }
            if self
                .shared_cb
                .as_ref()
                .is_some_and(|batch| batch.aborted_pending_retry)
            {
                return Err(RendererError::NativeMetal(
                    "prior aborted Metal batch is still blocked by an active ORE borrow".into(),
                ));
            }
            self.clear_frame_sub_completions();
        }
        if self.shared_cb.is_some() {
            return Ok(());
        }
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation = unsafe { metal_impl_mut(context) };
        let command_handle = implementation
            .metal
            .make_command_buffer(&mut implementation.execution)
            .ok_or_else(|| {
                RendererError::NativeMetal("failed to allocate shared Metal command buffer".into())
            })?;
        let command_buffer = implementation
            .execution
            .retained_command_buffer(command_handle)
            .ok_or_else(|| {
                implementation.execution.retire_handle(command_handle);
                RendererError::NativeMetal("shared Metal command buffer handle lost owner".into())
            })?;
        self.shared_cb = Some(SharedFrameCommandBuffer {
            command_handle,
            command_buffer,
            uncommitted_rive_slot_mask: 0,
            rive_flushes: 0,
            min_rive_flush_serial: 0,
            max_rive_flush_serial: 0,
            ore_slices: 0,
            #[cfg(feature = "native-ore-metal-experimental")]
            ore_active: false,
            aborted_pending_retry: false,
            rive_tokens: Vec::new(),
            #[cfg(feature = "native-ore-metal-experimental")]
            ore_tokens: Vec::new(),
        });
        Ok(())
    }

    pub(super) fn commit_shared_cb_mid_frame(&mut self) -> Result<(), RendererError> {
        #[cfg_attr(not(feature = "native-ore-metal-experimental"), allow(unused_mut))]
        let Some(mut batch) = self.shared_cb.take() else {
            return Ok(());
        };
        #[cfg(feature = "native-ore-metal-experimental")]
        if let Err(error) = self.finalize_batch_ore_on_cb(&mut batch) {
            self.shared_cb = Some(batch);
            return Err(error);
        }
        let has_ore_work = {
            #[cfg(feature = "native-ore-metal-experimental")]
            {
                batch.ore_slices > 0 || !batch.ore_tokens.is_empty()
            }
            #[cfg(not(feature = "native-ore-metal-experimental"))]
            {
                batch.ore_slices > 0
            }
        };
        #[cfg(feature = "native-ore-metal-experimental")]
        let finalizer = self.ore_batch_finalizer();
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation = unsafe { metal_impl_mut(context) };
        implementation.metal.set_uncommitted_ring_mask(0);
        if batch.rive_flushes == 0 && !has_ore_work {
            #[cfg(feature = "native-ore-metal-experimental")]
            self.rive_hazard_tracker
                .clear_uncommitted_rive_cb_if_matching(&batch.command_buffer);
            implementation.execution.retire_handle(batch.command_handle);
            return Ok(());
        }
        let mut guard = CommittedFrameWaitGuard::with_commands(
            batch.rive_tokens.clone(),
            batch.command_buffer.clone(),
            Some(Arc::clone(&self.in_flight_tracker)),
        );
        implementation
            .metal
            .commit_command_buffer(&mut implementation.execution, Some(batch.command_handle));
        #[cfg(feature = "native-ore-metal-experimental")]
        if batch.rive_flushes > 0 {
            self.rive_hazard_tracker
                .record_committed_rive_cb(batch.command_buffer.clone());
        } else {
            self.rive_hazard_tracker
                .clear_uncommitted_rive_cb_if_matching(&batch.command_buffer);
        }
        #[cfg(feature = "native-ore-metal-experimental")]
        Self::notify_ore_external_committed_on_context(context, finalizer.as_ref());
        self.frame_command_buffers_committed =
            self.frame_command_buffers_committed.saturating_add(1);
        // Only register Rive render submissions in `in_flight_tracker` when
        // Rive flushes actually ran on this CB; ORE-only split CBs are tracked
        // directly by ORE's `m_inFlightCommands` (P3 #9).
        if !batch.rive_tokens.is_empty() {
            self.in_flight_tracker.push_render_submission(
                batch.min_rive_flush_serial,
                batch.max_rive_flush_serial,
                batch.command_buffer,
                batch.rive_tokens.clone(),
            );
            self.frame_canvas_completions
                .retain(|existing| !existing.is_complete() || existing.error().is_some());
            self.frame_canvas_completions.extend(batch.rive_tokens);
        }
        #[cfg(feature = "native-ore-metal-experimental")]
        self.frame_ore_completions.extend(batch.ore_tokens);
        guard.disarm();
        Ok(())
    }

    /// Commits any active `shared_cb` and clears batch state before entering a
    /// non-batched standalone flush (`finish_impl`, `flush_window`, or
    /// host-supplied external command buffer) so `m_uncommittedRingMask` and
    /// prior offscreen passes never cross-contaminate standalone flushes (P1 #5).
    fn flush_active_batch_for_standalone_flush(&mut self) -> Result<(), RendererError> {
        if self.shared_cb.is_some() {
            self.commit_shared_cb_mid_frame()?;
        } else {
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            unsafe { metal_impl_mut(context) }
                .metal
                .set_uncommitted_ring_mask(0);
        }
        self.frame_batch_active = false;
        Ok(())
    }

    /// Opens or resumes an ORE slice on the active shared per-frame
    /// `MTLCommandBuffer` when a frame batch is active (or opens a standalone
    /// ORE command buffer otherwise).
    ///
    /// All ORE slices within a single display frame share ONE
    /// `MTLCommandBuffer`, ONE ORE frame serial, and ONE `m_pipelining` slot:
    /// slice 1 acquires the slot once, `end_batch_ore_frame()` suspends ORE
    /// between interleaved Rive canvases, slices 2..N resume immediately with
    /// zero `wait_for_slot()` stalls, and `finalize_batch_ore_on_cb()` installs
    /// ORE's single completion handler right before the command buffer commits.
    pub(super) fn begin_batch_ore_frame(&mut self) -> Result<bool, RendererError> {
        #[cfg(feature = "native-ore-metal-experimental")]
        {
            let has_ore = {
                let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
                !context.oreExecutable().is_null()
            };
            if !has_ore {
                return Ok(false);
            }
            if self.frame_batch_active {
                self.ensure_shared_cb()?;
                let Some(cb) = self
                    .shared_cb
                    .as_ref()
                    .map(|batch| batch.command_buffer.clone())
                else {
                    return Err(RendererError::NativeMetal(
                        "shared Metal command buffer missing after allocation".into(),
                    ));
                };
                let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
                if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref_mut() {
                    let mut ore = ore.try_borrow_mut().map_err(|_| {
                        RendererError::NativeMetal(
                            "ORE context is actively borrowed when beginning frame".into(),
                        )
                    })?;
                    if !ore.begin_frame_with_external_command_buffer(
                        &nux_render_api::OreFrameDescriptor::new(0, 0),
                        cb,
                    ) {
                        return Err(RendererError::NativeMetal(
                            "ORE rejected external Metal command buffer".into(),
                        ));
                    }
                    if let Some(batch) = self.shared_cb.as_mut() {
                        batch.ore_active = true;
                    }
                    return Ok(true);
                }
                return Ok(false);
            }
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref_mut() {
                let mut ore = ore.try_borrow_mut().map_err(|_| {
                    RendererError::NativeMetal(
                        "ORE context is actively borrowed when beginning frame".into(),
                    )
                })?;
                ore.beginFrame(&nux_render_api::OreFrameDescriptor::new(0, 0));
                return Ok(true);
            }
            Ok(false)
        }
        #[cfg(not(feature = "native-ore-metal-experimental"))]
        {
            Ok(false)
        }
    }

    /// Ends the current ORE slice. When a frame batch is active on `shared_cb`,
    /// flushes deferred ORE passes and suspends ORE on `shared_cb` without
    /// installing a completion handler or committing so subsequent Rive
    /// canvases, ORE slices, and the screen pass all encode onto the same
    /// command buffer. Standalone ORE frames commit immediately as before.
    pub(super) fn end_batch_ore_frame(&mut self) {
        #[cfg(feature = "native-ore-metal-experimental")]
        {
            let (suspended_external, submission) = {
                let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
                if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref_mut() {
                    ore.try_borrow_mut()
                        .ok()
                        .map(|mut ore| {
                            if ore.is_recording_external_command_buffer() {
                                let matches_shared = self.frame_batch_active
                                    && self.shared_cb.as_ref().is_some_and(|batch| {
                                        ore.is_external_command_buffer_matching(
                                            &batch.command_buffer,
                                        )
                                    });
                                if matches_shared {
                                    (ore.suspend_external_command_buffer(), None)
                                } else {
                                    (false, ore.end_frame_external())
                                }
                            } else if ore.is_suspended_external_command_buffer() {
                                // Already suspended on `shared_cb`; finalizing
                                // happens once right before `shared_cb` commits.
                                (false, None)
                            } else {
                                (false, ore.end_frame_with_completion())
                            }
                        })
                        .unwrap_or((false, None))
                } else {
                    (false, None)
                }
            };
            if suspended_external {
                if let Some(batch) = self.shared_cb.as_mut() {
                    batch.ore_slices = batch.ore_slices.saturating_add(1);
                }
            } else if let Some(submission) = submission {
                self.frame_ore_completions.push(submission);
            }
        }
    }

    pub(super) fn capture_last_ore_submission(&mut self) {
        #[cfg(feature = "native-ore-metal-experimental")]
        {
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref_mut() {
                if let Ok(mut ore) = ore.try_borrow_mut() {
                    if let Some(submission) = ore.take_last_submission() {
                        self.frame_ore_completions.push(submission);
                    }
                }
            }
        }
    }

    pub(super) fn last_frame_command_buffer_count(&self) -> usize {
        self.last_frame_command_buffers_committed
    }

    pub(super) fn wait_for_gpu(&mut self) -> Result<(), RendererError> {
        self.abort_frame_command_batch();
        self.clear_frame_sub_completions();
        self.drain_in_flight();
        #[cfg(feature = "native-ore-metal-experimental")]
        {
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            if let Some(OreContext::Metal(ore)) = context.m_ore_context.as_deref_mut() {
                let mut ore = ore.try_borrow_mut().map_err(|_| {
                    RendererError::NativeMetal(
                        "cannot wait for GPU while ORE context is actively borrowed".into(),
                    )
                })?;
                // `ore.waitForGPU()` returns strictly after every committed ORE
                // completion handler (and its `set_async_error_hook` into
                // `self.in_flight_tracker.errors`) has run, so consuming from
                // `in_flight_tracker` alone avoids double-reporting ORE errors.
                ore.waitForGPU();
            }
        }
        if let Some(error) = self.in_flight_tracker.take_async_error() {
            return Err(RendererError::NativeMetal(error));
        }
        Ok(())
    }

    pub(super) fn finish(
        &mut self,
        current_frame_number: u64,
        safe_frame_number: u64,
    ) -> Result<MechanicalCompletionToken, RendererError> {
        self.finish_impl(current_frame_number, safe_frame_number)
    }

    fn make_standard_continuation(
        &self,
        token: MechanicalCompletionToken,
    ) -> PostFlushContinuation {
        let errors = self.in_flight_tracker.error_state();
        Box::new(move |result: Result<(), String>| {
            if let Err(ref error) = result {
                errors.record_error(Some(error.clone()));
            }
            token.mark_complete(result);
        })
    }

    pub(super) fn finish_present(
        &mut self,
        current_frame_number: u64,
        safe_frame_number: u64,
        drawable: &ProtocolObject<dyn objc2_metal::MTLDrawable>,
        readback: Option<&super::NativeMetalReadback>,
        on_present_complete: Option<Box<dyn FnOnce() + Send>>,
        on_async_failure: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<MechanicalCompletionToken, RendererError> {
        // Wrap immediately so any early pre-commit failure or unwind still
        // delivers the caller's one-shot completion callback exactly once.
        let mut on_present_complete = OneShotOnDrop(on_present_complete);
        let was_batched = self.frame_batch_active;
        self.frame_batch_active = false;
        let mut batch = self.shared_cb.take();
        if !was_batched {
            self.frame_command_buffers_committed = 0;
        }
        let mut canvas_completions = std::mem::take(&mut self.frame_canvas_completions);
        #[cfg(feature = "native-ore-metal-experimental")]
        let mut ore_completions = std::mem::take(&mut self.frame_ore_completions);

        // Surface any already-failed prior asynchronous submission BEFORE
        // committing or presenting this frame, rather than attributing an older
        // failure to a newly presented drawable or completed readback.
        if let Some(error) = self.in_flight_tracker.take_async_error() {
            if let Some(aborted) = batch.take() {
                self.retire_aborted_batch(aborted, true);
            }
            return Err(RendererError::NativeMetal(error));
        }
        if !self.active_frame {
            if let Some(aborted) = batch.take() {
                self.retire_aborted_batch(aborted, true);
            }
            return Err(RendererError::NativeMetal(
                "mechanical RenderContext has no active frame".into(),
            ));
        }
        if self.frame_queue.is_none() {
            if let Some(aborted) = batch.take() {
                self.retire_aborted_batch(aborted, true);
            }
            return Err(RendererError::NativeMetal(
                "mechanical frame lost its queue snapshot".into(),
            ));
        }
        if self.target.is_none() {
            if let Some(aborted) = batch.take() {
                self.retire_aborted_batch(aborted, true);
            }
            return Err(RendererError::NativeMetal(
                "mechanical RenderContext has no installed target".into(),
            ));
        }

        // If `batch` is a preserved aborted batch from a prior borrow conflict,
        // retire it first rather than presenting it as the new frame!
        if batch.as_ref().is_some_and(|b| b.aborted_pending_retry) {
            if let Some(aborted) = batch.take() {
                self.retire_aborted_batch(aborted, true);
            }
            if self
                .shared_cb
                .as_ref()
                .is_some_and(|b| b.aborted_pending_retry)
            {
                self.frame_batch_active = was_batched;
                self.frame_canvas_completions = canvas_completions;
                #[cfg(feature = "native-ore-metal-experimental")]
                {
                    self.frame_ore_completions = ore_completions;
                }
                let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
                context.abortFrameExecutable();
                self.active_frame = false;
                self.frame_queue = None;
                return Err(RendererError::NativeMetal(
                    "ORE context is actively borrowed and cannot retire prior aborted batch before present"
                        .into(),
                ));
            }
            canvas_completions.clear();
            #[cfg(feature = "native-ore-metal-experimental")]
            ore_completions.clear();
        }

        // If the accumulated shared command buffer has already consumed every
        // ring slot (`METAL_BUFFER_RING_SIZE`), commit it first so the screen
        // flush cannot deadlock waiting on an uncommitted slot.
        if batch
            .as_ref()
            .is_some_and(|b| b.rive_flushes >= METAL_BUFFER_RING_SIZE)
        {
            self.shared_cb = batch.take();
            if let Err(error) = self.commit_shared_cb_mid_frame() {
                self.frame_batch_active = was_batched;
                self.frame_canvas_completions
                    .splice(0..0, canvas_completions);
                #[cfg(feature = "native-ore-metal-experimental")]
                self.frame_ore_completions.splice(0..0, ore_completions);
                let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
                context.abortFrameExecutable();
                self.active_frame = false;
                self.frame_queue = None;
                return Err(error);
            }
            canvas_completions.extend(std::mem::take(&mut self.frame_canvas_completions));
            #[cfg(feature = "native-ore-metal-experimental")]
            ore_completions.extend(std::mem::take(&mut self.frame_ore_completions));
        }

        #[cfg(feature = "native-ore-metal-experimental")]
        if let Some(ref mut pending_batch) = batch {
            if let Err(error) = self.finalize_batch_ore_on_cb(pending_batch) {
                self.shared_cb = batch.take();
                self.frame_batch_active = was_batched;
                self.frame_canvas_completions = canvas_completions;
                self.frame_ore_completions = ore_completions;
                let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
                context.abortFrameExecutable();
                self.active_frame = false;
                self.frame_queue = None;
                return Err(error);
            }
        }

        let Some(target) = self.target.as_mut() else {
            return Err(RendererError::NativeMetal(
                "mechanical RenderContext has no installed target".into(),
            ));
        };
        let render_target = core::ptr::from_mut(&mut *target.metal.base);

        // Acquire the single per-frame MTLCommandBuffer: reuse the batch CB
        // holding this frame's ORE + PushIsolation canvases, or allocate one
        // fresh CB when none were encoded before the screen draw.
        let active_batch = if let Some(b) = batch.take() {
            b
        } else {
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            let implementation = unsafe { metal_impl_mut(context) };
            let Some(handle) = implementation
                .metal
                .make_command_buffer(&mut implementation.execution)
            else {
                return Err(RendererError::NativeMetal(
                    "failed to allocate mechanical Metal command buffer".into(),
                ));
            };
            let Some(retained) = implementation.execution.retained_command_buffer(handle) else {
                implementation.execution.retire_handle(handle);
                return Err(RendererError::NativeMetal(
                    "mechanical Metal command buffer handle lost owner".into(),
                ));
            };
            SharedFrameCommandBuffer {
                command_handle: handle,
                command_buffer: retained,
                uncommitted_rive_slot_mask: 0,
                rive_flushes: 0,
                min_rive_flush_serial: 0,
                max_rive_flush_serial: 0,
                ore_slices: 0,
                #[cfg(feature = "native-ore-metal-experimental")]
                ore_active: false,
                aborted_pending_retry: false,
                rive_tokens: Vec::new(),
                #[cfg(feature = "native-ore-metal-experimental")]
                ore_tokens: Vec::new(),
            }
        };
        let mut command_handle = active_batch.command_handle;
        let command_buffer = active_batch.command_buffer;
        let uncommitted_mask = active_batch.uncommitted_rive_slot_mask;
        let prior_rive_flushes = active_batch.rive_flushes;
        let prior_min_flush_serial = active_batch.min_rive_flush_serial;
        let prior_ore_slices = active_batch.ore_slices;
        let cb_rive_tokens = active_batch.rive_tokens;
        #[cfg(feature = "native-ore-metal-experimental")]
        let cb_ore_tokens = active_batch.ore_tokens;

        let screen_token = MechanicalCompletionToken::default();
        let is_readback = readback.is_some();

        // Install the postFlush completion continuation strictly BEFORE
        // `flushExecutable`. For async presentation (`readback.is_none()`), the
        // presentation callback runs inside this single postFlush handler
        // strictly AFTER the Metal ring lock unlocks, eliminating both the
        // separate presentation `MTLCommandBuffer` and any out-of-order handler
        // race between ring unlock and caller wakeup.
        if is_readback {
            *self
                .completion_slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) =
                Some(self.make_standard_continuation(screen_token.clone()));
        } else {
            if let Some(failure_hook) = on_async_failure.as_ref() {
                for canvas in &canvas_completions {
                    canvas.set_error_hook(Arc::clone(failure_hook));
                }
                #[cfg(feature = "native-ore-metal-experimental")]
                for ore in &ore_completions {
                    ore.set_error_hook(Arc::clone(failure_hook));
                }
            }
            let errors_for_handler = self.in_flight_tracker.error_state();
            let screen_token_for_handler = screen_token.clone();
            let mut present_callback = on_present_complete;
            let async_failure = on_async_failure;
            // Construct dummy empty guard for the outer scope since ownership
            // transferred into the postFlush continuation (which still drops
            // and fires `OneShotOnDrop` if `flushExecutable` unwinds before
            // arming).
            on_present_complete = OneShotOnDrop(None);
            *self
                .completion_slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()) = Some(Box::new(move |result| {
                // On GPU failure, publish renderer health and restore player
                // render demand BEFORE dispatching `on_present_complete` so a
                // host woken by the completion callback never observes stale
                // `HEALTHY` or `render_required == false`.
                let mut failure_notified = false;
                if let Err(ref gpu_error) = result {
                    errors_for_handler.record_error(Some(gpu_error.clone()));
                    if let Some(ref failure_hook) = async_failure {
                        let hook = Arc::clone(failure_hook);
                        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                            hook();
                        }));
                        failure_notified = true;
                    }
                }
                // Deliver `on_present_complete` BEFORE marking `screen_token`
                // complete so `retire_completed()` / `wait_for_gpu()` cannot
                // observe completion ahead of callback delivery, while
                // containing callback panics so `mark_complete` always runs.
                let callback_result = present_callback.run();
                let combined = match (result, callback_result) {
                    (Err(gpu_error), _) => Err(gpu_error),
                    (Ok(()), Err(callback_error)) => {
                        errors_for_handler.record_error(Some(callback_error.clone()));
                        if !failure_notified {
                            if let Some(failure_hook) = async_failure {
                                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                                    move || {
                                        failure_hook();
                                    },
                                ));
                            }
                        }
                        Err(callback_error)
                    }
                    (Ok(()), Ok(())) => Ok(()),
                };
                screen_token_for_handler.mark_complete(combined);
            }));
        }

        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        unsafe { metal_impl_mut(context) }
            .metal
            .set_uncommitted_ring_mask(uncommitted_mask);
        let logical_flushes = context.m_logical_flushes.len();
        unsafe { metal_impl_mut(context) }
            .execution
            .record_logical_flushes(logical_flushes);
        let resources = FlushResources {
            renderTarget: render_target,
            externalCommandBuffer: (&raw mut command_handle).cast(),
            currentFrameNumber: current_frame_number,
            safeFrameNumber: safe_frame_number,
        };
        let flush_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            context.flushExecutable(&resources)
        }));
        if let Err(payload) = flush_result {
            // Keep any unconsumed completion continuation alive until all prior
            // canvases and ORE passes on `command_buffer` have retired on the
            // GPU so `OneShotOnDrop` cannot deliver `on_present_complete`
            // ahead of GPU completion (P2 #7).
            let unconsumed_continuation = self
                .completion_slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take();
            let unarmed = unconsumed_continuation.is_some();
            {
                let implementation = unsafe { metal_impl_mut(context) };
                implementation.metal.set_uncommitted_ring_mask(0);
                if unarmed {
                    implementation.metal.abort_unarmed_flush_after_unwind();
                    screen_token.mark_complete(Err(
                        "source flush unwound before completion callback installation".into(),
                    ));
                }
            }
            if !unarmed || prior_rive_flushes > 0 || prior_ore_slices > 0 {
                #[cfg(feature = "native-ore-metal-experimental")]
                let finalizer = self.ore_batch_finalizer.borrow().clone();
                {
                    let implementation = unsafe { metal_impl_mut(context) };
                    implementation
                        .metal
                        .commit_command_buffer(&mut implementation.execution, Some(command_handle));
                }
                #[cfg(feature = "native-ore-metal-experimental")]
                Self::notify_ore_external_committed_on_context(context, finalizer.as_ref());
                if command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                    command_buffer.waitUntilCompleted();
                }
                for token in cb_rive_tokens {
                    let _ = token.wait();
                }
                if !unarmed {
                    let _ = screen_token.wait();
                }
                #[cfg(feature = "native-ore-metal-experimental")]
                for ore in cb_ore_tokens {
                    let _ = ore.wait();
                }
                self.in_flight_tracker.mark_committed_through_encoded();
            } else {
                unsafe { metal_impl_mut(context) }
                    .execution
                    .retire_handle(command_handle);
            }
            context.abortFrameExecutable();
            #[cfg(feature = "native-ore-metal-experimental")]
            self.rive_hazard_tracker
                .clear_uncommitted_rive_cb_if_matching(&command_buffer);
            self.active_frame = false;
            self.frame_queue = None;
            // Deliver any deferred pre-`postFlush` completion callback strictly
            // AFTER GPU retirement of prior passes.
            drop(unconsumed_continuation);
            std::panic::resume_unwind(payload);
        }

        // Clear any unconsumed continuation (defensive; `postFlush` always
        // consumes it) and reset per-frame state now that the screen callback
        // is armed on `command_buffer`.
        let _ = self
            .completion_slot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take();
        unsafe { metal_impl_mut(context) }
            .metal
            .set_uncommitted_ring_mask(0);
        self.active_frame = false;
        self.frame_queue = None;
        let screen_flush_serial = self.in_flight_tracker.record_encoded_render_flush();
        let batch_min_flush_serial = if prior_min_flush_serial != 0 {
            prior_min_flush_serial
        } else {
            screen_flush_serial
        };
        let batch_max_flush_serial = screen_flush_serial;

        let mut all_cb_tokens = cb_rive_tokens.clone();
        all_cb_tokens.push(screen_token.clone());
        let mut committed_guard = CommittedFrameWaitGuard::with_commands(
            all_cb_tokens.clone(),
            command_buffer.clone(),
            Some(Arc::clone(&self.in_flight_tracker)),
        );

        if let Some(readback) = readback {
            // Encode the readback blit and presentation directly on the same
            // command buffer, then commit once and wait synchronously so
            // callers can immediately inspect readback bytes.
            let presentation_result = readback.encode(&command_buffer).map(|()| {
                command_buffer.presentDrawable(drawable);
            });
            #[cfg(feature = "native-ore-metal-experimental")]
            let finalizer = self.ore_batch_finalizer();
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            {
                let implementation = unsafe { metal_impl_mut(context) };
                implementation
                    .metal
                    .commit_command_buffer(&mut implementation.execution, Some(command_handle));
            }
            #[cfg(feature = "native-ore-metal-experimental")]
            self.rive_hazard_tracker
                .record_committed_rive_cb(command_buffer.clone());
            #[cfg(feature = "native-ore-metal-experimental")]
            Self::notify_ore_external_committed_on_context(context, finalizer.as_ref());
            self.frame_command_buffers_committed =
                self.frame_command_buffers_committed.saturating_add(1);
            self.last_frame_command_buffers_committed = self.frame_command_buffers_committed;
            if command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                command_buffer.waitUntilCompleted();
            }
            let source_result = screen_token.wait();
            committed_guard.disarm();
            self.in_flight_tracker
                .mark_committed_through(batch_max_flush_serial);
            let errors = self.in_flight_tracker.error_state();
            if let Err(RendererError::NativeMetal(ref msg)) = source_result {
                errors.clear_pending_if_eq(msg);
            }
            // Wait strictly on offscreen canvas and ORE submissions belonging
            // to THIS frame so neither a current sub-pass failure is missed nor
            // an unrelated earlier frame's failure is misattributed here.
            let mut sub_pass_result = Ok(());
            for canvas in canvas_completions.into_iter().chain(cb_rive_tokens) {
                if let Err(error) = canvas.wait() {
                    if let RendererError::NativeMetal(ref msg) = error {
                        errors.clear_pending_if_eq(msg);
                    }
                    if sub_pass_result.is_ok() {
                        sub_pass_result = Err(error);
                    }
                }
            }
            #[cfg(feature = "native-ore-metal-experimental")]
            for ore in ore_completions.into_iter().chain(cb_ore_tokens) {
                if let Err(msg) = ore.wait() {
                    errors.clear_pending_if_eq(&msg);
                    if sub_pass_result.is_ok() {
                        sub_pass_result = Err(RendererError::NativeMetal(msg));
                    }
                }
            }
            let callback_result = on_present_complete
                .run()
                .map_err(RendererError::NativeMetal);
            self.in_flight_tracker.retire_completed();
            let frame_result = finish_present_result(source_result, presentation_result);
            let frame_result = finish_present_result(frame_result, sub_pass_result);
            return finish_present_result(frame_result, callback_result).map(|()| screen_token);
        }

        // Normal pipelined presentation: schedule `presentDrawable:` on the
        // single coalesced frame command buffer and commit once without waiting.
        command_buffer.presentDrawable(drawable);
        #[cfg(feature = "native-ore-metal-experimental")]
        let finalizer = self.ore_batch_finalizer();
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        {
            let implementation = unsafe { metal_impl_mut(context) };
            implementation
                .metal
                .commit_command_buffer(&mut implementation.execution, Some(command_handle));
        }
        #[cfg(feature = "native-ore-metal-experimental")]
        self.rive_hazard_tracker
            .record_committed_rive_cb(command_buffer.clone());
        #[cfg(feature = "native-ore-metal-experimental")]
        Self::notify_ore_external_committed_on_context(context, finalizer.as_ref());
        self.frame_command_buffers_committed =
            self.frame_command_buffers_committed.saturating_add(1);
        self.last_frame_command_buffers_committed = self.frame_command_buffers_committed;
        self.in_flight_tracker.push_render_submission(
            batch_min_flush_serial,
            batch_max_flush_serial,
            command_buffer,
            all_cb_tokens,
        );
        committed_guard.disarm();
        Ok(screen_token)
    }

    fn finish_impl(
        &mut self,
        current_frame_number: u64,
        safe_frame_number: u64,
    ) -> Result<MechanicalCompletionToken, RendererError> {
        self.flush_active_batch_for_standalone_flush()?;
        if !self.active_frame {
            return Err(RendererError::NativeMetal(
                "mechanical RenderContext has no active frame".into(),
            ));
        }
        let Some(target) = self.target.as_mut() else {
            return Err(RendererError::NativeMetal(
                "mechanical RenderContext has no installed target".into(),
            ));
        };
        let render_target = core::ptr::from_mut(&mut *target.metal.base);
        let completion =
            self.flush_and_commit(render_target, current_frame_number, safe_frame_number)?;
        self.active_frame = false;
        self.frame_queue = None;
        Ok(completion)
    }

    fn flush_canvas_onto_shared_cb(
        &mut self,
        render_target: *mut RenderTarget,
        current_frame_number: u64,
        safe_frame_number: u64,
    ) -> Result<(), RendererError> {
        if self
            .shared_cb
            .as_ref()
            .is_some_and(|batch| batch.rive_flushes >= METAL_BUFFER_RING_SIZE)
        {
            self.commit_shared_cb_mid_frame()?;
        }
        self.ensure_shared_cb()?;
        let (mut command_handle, uncommitted_mask) = {
            let Some(batch) = self.shared_cb.as_ref() else {
                return Err(RendererError::NativeMetal(
                    "shared Metal command buffer missing after allocation".into(),
                ));
            };
            (batch.command_handle, batch.uncommitted_rive_slot_mask)
        };
        let token = MechanicalCompletionToken::default();
        *self
            .completion_slot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) =
            Some(self.make_standard_continuation(token.clone()));

        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        unsafe { metal_impl_mut(context) }
            .metal
            .set_uncommitted_ring_mask(uncommitted_mask);
        let resources = FlushResources {
            renderTarget: render_target,
            externalCommandBuffer: (&raw mut command_handle).cast(),
            currentFrameNumber: current_frame_number,
            safeFrameNumber: safe_frame_number,
        };
        let flush_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            context.flushExecutable(&resources)
        }));
        if let Err(payload) = flush_result {
            let unarmed = self
                .completion_slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take()
                .is_some();
            {
                let implementation = unsafe { metal_impl_mut(context) };
                implementation.metal.set_uncommitted_ring_mask(0);
                if unarmed {
                    implementation.metal.abort_unarmed_flush_after_unwind();
                    token.mark_complete(Err(
                        "source canvas flush unwound before completion callback installation"
                            .into(),
                    ));
                }
            }
            if let Some(mut batch) = self.shared_cb.take() {
                if !unarmed {
                    batch.rive_flushes = batch.rive_flushes.saturating_add(1);
                    batch.rive_tokens.push(token);
                }
                self.retire_aborted_batch(batch, true);
            }
            unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) }.abortFrameExecutable();
            std::panic::resume_unwind(payload);
        }

        let ring = unsafe { metal_impl_ref(context) }.metal.current_ring_idx();
        let updated_mask = uncommitted_mask | (1u32 << ring);
        unsafe { metal_impl_mut(context) }
            .metal
            .set_uncommitted_ring_mask(updated_mask);
        let flush_serial = self.in_flight_tracker.record_encoded_render_flush();
        #[cfg(feature = "native-ore-metal-experimental")]
        let shared_cb_for_hazard = self.shared_cb.as_ref().map(|b| b.command_buffer.clone());
        if let Some(batch) = self.shared_cb.as_mut() {
            batch.uncommitted_rive_slot_mask = updated_mask;
            batch.rive_flushes = batch.rive_flushes.saturating_add(1);
            if batch.min_rive_flush_serial == 0 {
                batch.min_rive_flush_serial = flush_serial;
            }
            batch.max_rive_flush_serial = flush_serial;
            batch.rive_tokens.push(token);
        }
        #[cfg(feature = "native-ore-metal-experimental")]
        if let Some(cb) = shared_cb_for_hazard {
            self.rive_hazard_tracker.set_uncommitted_rive_cb(Some(cb));
        }
        Ok(())
    }

    pub(super) fn finish_canvas(&mut self, canvas: &mut RenderCanvas) -> Result<(), RendererError> {
        if self.frame_batch_active {
            return self.flush_canvas_onto_shared_cb(canvas.renderTarget(), 0, 0);
        }
        // ScriptedCanvas::endFrame / finishRenderCanvasExecutable use the
        // canvas target and default (zero) frame serials, then commit once.
        let token = self.flush_and_commit(canvas.renderTarget(), 0, 0)?;
        self.frame_canvas_completions
            .retain(|existing| !existing.is_complete() || existing.error().is_some());
        self.frame_canvas_completions.push(token);
        Ok(())
    }

    /// The host owns submission/completion of a supplied command buffer and
    /// retains this pinned context until its callbacks have finished.
    pub(super) unsafe fn finish_canvas_with_resources(
        &mut self,
        canvas: &mut RenderCanvas,
        resources: nux_render_api::RenderCanvasFlushResources,
    ) -> Result<(), RendererError> {
        if resources.external_command_buffer.is_null() {
            if self.frame_batch_active {
                return self.flush_canvas_onto_shared_cb(
                    canvas.renderTarget(),
                    resources.current_frame_number,
                    resources.safe_frame_number,
                );
            }
            let token = self.flush_and_commit(
                canvas.renderTarget(),
                resources.current_frame_number,
                resources.safe_frame_number,
            )?;
            self.frame_canvas_completions
                .retain(|existing| !existing.is_complete() || existing.error().is_some());
            self.frame_canvas_completions.push(token);
        } else {
            self.flush_active_batch_for_standalone_flush()?;
            let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
            unsafe {
                context.finishRenderCanvasWithResourcesExecutable(
                    canvas,
                    FlushResources {
                        externalCommandBuffer: resources.external_command_buffer,
                        currentFrameNumber: resources.current_frame_number,
                        safeFrameNumber: resources.safe_frame_number,
                        ..Default::default()
                    },
                    true,
                );
            }
            let serial = self.in_flight_tracker.record_encoded_render_flush();
            self.in_flight_tracker.mark_committed_through(serial);
        }
        Ok(())
    }

    fn flush_and_commit(
        &mut self,
        render_target: *mut RenderTarget,
        current_frame_number: u64,
        safe_frame_number: u64,
    ) -> Result<MechanicalCompletionToken, RendererError> {
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let command_buffer =
            RenderContextImplContract::makeCommandBuffer(unsafe { metal_impl_mut(context) });
        if command_buffer.is_null() {
            return Err(RendererError::NativeMetal(
                "failed to allocate mechanical Metal command buffer".into(),
            ));
        }
        self.flush_command(
            render_target,
            current_frame_number,
            safe_frame_number,
            command_buffer,
            |implementation, command| unsafe {
                RenderContextImplContract::commitCommandBuffer(implementation, command);
            },
        )
    }

    // TestingWindowMetal{Texture,Layer}::flushPLSContext uses the window's
    // native command, not the generic canvas make/commit command-buffer API.
    #[cfg(test)]
    pub(super) fn flush_window(
        &mut self,
        offscreen: Option<&mut RenderCanvas>,
        command: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    ) -> Result<MechanicalCompletionToken, RendererError> {
        self.flush_active_batch_for_standalone_flush()?;
        let screen = offscreen.is_none();
        let target = if let Some(canvas) = offscreen {
            canvas.renderTarget()
        } else {
            if !self.active_frame {
                return Err(RendererError::NativeMetal(
                    "window has no active screen frame".into(),
                ));
            }
            let target = self
                .target
                .as_mut()
                .ok_or_else(|| RendererError::NativeMetal("window has no screen target".into()))?;
            core::ptr::from_mut(&mut *target.metal.base)
        };
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let handle = unsafe { metal_impl_mut(context) }
            .execution
            .insert_window_command_buffer(command.clone());
        let opaque = Box::into_raw(Box::new(handle)).cast();
        let completion =
            self.flush_command(target, 0, 0, opaque, move |implementation, opaque| {
                let handle = unsafe { *Box::from_raw(opaque.cast::<Handle>()) };
                command.commit();
                implementation.execution.retire_handle(handle);
            })?;
        if screen {
            self.active_frame = false;
            self.frame_queue = None;
        }
        Ok(completion)
    }

    fn flush_command(
        &mut self,
        render_target: *mut RenderTarget,
        current_frame_number: u64,
        safe_frame_number: u64,
        command_buffer: *mut c_void,
        commit: impl FnOnce(&mut MechanicalRenderContextImpl, *mut c_void),
    ) -> Result<MechanicalCompletionToken, RendererError> {
        let completion = MechanicalCompletionToken::default();
        let continuation = self.make_standard_continuation(completion.clone());
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let command_handle = unsafe { *command_buffer.cast::<Handle>() };
        let command_wait = unsafe { metal_impl_mut(context) }
            .execution
            .retained_command_buffer(command_handle)
            .expect("source command-buffer handle has a live native owner");
        let resources = FlushResources {
            renderTarget: render_target,
            externalCommandBuffer: command_buffer,
            currentFrameNumber: current_frame_number,
            safeFrameNumber: safe_frame_number,
        };
        *self
            .completion_slot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(continuation);
        let logical_flushes = context.m_logical_flushes.len();
        unsafe { metal_impl_mut(context) }
            .execution
            .record_logical_flushes(logical_flushes);
        let flush_result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| unsafe {
            context.flushExecutable(&resources)
        }));
        if let Err(payload) = flush_result {
            // `postFlush` takes the slot at the instant it arms the callback.
            // If the token is still present, the raw ring callback does not
            // exist and the Rust adapter must restore the selected source
            // ring synchronously. Otherwise commit the exact retained source
            // command and wait until that callback has released its pointer
            // before allowing the pinned context to unwind.
            let unarmed = self
                .completion_slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take()
                .is_some();
            if unarmed {
                unsafe { metal_impl_mut(context) }
                    .metal
                    .abort_unarmed_flush_after_unwind();
                completion.mark_complete(Err(
                    "source flush unwound before completion callback installation".into(),
                ));
            }
            commit(unsafe { metal_impl_mut(context) }, command_buffer);
            if !unarmed {
                command_wait.waitUntilCompleted();
            }
            // `flushExecutable` normally clears the source per-frame arenas
            // and debug frame bit after `postFlush`. A Rust unwind can leave
            // that authored tail unexecuted, so restore the same quiescent
            // owner state only after any armed raw callback has completed.
            context.abortFrameExecutable();
            self.active_frame = false;
            self.frame_queue = None;
            std::panic::resume_unwind(payload);
        }

        // The source callback is armed now. Establish the wait guard before
        // entering the commit bridge so a Rust unwind after native commit can
        // never release the pinned context ahead of the raw ring pointer.
        let flush_serial = self.in_flight_tracker.record_encoded_render_flush();
        let mut source_guard =
            CommittedFrameWaitGuard::with_command(completion.clone(), command_wait.clone());
        commit(unsafe { metal_impl_mut(context) }, command_buffer);
        #[cfg(feature = "native-ore-metal-experimental")]
        self.rive_hazard_tracker
            .record_committed_rive_cb(command_wait.clone());
        // Only committed commands enter the teardown fence. The existing
        // unwind guard commits/drains an armed callback before propagating a
        // flush panic, so an unsent command can never deadlock final release.
        self.in_flight_tracker.push_render_submission(
            flush_serial,
            flush_serial,
            command_wait,
            vec![completion.clone()],
        );
        source_guard.disarm();
        Ok(completion)
    }
}
