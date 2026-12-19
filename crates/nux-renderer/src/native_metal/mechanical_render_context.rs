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
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::Instant;
#[cfg(feature = "native-ore-metal-experimental")]
use std::{cell::RefCell, rc::Rc};

use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{
    MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandQueue, MTLDevice, MTLPixelFormat,
    MTLTexture,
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
use super::command_submission::{
    NativeMetalSubmissionCompletion, commit_async_with_callback, make_command_buffer_on_queue,
};
use super::context_options::{NativeMetalContextOptions, ShaderCompilationMode};
use super::objc2_execution::{ActualMetalExecutionInventory, Objc2MetalExecution};
use super::source_capabilities::MetalCapabilitySelection;

use mechanical_metal::source_execution::{
    Handle, MetalExecution, PixelFormat, RenderContextMetal, RenderTargetMetal,
};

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
}

#[cfg(test)]
fn inject_panic_after_post_flush_once() {
    PANIC_AFTER_POST_FLUSH.with(|slot| slot.set(true));
}

#[cfg(test)]
fn take_panic_after_post_flush() -> bool {
    PANIC_AFTER_POST_FLUSH.with(|slot| slot.replace(false))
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
    completion_slot: Arc<Mutex<Option<MechanicalCompletionToken>>>,
    in_flight_tracker: Arc<InFlightTracker>,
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
        self.metal.map_buffer_ring(name, size).cast()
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
            let errors = self.in_flight_tracker.error_state();
            let completion = self
                .completion_slot
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .take()
                .map(|completion| {
                    Arc::new(move |result: Result<(), String>| {
                        if let Err(ref error) = result {
                            errors.record_error(Some(error.clone()));
                        }
                        completion.mark_complete(result);
                    }) as Arc<dyn Fn(Result<(), String>) + Send + Sync + 'static>
                });
            unsafe {
                self.metal
                    .post_flush(&mut self.execution, command, completion)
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
    completion: Option<MechanicalCompletionToken>,
    command: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
}

impl CommittedFrameWaitGuard {
    fn new(completion: MechanicalCompletionToken) -> Self {
        Self {
            completion: Some(completion),
            command: None,
        }
    }

    fn with_command(
        completion: MechanicalCompletionToken,
        command: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    ) -> Self {
        Self {
            completion: Some(completion),
            command: Some(command),
        }
    }

    fn disarm(&mut self) {
        self.completion = None;
        self.command = None;
    }
}

impl Drop for CommittedFrameWaitGuard {
    fn drop(&mut self) {
        // Metal documents `waitUntilCompleted` as waiting for the command and
        // all completion handlers. That is the terminal lifetime seam for the
        // raw SourceMutex pointer; a separately published token alone cannot
        // prove all handlers have retired.
        if let Some(command) = self.command.take() {
            command.waitUntilCompleted();
        }
        if let Some(completion) = self.completion.take() {
            let _ = completion.wait();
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
    submission_epoch: u64,
    is_render: bool,
    command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    completion: MechanicalCompletionToken,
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
    submission_epoch: u64,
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

    pub(crate) fn current_submission_epoch(&self) -> u64 {
        self.lock().submission_epoch
    }

    fn retire_completed_locked(state: &mut InFlightTrackerState) {
        state
            .in_flight
            .retain(|entry| !entry.completion.is_complete());
    }

    fn retire_completed(&self) {
        let mut state = self.lock();
        Self::retire_completed_locked(&mut state);
    }

    fn push_submission(
        &self,
        is_render: bool,
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        completion: MechanicalCompletionToken,
    ) {
        let mut state = self.lock();
        Self::retire_completed_locked(&mut state);
        if is_render {
            state.submission_epoch = state.submission_epoch.wrapping_add(1);
        }
        let submission_epoch = state.submission_epoch;
        state.in_flight.push(InFlightSubmission {
            submission_epoch,
            is_render,
            command_buffer,
            completion,
        });
    }

    /// Waits for every committed render command buffer up through
    /// `target_epoch` without holding the tracker lock across GPU waits.
    /// Each submission records any GPU error once directly into `self.errors`
    /// before `mark_complete`, so waiting/retiring never re-inserts an already
    /// reported error.
    pub(crate) fn wait_until_submission_completed(&self, target_epoch: u64) {
        if target_epoch == 0 {
            return;
        }
        let mut to_wait = Vec::new();
        {
            let mut state = self.lock();
            let mut index = 0;
            while index < state.in_flight.len() {
                if state.in_flight[index].is_render
                    && state.in_flight[index].submission_epoch <= target_epoch
                {
                    to_wait.push(state.in_flight.remove(index));
                } else {
                    index += 1;
                }
            }
            Self::retire_completed_locked(&mut state);
        }
        for entry in to_wait {
            if entry.command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                entry.command_buffer.waitUntilCompleted();
            }
            let _ = entry.completion.wait();
        }
    }

    pub(crate) fn drain(&self) {
        let drained = std::mem::take(&mut self.lock().in_flight);
        for entry in drained {
            if entry.command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                entry.command_buffer.waitUntilCompleted();
            }
            let _ = entry.completion.wait();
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
            .map(|entry| entry.completion.clone())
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
}

/// Frame-capable product owner for the mechanical generic/Metal path.
pub(super) struct MechanicalRenderContext {
    render_context: Pin<Box<RenderContext>>,
    target: Option<Box<MechanicalRenderTargetOwner>>,
    width: u32,
    height: u32,
    mode: RenderMode,
    completion_slot: Arc<Mutex<Option<MechanicalCompletionToken>>>,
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
}

impl Drop for MechanicalRenderContext {
    fn drop(&mut self) {
        // Source postFlush borrows a mutex in the pinned Metal context.
        // Canvas and pipelined presentation submissions are asynchronous, so
        // the Rust host's final release must retire their callbacks before
        // dropping that context.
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
        RiveRenderImageHandle::from_exact(image)
    }

    pub(super) fn adopt_image_handle(
        &mut self,
        texture: Retained<ProtocolObject<dyn MTLTexture>>,
        width: u32,
        height: u32,
    ) -> Option<RiveRenderImageHandle> {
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
        let texture = unsafe { rcp::from_ptr(Box::into_raw(Box::new(native)).cast::<Texture>()) };
        let image = make_rcp(|| unsafe { RiveRenderImage::new(texture) });
        RiveRenderImageHandle::from_exact(image)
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
            && self
                .target
                .as_ref()
                .and_then(|target| target.retained_target_texture())
                .is_some_and(|current| Retained::as_ptr(&current) == std::ptr::from_ref(texture))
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
        let context = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let ore = context.oreExecutable();
        if ore.is_null() {
            return None;
        }
        match unsafe { &mut *ore } {
            OreContext::Metal(context) => Some(callback(&mut context.borrow_mut())),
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

    /// Replace only the target generation. The pinned RenderContext, source
    /// factory, rings, caches, and command queue remain installed for the
    /// lifetime of this product context.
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
        let format = target_pixel_format(texture.pixelFormat()).ok_or_else(|| {
            RendererError::NativeMetal("unsupported mechanical Metal target format".into())
        })?;
        let implementation = unsafe { Pin::get_unchecked_mut(self.render_context.as_mut()) };
        let implementation_metal = unsafe { metal_impl_mut(implementation) };
        let texture_handle = implementation_metal
            .execution
            .insert_texture(texture.clone());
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

    pub(super) fn wait_for_gpu(&mut self) -> Result<(), RendererError> {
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
        let canvas_completions = std::mem::take(&mut self.frame_canvas_completions);
        #[cfg(feature = "native-ore-metal-experimental")]
        let ore_completions = std::mem::take(&mut self.frame_ore_completions);
        // Surface any already-failed prior asynchronous submission BEFORE
        // committing or presenting this frame, rather than attributing an older
        // failure to a newly presented drawable or completed readback.
        if let Some(error) = self.in_flight_tracker.take_async_error() {
            return Err(RendererError::NativeMetal(error));
        }
        let queue = self.frame_queue.clone().ok_or_else(|| {
            RendererError::NativeMetal("mechanical frame lost its queue snapshot".into())
        })?;
        let completion = self.finish_impl(current_frame_number, safe_frame_number)?;
        let mut committed_guard = CommittedFrameWaitGuard::new(completion.clone());
        let command_buffer = match make_command_buffer_on_queue(&queue) {
            Ok(command_buffer) => command_buffer,
            Err(error) => {
                let source_result = completion.wait();
                if let Err(RendererError::NativeMetal(ref msg)) = source_result {
                    self.in_flight_tracker.error_state().clear_pending_if_eq(msg);
                }
                committed_guard.disarm();
                return finish_present_result(source_result, Err(error)).map(|()| completion);
            }
        };
        if let Some(readback) = readback {
            // Explicit pixel readback requires synchronous GPU completion
            // before returning so callers can immediately inspect readback bytes.
            let presentation_result = readback.encode(&command_buffer).and_then(|()| {
                command_buffer.presentDrawable(drawable);
                let presentation = NativeMetalSubmissionCompletion::commit(&command_buffer);
                presentation.wait()
            });
            // Always observe the source completion before disarming the guard.
            // If both submissions fail, the source error is authoritative because
            // it covers the committed callback/ring lifetime that this method
            // owns; presentation failure is only returned when source work was
            // successful.
            let source_result = completion.wait();
            committed_guard.disarm();
            let errors = self.in_flight_tracker.error_state();
            if let Err(RendererError::NativeMetal(ref msg)) = source_result {
                errors.clear_pending_if_eq(msg);
            }
            // Wait strictly on offscreen canvas and ORE submissions belonging
            // to THIS frame so neither a current sub-pass failure is missed nor
            // an unrelated earlier frame's failure is misattributed here.
            let mut sub_pass_result = Ok(());
            for canvas in canvas_completions {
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
            for ore in ore_completions {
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
            return finish_present_result(frame_result, callback_result).map(|()| completion);
        }

        // Normal presentation pipelines asynchronously up to `kBufferRingSize`
        // (= 3) frames in flight: `RenderContextMetal::prepare_to_flush` gates
        // CPU work only when all three buffer-ring slots are busy, while
        // `self.in_flight_tracker` retains committed render and presentation
        // command buffers for `wait_for_gpu()`, queue-switch, and `Drop` draining.
        if let Some(failure_hook) = on_async_failure.as_ref() {
            completion.set_error_hook(Arc::clone(failure_hook));
            for canvas in canvas_completions {
                canvas.set_error_hook(Arc::clone(failure_hook));
            }
            #[cfg(feature = "native-ore-metal-experimental")]
            for ore in ore_completions {
                ore.set_error_hook(Arc::clone(failure_hook));
            }
        }
        command_buffer.presentDrawable(drawable);
        let present_completion = MechanicalCompletionToken::default();
        let present_completion_for_handler = present_completion.clone();
        let errors_for_handler = self.in_flight_tracker.error_state();
        commit_async_with_callback(&command_buffer, move |result| {
            // On GPU presentation failure, publish renderer health and restore
            // player render demand BEFORE dispatching `on_present_complete` so
            // a host woken by the completion callback never observes stale
            // `HEALTHY` or `render_required == false`.
            let mut failure_notified = false;
            if let Err(ref gpu_error) = result {
                errors_for_handler.record_error(Some(gpu_error.clone()));
                if let Some(ref failure_hook) = on_async_failure {
                    let hook = Arc::clone(failure_hook);
                    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                        hook();
                    }));
                    failure_notified = true;
                }
            }
            // Deliver `on_present_complete` BEFORE marking `present_completion`
            // complete so `retire_completed()` / `wait_for_gpu()` cannot observe
            // completion ahead of callback delivery, while containing callback
            // panics so `mark_complete` always runs.
            let callback_result = on_present_complete.run();
            let combined = match (result, callback_result) {
                (Err(gpu_error), _) => Err(gpu_error),
                (Ok(()), Err(callback_error)) => {
                    errors_for_handler.record_error(Some(callback_error.clone()));
                    if !failure_notified {
                        if let Some(failure_hook) = on_async_failure {
                            let _ =
                                std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                                    failure_hook();
                                }));
                        }
                    }
                    Err(callback_error)
                }
                (Ok(()), Ok(())) => Ok(()),
            };
            present_completion_for_handler.mark_complete(combined);
        });
        self.in_flight_tracker
            .push_submission(false, command_buffer, present_completion);
        committed_guard.disarm();
        Ok(completion)
    }

    fn finish_impl(
        &mut self,
        current_frame_number: u64,
        safe_frame_number: u64,
    ) -> Result<MechanicalCompletionToken, RendererError> {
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

    pub(super) fn finish_canvas(&mut self, canvas: &mut RenderCanvas) -> Result<(), RendererError> {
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
            let token = self.flush_and_commit(
                canvas.renderTarget(),
                resources.current_frame_number,
                resources.safe_frame_number,
            )?;
            self.frame_canvas_completions
                .retain(|existing| !existing.is_complete() || existing.error().is_some());
            self.frame_canvas_completions.push(token);
        } else {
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
        let completion = MechanicalCompletionToken::default();
        *self
            .completion_slot
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(completion.clone());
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
        let mut source_guard =
            CommittedFrameWaitGuard::with_command(completion.clone(), command_wait.clone());
        commit(unsafe { metal_impl_mut(context) }, command_buffer);
        // Only committed commands enter the teardown fence. The existing
        // unwind guard commits/drains an armed callback before propagating a
        // flush panic, so an unsent command can never deadlock final release.
        self.in_flight_tracker
            .push_submission(true, command_wait, completion.clone());
        source_guard.disarm();
        Ok(completion)
    }
}
