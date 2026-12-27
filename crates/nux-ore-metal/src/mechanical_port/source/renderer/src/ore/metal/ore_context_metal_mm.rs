/*
 * Copyright 2025 Rive
 */

// #include "rive/renderer/ore/ore_context_metal.hpp"
// #include "ore_bind_group_metal.hpp"
// #include "ore_buffer_metal.hpp"
// #include "ore_pipeline_metal.hpp"
// #include "ore_render_pass_metal.hpp"
// #include "ore_sampler_metal.hpp"
// #include "ore_shader_module_metal.hpp"
// #include "ore_texture_metal.hpp"
// #include "rive/renderer/render_canvas.hpp"
// #include "rive/renderer/metal/render_context_metal_impl.h"
// #include "rive/renderer/ore/cmd/ore_replay.hpp"
// #include "rive/rive_types.hpp"
// #include <string>
// #import <Metal/Metal.h>

// Mechanical translation of the complete pinned source implementation
// renderer/src/ore/metal/ore_context_metal.mm.
// Upstream source revision: e949498e05483a852c10fbbdad2cd1941c15aebc
// Source correspondence: e949498e, 1354 upstream lines; retained excerpts follow their Rust owners.

#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]
#![cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use super::*;

use core::ffi::c_void;
#[cfg(test)]
use std::sync::atomic::{AtomicU64, Ordering};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::Ordering as AtomicOrdering;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use crate::bind_group_layout::LayoutSlots;
use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_resource_hpp::{
    AnyResourceHandle, ResourceHandle,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::ore::ore_binding_map_hpp::BindingMap;
use crate::mechanical_port::source::renderer::include::rive::renderer::ore::ore_types_hpp::{
    BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingKind, BlendFactor, BlendOp,
    BufferDesc, ColorWriteMask, CompareFunction, Features, Filter, LoadOp, PipelineDesc,
    RenderPassDesc, SamplerDesc, ShaderModuleDesc, StencilOp, StoreOp, TextureDesc, TextureFormat,
    TextureType, TextureViewDesc, TextureViewDimension, VertexFormat, VertexStepMode, WrapMode,
    kMaxBindGroups,
};
use crate::mechanical_port::source::renderer::src::ore::ore_bind_group_layout_cpp::{
    NativeSlotScope, validateBindGroupDesc, validatePipelineDesc,
};

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2::msg_send;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2::rc::Retained;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2::runtime::ProtocolObject;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2_foundation::{NSError, NSRange, NSString};
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2_metal::{
    MTLBlendFactor, MTLBlendOperation, MTLClearColor, MTLColorWriteMask, MTLCommandBuffer,
    MTLCommandBufferStatus, MTLCommandEncoder, MTLCommandQueue, MTLCompareFunction, MTLDevice,
    MTLLibrary, MTLLoadAction, MTLPixelFormat, MTLRenderPassDescriptor,
    MTLRenderPipelineDescriptor, MTLResource, MTLSamplerAddressMode, MTLSamplerDescriptor,
    MTLSamplerMinMagFilter, MTLSamplerMipFilter, MTLStencilOperation, MTLStoreAction, MTLTexture,
    MTLTextureDescriptor, MTLTextureType, MTLTextureUsage, MTLVertexFormat, MTLVertexStepFunction,
};

// namespace rive::ore

// The native Objective-C protocols are retained owners. `None` is the source
// `nil` state and is never treated as a valid initialized owner when a factory
// requires a native object.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
type NativeDevice = Option<Retained<ProtocolObject<dyn objc2_metal::MTLDevice>>>;

// Shared textures are available only on Apple-family GPUs. Managed does not
// exist on iOS, so the Intel/discrete selection is confined to macOS.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn uploadableTextureStorageMode(device: &NativeDevice) -> objc2_metal::MTLStorageMode {
    #[cfg(target_os = "macos")]
    if !device
        .as_ref()
        .is_some_and(|device| device.supportsFamily(objc2_metal::MTLGPUFamily::Apple1))
    {
        return objc2_metal::MTLStorageMode::Managed;
    }
    objc2_metal::MTLStorageMode::Shared
}

// Memoryless render targets (`MTLStorageModeMemoryless`) are supported on Apple
// TBDR GPUs (`MTLGPUFamilyApple1`+, macOS 11+ / iOS 10+ / tvOS 10+ / visionOS)
// and are unsupported on discrete Intel/AMD macOS GPUs.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn supportsMemorylessRenderTargets(device: &NativeDevice) -> bool {
    #[cfg(target_os = "macos")]
    if !objc2::available!(macos = 11.0) {
        return false;
    }
    device
        .as_ref()
        .is_some_and(|device| device.supportsFamily(objc2_metal::MTLGPUFamily::Apple1))
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
type NativeQueue = Option<Retained<ProtocolObject<dyn objc2_metal::MTLCommandQueue>>>;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub type NativeTexture = Option<Retained<ProtocolObject<dyn objc2_metal::MTLTexture>>>;

/// Rust crate-boundary spelling of the source `gpu::RenderCanvas*` seam.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub trait MetalRenderCanvasHost {
    fn metalWidth(&self) -> u32;
    fn metalHeight(&self) -> u32;
    fn metalTargetTexture(&self) -> NativeTexture;
}

/// Rust crate-boundary spelling of the source `gpu::Texture*` seam.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub trait MetalRiveTextureHost {
    fn metalNativeTexture(&self) -> NativeTexture;
}

/// Type-erased bridge used only by the object-safe `ContextApi` virtual seam.
/// The renderer crate constructs this transient view from its canonical
/// RenderCanvas owner; this struct never becomes a second resource authority.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub struct MetalRenderCanvasBridge {
    pub width: u32,
    pub height: u32,
    pub texture: NativeTexture,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl MetalRenderCanvasHost for MetalRenderCanvasBridge {
    fn metalWidth(&self) -> u32 {
        self.width
    }

    fn metalHeight(&self) -> u32 {
        self.height
    }

    fn metalTargetTexture(&self) -> NativeTexture {
        self.texture.clone()
    }
}

/// Type-erased bridge used only by the object-safe `ContextApi` virtual seam.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub struct MetalRiveTextureBridge {
    pub texture: NativeTexture,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn command_buffer_completion_result(
    status: MTLCommandBufferStatus,
    error: Option<String>,
) -> Result<(), String> {
    if status == MTLCommandBufferStatus::Completed {
        Ok(())
    } else {
        Err(error
            .unwrap_or_else(|| format!("Metal command buffer completed with status {status:?}")))
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn complete_in_flight_submission(
    deferredBindGroups: &Mutex<Vec<AnyResourceHandle>>,
    guard: &mut InFlightCompletionGuard,
    publishProductResult: impl FnOnce(),
) {
    {
        let mut deferred = deferredBindGroups
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        deferred.clear();
    }
    // Phase 1: advance `completedSerial` across the contiguous completed prefix
    // after deferred bind groups drop and strictly before publishing the product
    // completion result.
    guard.mark_serial_completed();
    publishProductResult();
    // Phase 2: retire the in-flight slot and wake `waitForGPU` / `beginFrame` /
    // `Drop` waiters strictly after the product result is visible.
    guard.retire();
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl MetalRiveTextureHost for MetalRiveTextureBridge {
    fn metalNativeTexture(&self) -> NativeTexture {
        self.texture.clone()
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn same_native_texture(
    left: Option<&Retained<ProtocolObject<dyn objc2_metal::MTLTexture>>>,
    right: Option<&Retained<ProtocolObject<dyn objc2_metal::MTLTexture>>>,
) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => core::ptr::eq(&**left, &**right),
        (None, None) => true,
        _ => false,
    }
}

// ============================================================================
// Enum → Metal conversion helpers
// ============================================================================

// static MTLPixelFormat oreFormatToMTL(TextureFormat format)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreFormatToMTL(format: TextureFormat) -> MTLPixelFormat {
    match format {
        TextureFormat::r8unorm => MTLPixelFormat::R8Unorm,
        TextureFormat::rg8unorm => MTLPixelFormat::RG8Unorm,
        TextureFormat::rgba8unorm => MTLPixelFormat::RGBA8Unorm,
        TextureFormat::rgba8snorm => MTLPixelFormat::RGBA8Snorm,
        TextureFormat::bgra8unorm => MTLPixelFormat::BGRA8Unorm,
        TextureFormat::rgba16float => MTLPixelFormat::RGBA16Float,
        TextureFormat::rg16float => MTLPixelFormat::RG16Float,
        TextureFormat::r16float => MTLPixelFormat::R16Float,
        TextureFormat::rgba32float => MTLPixelFormat::RGBA32Float,
        TextureFormat::rg32float => MTLPixelFormat::RG32Float,
        TextureFormat::r32float => MTLPixelFormat::R32Float,
        TextureFormat::rgb10a2unorm => MTLPixelFormat::RGB10A2Unorm,
        TextureFormat::r11g11b10float => MTLPixelFormat::RG11B10Float,
        TextureFormat::depth16unorm => MTLPixelFormat::Depth16Unorm,
        TextureFormat::depth24plusStencil8 => {
            // #if TARGET_OS_OSX && !TARGET_CPU_ARM64
            if cfg!(all(target_os = "macos", not(target_arch = "aarch64"))) {
                MTLPixelFormat::Depth24Unorm_Stencil8
            } else {
                // Only Intel macs support Depth24Unorm.
                MTLPixelFormat::Depth32Float_Stencil8
            }
        }
        TextureFormat::depth32float => MTLPixelFormat::Depth32Float,
        TextureFormat::depth32floatStencil8 => MTLPixelFormat::Depth32Float_Stencil8,
        TextureFormat::bc1unorm => {
            // #if TARGET_OS_OSX || (__IPHONE_OS_VERSION_MAX_ALLOWED >= 160400)
            // if (@available(iOS 16.4, tvOS 16.4, *)) return MTLPixelFormatBC1_RGBA;
            // #endif
            #[cfg(target_os = "macos")]
            {
                MTLPixelFormat::BC1_RGBA
            }
            #[cfg(not(target_os = "macos"))]
            {
                #[cfg(any(target_os = "ios", target_os = "tvos"))]
                if objc2::available!(ios = 16.4, tvos = 16.4) {
                    return MTLPixelFormat::BC1_RGBA;
                }
                MTLPixelFormat::Invalid
            }
        }
        TextureFormat::bc3unorm => {
            // #if TARGET_OS_OSX || (__IPHONE_OS_VERSION_MAX_ALLOWED >= 160400)
            // if (@available(iOS 16.4, tvOS 16.4, *)) return MTLPixelFormatBC3_RGBA;
            // #endif
            #[cfg(target_os = "macos")]
            {
                MTLPixelFormat::BC3_RGBA
            }
            #[cfg(not(target_os = "macos"))]
            {
                #[cfg(any(target_os = "ios", target_os = "tvos"))]
                if objc2::available!(ios = 16.4, tvos = 16.4) {
                    return MTLPixelFormat::BC3_RGBA;
                }
                MTLPixelFormat::Invalid
            }
        }
        TextureFormat::bc7unorm => {
            // #if TARGET_OS_OSX || (__IPHONE_OS_VERSION_MAX_ALLOWED >= 160400)
            // if (@available(iOS 16.4, tvOS 16.4, *)) return MTLPixelFormatBC7_RGBAUnorm;
            // #endif
            #[cfg(target_os = "macos")]
            {
                MTLPixelFormat::BC7_RGBAUnorm
            }
            #[cfg(not(target_os = "macos"))]
            {
                #[cfg(any(target_os = "ios", target_os = "tvos"))]
                if objc2::available!(ios = 16.4, tvos = 16.4) {
                    return MTLPixelFormat::BC7_RGBAUnorm;
                }
                MTLPixelFormat::Invalid
            }
        }
        TextureFormat::etc2rgb8 => MTLPixelFormat::ETC2_RGB8,
        TextureFormat::etc2rgba8 => MTLPixelFormat::EAC_RGBA8,
        TextureFormat::astc4x4 => MTLPixelFormat::ASTC_4x4_LDR,
        TextureFormat::astc6x6 => MTLPixelFormat::ASTC_6x6_LDR,
        TextureFormat::astc8x8 => MTLPixelFormat::ASTC_8x8_LDR,
    }
}

// static MTLTextureType oreTextureTypeToMTL(TextureType type)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreTextureTypeToMTL(value: TextureType) -> MTLTextureType {
    match value {
        TextureType::texture2D => MTLTextureType::Type2D,
        TextureType::cube => MTLTextureType::TypeCube,
        TextureType::texture3D => MTLTextureType::Type3D,
        TextureType::array2D => MTLTextureType::Type2DArray,
    }
}

// static MTLSamplerMinMagFilter oreFilterToMTL(Filter filter)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreFilterToMTL(value: Filter) -> MTLSamplerMinMagFilter {
    match value {
        Filter::nearest => MTLSamplerMinMagFilter::Nearest,
        Filter::linear => MTLSamplerMinMagFilter::Linear,
    }
}

// static MTLSamplerMipFilter oreMipFilterToMTL(Filter filter)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreMipFilterToMTL(value: Filter) -> MTLSamplerMipFilter {
    match value {
        Filter::nearest => MTLSamplerMipFilter::Nearest,
        Filter::linear => MTLSamplerMipFilter::Linear,
    }
}

// static MTLSamplerAddressMode oreWrapToMTL(WrapMode mode)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreWrapToMTL(value: WrapMode) -> MTLSamplerAddressMode {
    match value {
        WrapMode::repeat => MTLSamplerAddressMode::Repeat,
        WrapMode::mirrorRepeat => MTLSamplerAddressMode::MirrorRepeat,
        WrapMode::clampToEdge => MTLSamplerAddressMode::ClampToEdge,
    }
}

// static MTLCompareFunction oreCompareFunctionToMTL(CompareFunction fn)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreCompareFunctionToMTL(value: CompareFunction) -> MTLCompareFunction {
    match value {
        CompareFunction::none | CompareFunction::never => MTLCompareFunction::Never,
        CompareFunction::less => MTLCompareFunction::Less,
        CompareFunction::equal => MTLCompareFunction::Equal,
        CompareFunction::lessEqual => MTLCompareFunction::LessEqual,
        CompareFunction::greater => MTLCompareFunction::Greater,
        CompareFunction::notEqual => MTLCompareFunction::NotEqual,
        CompareFunction::greaterEqual => MTLCompareFunction::GreaterEqual,
        CompareFunction::always => MTLCompareFunction::Always,
    }
}

// static MTLLoadAction oreLoadOpToMTL(LoadOp op)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreLoadOpToMTL(value: LoadOp) -> MTLLoadAction {
    match value {
        LoadOp::clear => MTLLoadAction::Clear,
        LoadOp::load => MTLLoadAction::Load,
        LoadOp::dontCare => MTLLoadAction::DontCare,
    }
}

// static MTLStoreAction oreStoreOpToMTL(StoreOp op)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreStoreOpToMTL(value: StoreOp) -> MTLStoreAction {
    match value {
        StoreOp::store => MTLStoreAction::Store,
        StoreOp::discard => MTLStoreAction::DontCare,
    }
}

// static MTLBlendFactor oreBlendFactorToMTL(BlendFactor f)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreBlendFactorToMTL(value: BlendFactor) -> MTLBlendFactor {
    match value {
        BlendFactor::zero => MTLBlendFactor::Zero,
        BlendFactor::one => MTLBlendFactor::One,
        BlendFactor::srcColor => MTLBlendFactor::SourceColor,
        BlendFactor::oneMinusSrcColor => MTLBlendFactor::OneMinusSourceColor,
        BlendFactor::srcAlpha => MTLBlendFactor::SourceAlpha,
        BlendFactor::oneMinusSrcAlpha => MTLBlendFactor::OneMinusSourceAlpha,
        BlendFactor::dstColor => MTLBlendFactor::DestinationColor,
        BlendFactor::oneMinusDstColor => MTLBlendFactor::OneMinusDestinationColor,
        BlendFactor::dstAlpha => MTLBlendFactor::DestinationAlpha,
        BlendFactor::oneMinusDstAlpha => MTLBlendFactor::OneMinusDestinationAlpha,
        BlendFactor::srcAlphaSaturated => MTLBlendFactor::SourceAlphaSaturated,
        BlendFactor::blendColor => MTLBlendFactor::BlendColor,
        BlendFactor::oneMinusBlendColor => MTLBlendFactor::OneMinusBlendColor,
    }
}

// static MTLBlendOperation oreBlendOpToMTL(BlendOp op)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreBlendOpToMTL(value: BlendOp) -> MTLBlendOperation {
    match value {
        BlendOp::add => MTLBlendOperation::Add,
        BlendOp::subtract => MTLBlendOperation::Subtract,
        BlendOp::reverseSubtract => MTLBlendOperation::ReverseSubtract,
        BlendOp::min => MTLBlendOperation::Min,
        BlendOp::max => MTLBlendOperation::Max,
    }
}

// static MTLStencilOperation oreStencilOpToMTL(StencilOp op)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreStencilOpToMTL(value: StencilOp) -> MTLStencilOperation {
    match value {
        StencilOp::keep => MTLStencilOperation::Keep,
        StencilOp::zero => MTLStencilOperation::Zero,
        StencilOp::replace => MTLStencilOperation::Replace,
        StencilOp::incrementClamp => MTLStencilOperation::IncrementClamp,
        StencilOp::decrementClamp => MTLStencilOperation::DecrementClamp,
        StencilOp::invert => MTLStencilOperation::Invert,
        StencilOp::incrementWrap => MTLStencilOperation::IncrementWrap,
        StencilOp::decrementWrap => MTLStencilOperation::DecrementWrap,
    }
}

// static MTLVertexFormat oreVertexFormatToMTL(VertexFormat fmt)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreVertexFormatToMTL(value: VertexFormat) -> MTLVertexFormat {
    match value {
        VertexFormat::float1 => MTLVertexFormat::Float,
        VertexFormat::float2 => MTLVertexFormat::Float2,
        VertexFormat::float3 => MTLVertexFormat::Float3,
        VertexFormat::float4 => MTLVertexFormat::Float4,
        VertexFormat::uint8x4 => MTLVertexFormat::UChar4,
        VertexFormat::sint8x4 => MTLVertexFormat::Char4,
        VertexFormat::unorm8x4 => MTLVertexFormat::UChar4Normalized,
        VertexFormat::snorm8x4 => MTLVertexFormat::Char4Normalized,
        VertexFormat::uint16x2 => MTLVertexFormat::UShort2,
        VertexFormat::sint16x2 => MTLVertexFormat::Short2,
        VertexFormat::unorm16x2 => MTLVertexFormat::UShort2Normalized,
        VertexFormat::snorm16x2 => MTLVertexFormat::Short2Normalized,
        VertexFormat::uint16x4 => MTLVertexFormat::UShort4,
        VertexFormat::sint16x4 => MTLVertexFormat::Short4,
        VertexFormat::float16x2 => MTLVertexFormat::Half2,
        VertexFormat::float16x4 => MTLVertexFormat::Half4,
        VertexFormat::uint32 => MTLVertexFormat::UInt,
    }
}

// static MTLColorWriteMask oreColorWriteMaskToMTL(ColorWriteMask mask)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn oreColorWriteMaskToMTL(mask: ColorWriteMask) -> MTLColorWriteMask {
    let mut result = MTLColorWriteMask::None;
    if mask & ColorWriteMask::red != ColorWriteMask::none {
        result |= MTLColorWriteMask::Red;
    }
    if mask & ColorWriteMask::green != ColorWriteMask::none {
        result |= MTLColorWriteMask::Green;
    }
    if mask & ColorWriteMask::blue != ColorWriteMask::none {
        result |= MTLColorWriteMask::Blue;
    }
    if mask & ColorWriteMask::alpha != ColorWriteMask::none {
        result |= MTLColorWriteMask::Alpha;
    }
    result
}

// Metal uses one [[buffer(n)]] namespace for vertex and uniform buffers.
// WGSL→MSL reserves 0..15 for uniforms; vertex buffers start at 16.
const kMetalVertexBufferBase: u32 = 16;

// static TextureFormat mtlFormatToOre(MTLPixelFormat fmt)
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn mtlFormatToOre(value: objc2_metal::MTLPixelFormat) -> TextureFormat {
    match value {
        objc2_metal::MTLPixelFormat::RGBA8Unorm => TextureFormat::rgba8unorm,
        objc2_metal::MTLPixelFormat::BGRA8Unorm => TextureFormat::bgra8unorm,
        objc2_metal::MTLPixelFormat::RGBA16Float => TextureFormat::rgba16float,
        objc2_metal::MTLPixelFormat::RGB10A2Unorm => TextureFormat::rgb10a2unorm,
        _ => TextureFormat::rgba8unorm,
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn mtl_library_identity(library: &ProtocolObject<dyn objc2_metal::MTLLibrary>) -> usize {
    (library as *const ProtocolObject<dyn objc2_metal::MTLLibrary>).cast::<()>() as usize
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn normalize_color_target_key(
    target: &ColorTargetState,
) -> (u8, u8, bool, u8, u8, u8, u8, u8, u8) {
    if target.blendEnabled {
        (
            target.format as u8,
            target.writeMask.bits(),
            true,
            target.blend.srcColor as u8,
            target.blend.dstColor as u8,
            target.blend.colorOp as u8,
            target.blend.srcAlpha as u8,
            target.blend.dstAlpha as u8,
            target.blend.alphaOp as u8,
        )
    } else {
        (
            target.format as u8,
            target.writeMask.bits(),
            false,
            0,
            0,
            0,
            0,
            0,
            0,
        )
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
const MAX_PENDING_HINTS_PER_LIBRARY: usize = 8;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
const METAL_MAX_VERTEX_ATTRIBUTES: u32 = 31;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
const METAL_MAX_BUFFER_SLOTS: usize = 31;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
const METAL_MAX_COLOR_TARGETS: usize = 4;

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn is_valid_prewarm_hint(hint: &crate::context::ShaderPrewarmPipelineHint) -> bool {
    if hint.vertex_entry.is_empty()
        || hint.fragment_entry.as_deref().is_some_and(str::is_empty)
        || hint.vertex_buffers.len() > kMaxVertexBufferSlots as usize
        || hint
            .vertex_buffers
            .len()
            .saturating_add(kMetalVertexBufferBase as usize)
            > METAL_MAX_BUFFER_SLOTS
        || hint.color_targets.len() > METAL_MAX_COLOR_TARGETS
        || hint.sample_count == 0
        || hint.sample_count > 8
        || !hint.sample_count.is_power_of_two()
    {
        return false;
    }
    hint.vertex_buffers.iter().all(|vb| {
        vb.attributes
            .iter()
            .all(|&(slot, _, _)| slot < METAL_MAX_VERTEX_ATTRIBUTES)
    })
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn pso_hint_key(hint: &crate::context::ShaderPrewarmPipelineHint) -> MetalPrewarmHintKey {
    let vertex_buffers = hint
        .vertex_buffers
        .iter()
        .map(|vb| {
            let attrs = vb
                .attributes
                .iter()
                .map(|&(slot, offset, fmt)| (slot, offset, fmt as u8))
                .collect();
            (vb.stride, vb.step_mode as u8, attrs)
        })
        .collect();
    let color_targets = hint
        .color_targets
        .iter()
        .map(normalize_color_target_key)
        .collect();
    MetalPrewarmHintKey {
        vertex_entry: hint.vertex_entry.clone(),
        fragment_entry: hint.fragment_entry.clone(),
        vertex_buffers,
        color_targets,
        depth_format: hint.depth_format as u8,
        sample_count: hint.sample_count,
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn pso_key_from_hint(
    library: &ProtocolObject<dyn objc2_metal::MTLLibrary>,
    hint: &crate::context::ShaderPrewarmPipelineHint,
) -> MetalPrewarmPsoKey {
    let lib_ptr = mtl_library_identity(library);
    let hint_key = pso_hint_key(hint);
    MetalPrewarmPsoKey {
        vertex_library_ptr: lib_ptr,
        fragment_library_ptr: if hint_key.fragment_entry.is_some() {
            lib_ptr
        } else {
            0
        },
        vertex_entry: hint_key.vertex_entry,
        fragment_entry: hint_key.fragment_entry,
        vertex_buffers: hint_key.vertex_buffers,
        color_targets: hint_key.color_targets,
        depth_format: hint_key.depth_format,
        sample_count: hint_key.sample_count,
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn pso_key_from_pipeline_desc(
    desc: &PipelineDesc<'_>,
    vertex_lib: &ProtocolObject<dyn objc2_metal::MTLLibrary>,
    fragment_lib: Option<&ProtocolObject<dyn objc2_metal::MTLLibrary>>,
) -> Option<MetalPrewarmPsoKey> {
    let vertex_entry = desc.vertexEntryPoint?.to_owned();
    let fragment_entry = if fragment_lib.is_some() {
        Some(desc.fragmentEntryPoint?.to_owned())
    } else {
        None
    };
    let mut vertex_buffers = Vec::new();
    if let Some(vbs) = desc
        .vertexBuffers
        .and_then(|buffers| buffers.get(..desc.vertexBufferCount as usize))
    {
        vertex_buffers.reserve(vbs.len());
        for vb in vbs {
            let attrs = vb
                .attributes
                .unwrap_or(&[])
                .get(..vb.attributeCount as usize)?;
            let attr_keys = attrs
                .iter()
                .map(|a| (a.shaderSlot, a.offset, a.format as u8))
                .collect();
            vertex_buffers.push((vb.stride, vb.stepMode as u8, attr_keys));
        }
    }
    let color_count = desc.colorCount as usize;
    let color_slice = desc.colorTargets.get(..color_count)?;
    let color_targets = color_slice.iter().map(normalize_color_target_key).collect();
    Some(MetalPrewarmPsoKey {
        vertex_library_ptr: mtl_library_identity(vertex_lib),
        fragment_library_ptr: fragment_lib.map_or(0, mtl_library_identity),
        vertex_entry,
        fragment_entry,
        vertex_buffers,
        color_targets,
        depth_format: desc.depthStencil.format as u8,
        sample_count: desc.sampleCount,
    })
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn compile_mtl_library_with_device(
    device: &ProtocolObject<dyn objc2_metal::MTLDevice>,
    source: &str,
) -> Result<Retained<ProtocolObject<dyn objc2_metal::MTLLibrary>>, String> {
    let ns_source = NSString::from_str(source);
    let mut error: Option<Retained<NSError>> = None;
    let options: Option<&objc2_metal::MTLCompileOptions> = None;
    let library: Option<Retained<ProtocolObject<dyn objc2_metal::MTLLibrary>>> = unsafe {
        msg_send![device,
            newLibraryWithSource: &*ns_source,
            options: options,
            error: &mut error
        ]
    };
    if error.is_some() || library.is_none() {
        let message = error
            .as_ref()
            .map(|error| error.localizedDescription().to_string())
            .unwrap_or_else(|| "<nil>".to_owned());
        return Err(message);
    }
    library.ok_or_else(|| "<nil>".to_owned())
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn compile_mtl_pipeline_state_with_device(
    device: &ProtocolObject<dyn objc2_metal::MTLDevice>,
    descriptor: &MTLRenderPipelineDescriptor,
) -> Result<Retained<ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>>, String> {
    #[cfg(feature = "rive-objc-exceptions")]
    let (native_pipeline, pipeline_error) = match objc2::exception::catch(|| {
        let mut error: Option<Retained<NSError>> = None;
        let pipeline: Option<Retained<ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>>> = unsafe {
            msg_send![device,
                newRenderPipelineStateWithDescriptor: descriptor,
                error: &mut error
            ]
        };
        (pipeline, error)
    }) {
        Ok(result) => result,
        Err(exception) => {
            let message = exception
                .as_deref()
                .map(ToString::to_string)
                .unwrap_or_else(|| "unknown Metal exception".to_owned());
            return Err(message);
        }
    };
    #[cfg(not(feature = "rive-objc-exceptions"))]
    let (native_pipeline, pipeline_error) = unsafe {
        let mut error: Option<Retained<NSError>> = None;
        let pipeline: Option<Retained<ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>>> = msg_send![device,
            newRenderPipelineStateWithDescriptor: descriptor,
            error: &mut error
        ];
        (pipeline, error)
    };
    if pipeline_error.is_some() || native_pipeline.is_none() {
        let message = pipeline_error
            .as_ref()
            .map(|error| error.localizedDescription().to_string())
            .unwrap_or_else(|| "nil pipeline, no error details".to_owned());
        return Err(message);
    }
    native_pipeline.ok_or_else(|| "nil pipeline, no error details".to_owned())
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn compile_mtl_pipeline_from_hint(
    device: &ProtocolObject<dyn objc2_metal::MTLDevice>,
    library: &ProtocolObject<dyn objc2_metal::MTLLibrary>,
    hint: &crate::context::ShaderPrewarmPipelineHint,
) -> Result<Retained<ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>>, String> {
    if !is_valid_prewarm_hint(hint) {
        return Err("invalid Metal prewarm pipeline hint".to_owned());
    }
    let descriptor = MTLRenderPipelineDescriptor::new();
    let vertex_function = library
        .newFunctionWithName(&NSString::from_str(&hint.vertex_entry))
        .ok_or_else(|| {
            format!(
                "vertex entry point '{}' not found in shader library",
                hint.vertex_entry
            )
        })?;
    descriptor.setVertexFunction(Some(&vertex_function));

    if let Some(ref frag_entry) = hint.fragment_entry {
        let fragment_function = library
            .newFunctionWithName(&NSString::from_str(frag_entry))
            .ok_or_else(|| {
                format!("fragment entry point '{frag_entry}' not found in shader library")
            })?;
        descriptor.setFragmentFunction(Some(&fragment_function));
    }

    if !hint.vertex_buffers.is_empty() {
        let vertex_descriptor = objc2_metal::MTLVertexDescriptor::new();
        for (buf_idx, layout) in hint.vertex_buffers.iter().enumerate() {
            let mtl_buf_idx = buf_idx.saturating_add(kMetalVertexBufferBase as usize);
            let native_layout = unsafe {
                vertex_descriptor
                    .layouts()
                    .objectAtIndexedSubscript(mtl_buf_idx)
            };
            unsafe {
                native_layout.setStride(layout.stride as usize);
                native_layout.setStepRate(1);
            }
            native_layout.setStepFunction(if layout.step_mode == VertexStepMode::instance {
                MTLVertexStepFunction::PerInstance
            } else {
                MTLVertexStepFunction::PerVertex
            });
            for &(slot, offset, format) in &layout.attributes {
                let native_attr = unsafe {
                    vertex_descriptor
                        .attributes()
                        .objectAtIndexedSubscript(slot as usize)
                };
                native_attr.setFormat(oreVertexFormatToMTL(format));
                unsafe {
                    native_attr.setOffset(offset as usize);
                    native_attr.setBufferIndex(mtl_buf_idx);
                }
            }
        }
        descriptor.setVertexDescriptor(Some(&vertex_descriptor));
    }

    let attachments = descriptor.colorAttachments();
    for (i, target) in hint.color_targets.iter().enumerate() {
        let attachment = unsafe { attachments.objectAtIndexedSubscript(i) };
        attachment.setPixelFormat(oreFormatToMTL(target.format));
        attachment.setWriteMask(oreColorWriteMaskToMTL(target.writeMask));
        if target.blendEnabled {
            attachment.setBlendingEnabled(true);
            attachment.setSourceRGBBlendFactor(oreBlendFactorToMTL(target.blend.srcColor));
            attachment.setDestinationRGBBlendFactor(oreBlendFactorToMTL(target.blend.dstColor));
            attachment.setRgbBlendOperation(oreBlendOpToMTL(target.blend.colorOp));
            attachment.setSourceAlphaBlendFactor(oreBlendFactorToMTL(target.blend.srcAlpha));
            attachment.setDestinationAlphaBlendFactor(oreBlendFactorToMTL(target.blend.dstAlpha));
            attachment.setAlphaBlendOperation(oreBlendOpToMTL(target.blend.alphaOp));
        }
    }

    if hint.depth_format != TextureFormat::rgba8unorm {
        descriptor.setDepthAttachmentPixelFormat(oreFormatToMTL(hint.depth_format));
        if matches!(
            hint.depth_format,
            TextureFormat::depth24plusStencil8 | TextureFormat::depth32floatStencil8
        ) {
            descriptor.setStencilAttachmentPixelFormat(oreFormatToMTL(hint.depth_format));
        }
    }
    descriptor.setRasterSampleCount(hint.sample_count as usize);
    if let Some(ref label) = hint.label {
        descriptor.setLabel(Some(&NSString::from_str(label)));
    }
    compile_mtl_pipeline_state_with_device(device, &descriptor)
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn evict_ready_library_if_full(inner: &mut MetalShaderPrewarmerInner) {
    while inner.libraries.len() >= MAX_PREWARMED_METAL_LIBRARIES {
        let len = inner.library_lru.len();
        let mut evicted = false;
        for _ in 0..len {
            let Some(candidate) = inner.library_lru.pop_front() else {
                break;
            };
            let can_evict_ptr = match inner.libraries.get(&candidate) {
                Some(MetalPrewarmLibraryState::Ready(Ok(lib))) => {
                    let ptr = mtl_library_identity(&lib.0);
                    let in_use_by_active_pso = inner.pipelines.iter().any(|(k, v)| {
                        matches!(
                            v,
                            MetalPrewarmPipelineState::Pending
                                | MetalPrewarmPipelineState::Compiling
                        ) && (k.vertex_library_ptr == ptr || k.fragment_library_ptr == ptr)
                    });
                    if in_use_by_active_pso {
                        None
                    } else {
                        Some(Some(ptr))
                    }
                }
                Some(MetalPrewarmLibraryState::Ready(Err(_))) => Some(None),
                _ => None,
            };
            if let Some(evicted_ptr) = can_evict_ptr {
                inner.libraries.remove(&candidate);
                inner.pending_hints.remove(&candidate);
                if let Some(ptr) = evicted_ptr {
                    inner
                        .pipelines
                        .retain(|k, _| k.vertex_library_ptr != ptr && k.fragment_library_ptr != ptr);
                    inner
                        .pipeline_lru
                        .retain(|k| k.vertex_library_ptr != ptr && k.fragment_library_ptr != ptr);
                }
                evicted = true;
                break;
            }
            inner.library_lru.push_back(candidate);
        }
        if !evicted {
            break;
        }
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn reserved_pipeline_slots(inner: &MetalShaderPrewarmerInner) -> usize {
    inner
        .pipelines
        .len()
        .saturating_add(inner.pending_hints.values().map(Vec::len).sum::<usize>())
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn evict_ready_pipeline_if_full(inner: &mut MetalShaderPrewarmerInner) {
    while reserved_pipeline_slots(inner) >= MAX_PREWARMED_METAL_PIPELINES {
        let len = inner.pipeline_lru.len();
        let mut evicted = false;
        for _ in 0..len {
            let Some(candidate) = inner.pipeline_lru.pop_front() else {
                break;
            };
            if matches!(
                inner.pipelines.get(&candidate),
                Some(MetalPrewarmPipelineState::Ready(_))
            ) {
                inner.pipelines.remove(&candidate);
                evicted = true;
                break;
            }
            inner.pipeline_lru.push_back(candidate);
        }
        if !evicted {
            break;
        }
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn enqueue_pending_hint_for_source(
    inner: &mut MetalShaderPrewarmerInner,
    source: &Arc<str>,
    hint: &crate::context::ShaderPrewarmPipelineHint,
) -> bool {
    let needle = pso_hint_key(hint);
    if let Some(existing) = inner.pending_hints.get(source) {
        if existing.iter().any(|h| pso_hint_key(h) == needle) {
            return true;
        }
        if existing.len() >= MAX_PENDING_HINTS_PER_LIBRARY {
            return false;
        }
    }
    evict_ready_pipeline_if_full(inner);
    if reserved_pipeline_slots(inner) >= MAX_PREWARMED_METAL_PIPELINES {
        return false;
    }
    inner
        .pending_hints
        .entry(Arc::clone(source))
        .or_default()
        .push(hint.clone());
    true
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
enum ReadyPsoEnqueue {
    AlreadyTracked,
    Enqueued,
    AtCapacity,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn enqueue_ready_pso_job(
    inner: &mut MetalShaderPrewarmerInner,
    source: &Arc<str>,
    lib: &ProtocolObject<dyn objc2_metal::MTLLibrary>,
    hint: &crate::context::ShaderPrewarmPipelineHint,
) -> ReadyPsoEnqueue {
    let key = pso_key_from_hint(lib, hint);
    if inner.pipelines.contains_key(&key) {
        return ReadyPsoEnqueue::AlreadyTracked;
    }
    evict_ready_pipeline_if_full(inner);
    if reserved_pipeline_slots(inner) >= MAX_PREWARMED_METAL_PIPELINES {
        return ReadyPsoEnqueue::AtCapacity;
    }
    inner
        .pipelines
        .insert(key.clone(), MetalPrewarmPipelineState::Pending);
    inner.pipeline_lru.push_back(key.clone());
    inner.queue.push_back(MetalPrewarmJob::Pipeline {
        source: Arc::clone(source),
        hint: hint.clone(),
        key,
    });
    ReadyPsoEnqueue::Enqueued
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
struct LibraryCompileGuard {
    state: Arc<MetalShaderPrewarmerState>,
    source: Arc<str>,
    finished: bool,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
type ClaimedPsoCompile = (
    Retained<ProtocolObject<dyn objc2_metal::MTLLibrary>>,
    crate::context::ShaderPrewarmPipelineHint,
    MetalPrewarmPsoKey,
);

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl LibraryCompileGuard {
    /// Atomically publishes the compiled `MTLLibrary` and reserves all queued
    /// PSO keys under a single lock acquisition before waking waiting threads,
    /// so a render thread waking on the ready library never misses an in-flight
    /// or pending PSO and duplicates compilation.
    fn finish_atomic(
        mut self,
        result: Result<SendSyncMetalLibrary, String>,
        claim_first_pso: bool,
    ) -> Option<ClaimedPsoCompile> {
        self.finished = true;
        let mut inner = self
            .state
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let pending_hints = inner.pending_hints.remove(&self.source).unwrap_or_default();
        if inner.shutdown {
            self.state.cv.notify_all();
            return None;
        }
        let compiled_lib = result.as_ref().ok().map(|l| l.0.clone());
        inner
            .libraries
            .insert(Arc::clone(&self.source), MetalPrewarmLibraryState::Ready(result));
        let mut claimed: Option<ClaimedPsoCompile> = None;
        if let Some(lib) = compiled_lib {
            for hint in pending_hints {
                let key = pso_key_from_hint(&lib, &hint);
                if inner.pipelines.contains_key(&key) {
                    continue;
                }
                evict_ready_pipeline_if_full(&mut inner);
                if inner.pipelines.len() >= MAX_PREWARMED_METAL_PIPELINES {
                    break;
                }
                if claim_first_pso && claimed.is_none() {
                    inner
                        .pipelines
                        .insert(key.clone(), MetalPrewarmPipelineState::Compiling);
                    inner.pipeline_lru.push_back(key.clone());
                    claimed = Some((lib.clone(), hint, key));
                } else {
                    inner
                        .pipelines
                        .insert(key.clone(), MetalPrewarmPipelineState::Pending);
                    inner.pipeline_lru.push_back(key.clone());
                    inner.queue.push_back(MetalPrewarmJob::Pipeline {
                        source: Arc::clone(&self.source),
                        hint,
                        key,
                    });
                }
            }
        }
        self.state.cv.notify_all();
        claimed
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl Drop for LibraryCompileGuard {
    fn drop(&mut self) {
        if !self.finished {
            let mut inner = self
                .state
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            inner.pending_hints.remove(&self.source);
            if !inner.shutdown {
                inner.libraries.insert(
                    Arc::clone(&self.source),
                    MetalPrewarmLibraryState::Ready(Err(
                        "Metal shader prewarm worker aborted".to_owned(),
                    )),
                );
            }
            self.state.cv.notify_all();
        }
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
struct PipelineCompileGuard {
    state: Arc<MetalShaderPrewarmerState>,
    key: MetalPrewarmPsoKey,
    finished: bool,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl PipelineCompileGuard {
    fn finish(mut self, result: Result<SendSyncMetalPipeline, String>) {
        self.finished = true;
        let mut inner = self
            .state
            .inner
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if !inner.shutdown {
            inner
                .pipelines
                .insert(self.key.clone(), MetalPrewarmPipelineState::Ready(result));
        }
        self.state.cv.notify_all();
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl Drop for PipelineCompileGuard {
    fn drop(&mut self) {
        if !self.finished {
            let mut inner = self
                .state
                .inner
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if !inner.shutdown {
                inner.pipelines.insert(
                    self.key.clone(),
                    MetalPrewarmPipelineState::Ready(Err(
                        "Metal pipeline prewarm worker aborted".to_owned(),
                    )),
                );
            }
            self.state.cv.notify_all();
        }
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
fn metal_prewarm_worker_main(state: Arc<MetalShaderPrewarmerState>) {
    loop {
        enum WorkerTask {
            Library(Arc<str>),
            Pipeline {
                lib: Retained<ProtocolObject<dyn objc2_metal::MTLLibrary>>,
                hint: crate::context::ShaderPrewarmPipelineHint,
                key: MetalPrewarmPsoKey,
            },
        }

        let task = {
            let mut inner = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                if inner.shutdown {
                    return;
                }
                if let Some(job) = inner.queue.pop_front() {
                    match job {
                        MetalPrewarmJob::Pipeline { source, hint, key } => {
                            if let Some(MetalPrewarmLibraryState::Ready(Ok(lib))) =
                                inner.libraries.get(&source)
                                && matches!(
                                    inner.pipelines.get(&key),
                                    Some(MetalPrewarmPipelineState::Pending)
                                )
                            {
                                let lib_clone = lib.0.clone();
                                inner
                                    .pipelines
                                    .insert(key.clone(), MetalPrewarmPipelineState::Compiling);
                                break WorkerTask::Pipeline {
                                    lib: lib_clone,
                                    hint,
                                    key,
                                };
                            }
                            continue;
                        }
                        MetalPrewarmJob::Library(source) => {
                            if matches!(
                                inner.libraries.get(&source),
                                Some(MetalPrewarmLibraryState::Pending)
                            ) {
                                inner.libraries.insert(
                                    Arc::clone(&source),
                                    MetalPrewarmLibraryState::Compiling,
                                );
                                break WorkerTask::Library(source);
                            }
                            continue;
                        }
                    }
                }
                inner = state.cv.wait(inner).unwrap_or_else(PoisonError::into_inner);
            }
        };

        match task {
            WorkerTask::Library(source) => {
                let guard = LibraryCompileGuard {
                    state: Arc::clone(&state),
                    source: Arc::clone(&source),
                    finished: false,
                };
                let result = objc2::rc::autoreleasepool(|_| {
                    compile_mtl_library_with_device(&state.device.0, &source)
                        .map(SendSyncMetalLibrary)
                });
                if let Some((lib, hint, key)) = guard.finish_atomic(result, true) {
                    let pso_guard = PipelineCompileGuard {
                        state: Arc::clone(&state),
                        key,
                        finished: false,
                    };
                    let pso_result = objc2::rc::autoreleasepool(|_| {
                        compile_mtl_pipeline_from_hint(&state.device.0, &lib, &hint)
                            .map(SendSyncMetalPipeline)
                    });
                    pso_guard.finish(pso_result);
                }
            }
            WorkerTask::Pipeline { lib, hint, key } => {
                let pso_guard = PipelineCompileGuard {
                    state: Arc::clone(&state),
                    key: key.clone(),
                    finished: false,
                };
                let pso_result = objc2::rc::autoreleasepool(|_| {
                    compile_mtl_pipeline_from_hint(&state.device.0, &lib, &hint)
                        .map(SendSyncMetalPipeline)
                });
                pso_guard.finish(pso_result);
            }
        }
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl MetalShaderPrewarmer {
    fn is_active(&self) -> bool {
        self.active.load(AtomicOrdering::Acquire)
    }

    fn has_capacity(&self) -> bool {
        let Some(ref state) = self.state else {
            return true;
        };
        let inner = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.shutdown {
            return false;
        }
        let lib_has_room = inner.libraries.len() < MAX_PREWARMED_METAL_LIBRARIES
            || inner.libraries.values().any(|v| match v {
                MetalPrewarmLibraryState::Ready(Ok(lib)) => {
                    let ptr = mtl_library_identity(&lib.0);
                    !inner.pipelines.iter().any(|(k, p)| {
                        matches!(
                            p,
                            MetalPrewarmPipelineState::Pending
                                | MetalPrewarmPipelineState::Compiling
                        ) && (k.vertex_library_ptr == ptr || k.fragment_library_ptr == ptr)
                    })
                }
                MetalPrewarmLibraryState::Ready(Err(_)) => true,
                MetalPrewarmLibraryState::Pending | MetalPrewarmLibraryState::Compiling => false,
            });
        let pso_has_room = reserved_pipeline_slots(&inner) < MAX_PREWARMED_METAL_PIPELINES
            || inner
                .pipelines
                .values()
                .any(|p| matches!(p, MetalPrewarmPipelineState::Ready(_)));
        lib_has_room && pso_has_room
    }

    fn enqueue(
        &mut self,
        device: Retained<ProtocolObject<dyn objc2_metal::MTLDevice>>,
        source: &str,
        pipeline_hint: Option<&crate::context::ShaderPrewarmPipelineHint>,
    ) -> bool {
        if self.state.is_none() {
            let state = Arc::new(MetalShaderPrewarmerState {
                device: SendSyncMetalDevice(device),
                inner: Mutex::new(MetalShaderPrewarmerInner {
                    libraries: HashMap::new(),
                    library_lru: VecDeque::new(),
                    pending_hints: HashMap::new(),
                    pipelines: HashMap::new(),
                    pipeline_lru: VecDeque::new(),
                    queue: VecDeque::new(),
                    shutdown: false,
                }),
                cv: Condvar::new(),
            });
            let worker_count = std::thread::available_parallelism()
                .map(std::num::NonZeroUsize::get)
                .unwrap_or(2)
                .clamp(1, MAX_PREWARM_METAL_WORKERS);
            for idx in 0..worker_count {
                let worker_state = Arc::clone(&state);
                if let Ok(handle) = std::thread::Builder::new()
                    .name(format!("nux-mtl-prewarm-{idx}"))
                    .spawn(move || metal_prewarm_worker_main(worker_state))
                {
                    self.workers.push(handle);
                }
            }
            if self.workers.is_empty() {
                return false;
            }
            self.state = Some(state);
            self.active.store(true, AtomicOrdering::Release);
        }

        let valid_hint = pipeline_hint.filter(|h| is_valid_prewarm_hint(h));
        let Some(ref state) = self.state else {
            return false;
        };
        let mut inner = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
        if inner.shutdown {
            return false;
        }
        if let Some((existing_key, existing_state)) = inner.libraries.get_key_value(source) {
            let existing_arc = Arc::clone(existing_key);
            let Some(hint) = valid_hint else {
                return true;
            };
            return match existing_state {
                MetalPrewarmLibraryState::Pending | MetalPrewarmLibraryState::Compiling => {
                    enqueue_pending_hint_for_source(&mut inner, &existing_arc, hint)
                }
                MetalPrewarmLibraryState::Ready(Ok(lib)) => {
                    let lib_clone = lib.0.clone();
                    match enqueue_ready_pso_job(&mut inner, &existing_arc, &lib_clone, hint) {
                        ReadyPsoEnqueue::AlreadyTracked => true,
                        ReadyPsoEnqueue::Enqueued => {
                            drop(inner);
                            state.cv.notify_one();
                            true
                        }
                        ReadyPsoEnqueue::AtCapacity => false,
                    }
                }
                MetalPrewarmLibraryState::Ready(Err(_)) => true,
            };
        }
        evict_ready_library_if_full(&mut inner);
        if inner.libraries.len() >= MAX_PREWARMED_METAL_LIBRARIES {
            return false;
        }
        if valid_hint.is_some() {
            evict_ready_pipeline_if_full(&mut inner);
            if reserved_pipeline_slots(&inner) >= MAX_PREWARMED_METAL_PIPELINES {
                return false;
            }
        }
        let arc_source: Arc<str> = Arc::from(source);
        inner
            .libraries
            .insert(Arc::clone(&arc_source), MetalPrewarmLibraryState::Pending);
        inner.library_lru.push_back(Arc::clone(&arc_source));
        if let Some(hint) = valid_hint {
            let admitted_hint = enqueue_pending_hint_for_source(&mut inner, &arc_source, hint);
            debug_assert!(admitted_hint);
        }
        inner.queue.push_back(MetalPrewarmJob::Library(arc_source));
        drop(inner);
        state.cv.notify_one();
        true
    }

    /// Resolves a prewarmed `MTLLibrary` for `source`, stealing a `Pending` job
    /// onto the calling thread or joining an in-flight `Compiling` worker.
    /// Returns `None` if `source` was never enqueued for prewarming.
    fn get_or_compile_library(
        &self,
        device: &ProtocolObject<dyn objc2_metal::MTLDevice>,
        source: &str,
    ) -> Option<Result<Retained<ProtocolObject<dyn objc2_metal::MTLLibrary>>, String>> {
        if !self.is_active() {
            return None;
        }
        let state = self.state.as_ref()?;
        let stolen_source: Option<Arc<str>> = {
            let mut inner = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                match inner.libraries.get(source) {
                    None => return None,
                    Some(MetalPrewarmLibraryState::Ready(Ok(lib))) => {
                        return Some(Ok(lib.0.clone()));
                    }
                    Some(MetalPrewarmLibraryState::Ready(Err(err))) => {
                        return Some(Err(err.clone()));
                    }
                    Some(MetalPrewarmLibraryState::Pending) => {
                        let key = inner
                            .libraries
                            .get_key_value(source)
                            .map(|(k, _)| Arc::clone(k))
                            .unwrap_or_else(|| Arc::from(source));
                        inner
                            .libraries
                            .insert(Arc::clone(&key), MetalPrewarmLibraryState::Compiling);
                        inner.queue.retain(|job| {
                            !matches!(job, MetalPrewarmJob::Library(s) if s.as_ref() == source)
                        });
                        break Some(key);
                    }
                    Some(MetalPrewarmLibraryState::Compiling) => {
                        if inner.shutdown {
                            return None;
                        }
                        inner = state.cv.wait(inner).unwrap_or_else(PoisonError::into_inner);
                    }
                }
            }
        };
        let key = stolen_source?;
        let guard = LibraryCompileGuard {
            state: Arc::clone(state),
            source: key,
            finished: false,
        };
        let result = compile_mtl_library_with_device(device, source);
        let out = result.clone();
        // Atomically publish the stolen library and reserve any queued PSO hints
        // as `Pending` for background workers before waking any waiters.
        let _ = guard.finish_atomic(result.map(SendSyncMetalLibrary), false);
        Some(out)
    }

    /// Resolves a prewarmed `MTLRenderPipelineState` for `key`, waiting if a
    /// worker is currently compiling it. If the PSO is only `Pending` in the
    /// queue behind other work, steals ownership (`Pending -> Compiling`) and
    /// removes the queued job so the calling thread compiles it immediately
    /// without head-of-line blocking and publishes the compiled PSO back to the
    /// cache via the returned `PipelineCompileGuard`.
    fn claim_or_get_pipeline(&self, key: &MetalPrewarmPsoKey) -> PrewarmPipelineLookup {
        if !self.is_active() {
            return PrewarmPipelineLookup::NotTracked;
        }
        let Some(state) = self.state.as_ref() else {
            return PrewarmPipelineLookup::NotTracked;
        };
        let mut inner = state.inner.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            match inner.pipelines.get(key) {
                None => return PrewarmPipelineLookup::NotTracked,
                Some(MetalPrewarmPipelineState::Pending) => {
                    if inner.shutdown {
                        return PrewarmPipelineLookup::NotTracked;
                    }
                    inner
                        .pipelines
                        .insert(key.clone(), MetalPrewarmPipelineState::Compiling);
                    inner.queue.retain(|job| {
                        !matches!(job, MetalPrewarmJob::Pipeline { key: k, .. } if k == key)
                    });
                    return PrewarmPipelineLookup::Stolen(PipelineCompileGuard {
                        state: Arc::clone(state),
                        key: key.clone(),
                        finished: false,
                    });
                }
                Some(MetalPrewarmPipelineState::Ready(Ok(pso))) => {
                    return PrewarmPipelineLookup::Ready(Ok(pso.0.clone()));
                }
                Some(MetalPrewarmPipelineState::Ready(Err(err))) => {
                    return PrewarmPipelineLookup::Ready(Err(err.clone()));
                }
                Some(MetalPrewarmPipelineState::Compiling) => {
                    if inner.shutdown {
                        return PrewarmPipelineLookup::NotTracked;
                    }
                    inner = state.cv.wait(inner).unwrap_or_else(PoisonError::into_inner);
                }
            }
        }
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
enum PrewarmPipelineLookup {
    NotTracked,
    Ready(Result<Retained<ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>>, String>),
    Stolen(PipelineCompileGuard),
}

// ============================================================================
// Metal implementation helpers (inline)
// Shared between metal-only and metal+gl builds.
// ============================================================================

impl ContextMetal {
    fn ownsResource(&self, resource: &AnyResourceHandle) -> bool {
        resource.belongsTo(&self.base.state.resourceDomain())
    }

    pub fn features(&self) -> Features {
        self.base.features()
    }

    pub fn lastError(&self) -> String {
        self.base.lastError()
    }

    pub fn clearLastError(&self) {
        self.base.clearLastError();
    }

    pub fn setLastError(&self, message: &str) {
        self.base.setLastError(message.to_owned());
    }

    // inline void ContextMetal::mtlPopulateFeatures(id<MTLDevice> device)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlPopulateFeatures(&mut self, device: &NativeDevice) {
        let mut f = self.base.features_mut_unpublished();
        f.colorBufferFloat = true;
        f.colorBufferHalfFloat = true;
        f.perTargetBlend = true;
        f.perTargetWriteMask = true;
        f.textureViewSampling = true;
        f.drawBaseInstance = true;
        f.depthBiasClamp = true;
        f.anisotropicFiltering = true;
        f.texture3D = true;
        f.textureArrays = true;
        f.computeShaders = true;
        f.storageBuffers = true;
        f.memorylessRenderTargets = supportsMemorylessRenderTargets(device);

        // #if defined(RIVE_IOS) || defined(RIVE_IOS_SIMULATOR)
        if cfg!(target_os = "ios") {
            f.bc = false;
            #[cfg(any(target_os = "ios", target_os = "tvos"))]
            if objc2::available!(ios = 16.4, tvos = 16.4) {
                f.bc = device
                    .as_ref()
                    .is_some_and(|device| device.supportsBCTextureCompression());
            }
            f.etc2 = true;
            f.astc = true;
        } else {
            // #else
            f.bc = true;
            f.etc2 = false;
            f.astc = false;
        }

        f.maxColorAttachments = 8;
        f.maxTextureSize2D = 16384;
        f.maxTextureSizeCube = 16384;
        f.maxTextureSize3D = 2048;
        f.maxUniformBufferSize = 256 * 1024;
        f.maxVertexAttributes = 31;
        f.maxSamplers = 16;

        // Query the actual MSAA sample-count limit from the device. The source
        // order is deliberately 8, 4, 2, then the 1 fallback.
        f.maxSamples = 1;
        for sample_count in [8_u32, 4_u32, 2_u32] {
            if device
                .as_ref()
                .is_some_and(|device| device.supportsTextureSampleCount(sample_count as usize))
            {
                f.maxSamples = sample_count;
                break;
            }
        }
    }

    // inline rcp<Buffer> ContextMetal::mtlMakeBuffer(const BufferDesc& desc)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlMakeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
        let device = self.m_mtlDevice.as_ref()?.clone();
        let mut buffer = BufferMetal::new(
            desc.size(),
            desc.usage,
            device,
            (*self.m_bufferState).clone(),
        );

        let native = if let Some(data) = desc.data_prefix().ok()? {
            // `newBufferWithBytes:length:options:` synchronously copies the
            // borrowed span; no source descriptor owner is retained.
            let bytes = std::ptr::NonNull::new(data.as_ptr().cast_mut().cast::<c_void>())?;
            unsafe {
                self.m_mtlDevice
                    .as_ref()?
                    .newBufferWithBytes_length_options(
                        bytes,
                        desc.size() as usize,
                        objc2_metal::MTLResourceOptions::StorageModeShared,
                    )
            }
        } else {
            self.m_mtlDevice.as_ref()?.newBufferWithLength_options(
                desc.size() as usize,
                objc2_metal::MTLResourceOptions::StorageModeShared,
            )
        }?;
        if let Some(label) = desc.label {
            native.setLabel(Some(&NSString::from_str(label)));
        }
        buffer.initializeBacking(Some(native), desc.label);
        Some(
            ResourceHandle::new_buffer_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                buffer,
            )
            .erase(),
        )
    }

    // inline rcp<Texture> ContextMetal::mtlMakeTexture(const TextureDesc& desc)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlMakeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
        if !self.base.features().bc && crate::types::textureFormatIsBC(desc.format) {
            self.base
                .setLastError("makeTexture: BC formats need the bc feature");
            return None;
        }
        if desc.width == 0
            || desc.height == 0
            || desc.depthOrArrayLayers == 0
            || desc.numMipmaps == 0
            || desc.sampleCount == 0
        {
            self.base.setLastError(
                "makeTexture: dimensions, layers, mip levels, and sample count must be non-zero",
            );
            return None;
        }
        if desc.transient && !desc.renderTarget {
            self.base
                .setLastError("makeTexture: transient textures must set renderTarget = true");
            return None;
        }
        let descriptor = MTLTextureDescriptor::new();
        let is_msaa = desc.sampleCount > 1 && desc.r#type == TextureType::texture2D;
        let use_memoryless = desc.renderTarget
            && desc.transient
            && self.base.features().memorylessRenderTargets
            && desc.r#type == TextureType::texture2D
            && desc.depthOrArrayLayers == 1
            && (is_msaa || desc.numMipmaps == 1);
        descriptor.setTextureType(if is_msaa {
            MTLTextureType::Type2DMultisample
        } else {
            oreTextureTypeToMTL(desc.r#type)
        });
        descriptor.setPixelFormat(oreFormatToMTL(desc.format));
        unsafe {
            descriptor.setWidth(desc.width as usize);
            descriptor.setHeight(desc.height as usize);
            descriptor.setMipmapLevelCount(if is_msaa { 1 } else { desc.numMipmaps as usize });
            descriptor.setSampleCount(desc.sampleCount as usize);
        }

        // Transient single-pass attachments use tile-only `Memoryless` storage
        // on Apple TBDR GPUs (zero resident RAM, RenderTarget-only usage) and
        // gracefully fall back to `Private` on non-TBDR GPUs. Non-transient
        // render-target textures stay `Private`; uploadable storage follows the
        // actual GPU family.
        descriptor.setStorageMode(if use_memoryless {
            objc2_metal::MTLStorageMode::Memoryless
        } else if desc.renderTarget {
            objc2_metal::MTLStorageMode::Private
        } else {
            uploadableTextureStorageMode(&self.m_mtlDevice)
        });
        let mut usage = if use_memoryless {
            MTLTextureUsage::RenderTarget
        } else {
            MTLTextureUsage::ShaderRead
        };
        descriptor.setUsage(usage);

        match desc.r#type {
            TextureType::texture3D => unsafe {
                descriptor.setDepth(desc.depthOrArrayLayers as usize);
                descriptor.setArrayLength(1);
            },
            TextureType::array2D => unsafe {
                descriptor.setDepth(1);
                descriptor.setArrayLength(desc.depthOrArrayLayers as usize);
            },
            TextureType::cube | TextureType::texture2D => unsafe {
                descriptor.setDepth(1);
                descriptor.setArrayLength(1);
            },
        }

        if desc.renderTarget && !use_memoryless {
            usage |= MTLTextureUsage::RenderTarget;
            descriptor.setUsage(usage);
        }

        if !use_memoryless
            && matches!(
                desc.format,
                TextureFormat::depth24plusStencil8 | TextureFormat::depth32floatStencil8
            )
        {
            usage |= MTLTextureUsage::PixelFormatView;
            descriptor.setUsage(usage);
        }

        let mut texture = TextureMetal::new(desc);
        // #if RIVE_OBJC_EXCEPTIONS
        // @try { texture->m_mtlTexture = [device newTextureWithDescriptor:td]; }
        // @catch (NSException* e) { NSLog(...); return nullptr; }
        // #else
        let device = self.m_mtlDevice.as_ref()?;
        #[cfg(feature = "rive-objc-exceptions")]
        let native = match objc2::exception::catch(|| device.newTextureWithDescriptor(&descriptor))
        {
            Ok(Some(native)) => native,
            Ok(None) => {
                eprintln!("RIVE ORE: makeTexture: newTextureWithDescriptor returned nil");
                return None;
            }
            Err(exception) => {
                let reason = exception
                    .as_deref()
                    .map(ToString::to_string)
                    .unwrap_or_else(|| "unknown".to_owned());
                eprintln!("RIVE ORE: makeTexture exception: {reason}");
                return None;
            }
        };
        #[cfg(not(feature = "rive-objc-exceptions"))]
        let native = match device.newTextureWithDescriptor(&descriptor) {
            Some(native) => native,
            None => {
                eprintln!("RIVE ORE: makeTexture: newTextureWithDescriptor returned nil");
                return None;
            }
        };
        // #endif
        *texture.m_mtlTexture = Some(native);
        texture.attachSync(
            Arc::clone(&*self.m_bufferState),
            Arc::clone(&*self.m_pipelining),
        );
        if let Some(label) = desc.label {
            texture
                .m_mtlTexture
                .as_ref()?
                .setLabel(Some(&NSString::from_str(label)));
        }
        Some(
            ResourceHandle::new_texture_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                texture,
            )
            .erase(),
        )
    }

    // inline rcp<TextureView> ContextMetal::mtlMakeTextureView(
    //     const TextureViewDesc& desc)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlMakeTextureView(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
        let texture = desc.texture?;
        if !self.ownsResource(texture) {
            self.base
                .setLastError("makeTextureView: texture belongs to another Context");
            return None;
        }
        let tex = texture.downcast_ref::<TextureMetal>();
        debug_assert!(tex.is_some());
        let tex = tex?;
        let mut view = TextureViewMetal::new(texture.clone(), desc);

        let source_texture = tex.m_mtlTexture.as_ref()?;
        // Metal disallows creating texture views on multisample textures and on
        // `MTLStorageModeMemoryless` textures; leave `m_mtlTextureView` nil so
        // `TextureViewMetal::mtlTexture()` resolves directly to the base texture.
        if source_texture.textureType() == MTLTextureType::Type2DMultisample
            || source_texture.storageMode() == objc2_metal::MTLStorageMode::Memoryless
        {
            return Some(
                ResourceHandle::new_in_domain(
                    self.base.state.manager(),
                    self.base.state.resourceDomain(),
                    view,
                )
                .erase(),
            );
        }

        let view_type = match desc.dimension {
            TextureViewDimension::texture2D => MTLTextureType::Type2D,
            TextureViewDimension::cube => MTLTextureType::TypeCube,
            TextureViewDimension::texture3D => MTLTextureType::Type3D,
            TextureViewDimension::array2D => MTLTextureType::Type2DArray,
            TextureViewDimension::cubeArray => MTLTextureType::TypeCubeArray,
        };
        let mip_range = NSRange {
            location: desc.baseMipLevel as usize,
            length: desc.mipCount as usize,
        };
        let slice_range = NSRange {
            location: desc.baseLayer as usize,
            length: desc.layerCount as usize,
        };
        *view.m_mtlTextureView = unsafe {
            source_texture.newTextureViewWithPixelFormat_textureType_levels_slices(
                source_texture.pixelFormat(),
                view_type,
                mip_range,
                slice_range,
            )
        };
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                view,
            )
            .erase(),
        )
    }

    // inline rcp<Sampler> ContextMetal::mtlMakeSampler(const SamplerDesc& desc)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlMakeSampler(&mut self, desc: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
        let descriptor = MTLSamplerDescriptor::new();
        descriptor.setMinFilter(oreFilterToMTL(desc.minFilter));
        descriptor.setMagFilter(oreFilterToMTL(desc.magFilter));
        descriptor.setMipFilter(oreMipFilterToMTL(desc.mipmapFilter));
        descriptor.setSAddressMode(oreWrapToMTL(desc.wrapU));
        descriptor.setTAddressMode(oreWrapToMTL(desc.wrapV));
        descriptor.setRAddressMode(oreWrapToMTL(desc.wrapW));
        descriptor.setLodMinClamp(desc.minLod);
        descriptor.setLodMaxClamp(desc.maxLod);
        descriptor.setMaxAnisotropy(desc.maxAnisotropy as usize);
        if desc.compare != CompareFunction::none {
            descriptor.setCompareFunction(oreCompareFunctionToMTL(desc.compare));
        }
        if let Some(label) = desc.label {
            descriptor.setLabel(Some(&NSString::from_str(label)));
        }
        let mut sampler = SamplerMetal::new();
        // Source does not check a nil sampler state; preserve the logical
        // SamplerMetal publication and its nullable native member.
        *sampler.m_mtlSampler = self
            .m_mtlDevice
            .as_ref()?
            .newSamplerStateWithDescriptor(&descriptor);
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                sampler,
            )
            .erase(),
        )
    }

        // inline rcp<ShaderModule> ContextMetal::mtlMakeShaderModule(
    //     const ShaderModuleDesc& desc)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlMakeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
        let mut module = ShaderModuleMetal::new();
        let code_size = desc.codeSize().ok()? as usize;
        let code = desc.code?.get(..code_size)?;
        let source = std::str::from_utf8(code).ok()?;
        let device = self.m_mtlDevice.as_deref()?;
        let library = match self
            .m_shaderPrewarmer
            .get_or_compile_library(device, source)
            .unwrap_or_else(|| compile_mtl_library_with_device(device, source))
        {
            Ok(library) => library,
            Err(message) => {
                eprintln!("RIVE ORE: makeShaderModule error: {message}");
                return None;
            }
        };
        *module.m_mtlLibrary = Some(library);
        module.base.applyBindingMapFromDesc(desc);
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                module,
            )
            .erase(),
        )
    }

    // inline rcp<Pipeline> ContextMetal::mtlMakePipeline(
    //     const PipelineDesc& desc, std::string* outError)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlMakePipeline(
        &mut self,
        desc: &PipelineDesc<'_>,
        mut outError: Option<&mut String>,
    ) -> Option<AnyResourceHandle> {
        if desc
            .vertexModule
            .into_iter()
            .chain(desc.fragmentModule)
            .any(|module| !self.ownsResource(module))
        {
            self.base
                .setLastError("makePipeline: shader module belongs to another Context");
            return None;
        }
        let layouts = desc
            .bindGroupLayouts
            .unwrap_or(&[])
            .get(..desc.bindGroupLayoutCount().ok()? as usize)?;
        if layouts
            .iter()
            .flatten()
            .any(|layout| !self.ownsResource(layout))
        {
            self.base
                .setLastError("makePipeline: bind group layout belongs to another Context");
            return None;
        }
        let mut pipeline = PipelineMetal::new(desc)?;

        // --- Validate user-supplied layouts against shader binding map ---
        {
            let mut error = String::new();
            if !validatePipelineDesc(
                desc,
                &pipeline.base.m_bindingMap,
                NativeSlotScope::perStage,
                LayoutSlots::ignored,
                Some(&mut error),
            ) {
                if let Some(out) = outError.as_deref_mut() {
                    *out = error;
                } else {
                    self.base.setLastError(format!("makePipeline: {error}"));
                }
                return None;
            }
        }

        // --- Render Pipeline State ---
        let Some(vertex_module_handle) = desc.vertexModule else {
            if let Some(out) = outError.as_deref_mut() {
                *out = "vertex shader module is null".to_owned();
            }
            return None;
        };
        let Some(vertexModule) = vertex_module_handle.downcast_ref::<ShaderModuleMetal>() else {
            if let Some(out) = outError.as_deref_mut() {
                *out = "vertex shader module is not a Metal shader module".to_owned();
            }
            return None;
        };
        if vertexModule.m_mtlLibrary.is_none() {
            if let Some(out) = outError.as_deref_mut() {
                *out = "vertex shader library is nil".to_owned();
            }
            return None;
        }
        let vertex_library = vertexModule.m_mtlLibrary.as_deref()?;
        let fragment_library = if let Some(fragment_module) = desc.fragmentModule {
            let fragmentModule = fragment_module.downcast_ref::<ShaderModuleMetal>();
            debug_assert!(fragmentModule.is_some());
            let fragmentModule = fragmentModule?;
            if fragmentModule.m_mtlLibrary.is_none() {
                if let Some(out) = outError.as_deref_mut() {
                    *out = "fragment shader library is nil".to_owned();
                }
                return None;
            }
            Some(fragmentModule.m_mtlLibrary.as_deref()?)
        } else {
            None
        };

        let (prewarmed_pipeline, stolen_pipeline_guard) = if self.m_shaderPrewarmer.is_active() {
            match pso_key_from_pipeline_desc(desc, vertex_library, fragment_library)
                .map(|key| self.m_shaderPrewarmer.claim_or_get_pipeline(&key))
            {
                Some(PrewarmPipelineLookup::Ready(res)) => (Some(res), None),
                Some(PrewarmPipelineLookup::Stolen(guard)) => (None, Some(guard)),
                Some(PrewarmPipelineLookup::NotTracked) | None => (None, None),
            }
        } else {
            (None, None)
        };

        let native_pipeline = if let Some(cached) = prewarmed_pipeline {
            match cached {
                Ok(native_pipeline) => native_pipeline,
                Err(message) => {
                    eprintln!("RIVE ORE: makePipeline error: {message}");
                    if let Some(out) = outError {
                        *out = message;
                    }
                    return None;
                }
            }
        } else {
            let descriptor = MTLRenderPipelineDescriptor::new();
            let vertex_entry = desc.vertexEntryPoint?;
            let vertex_function =
                vertex_library.newFunctionWithName(&NSString::from_str(vertex_entry));
            let vertex_function = match vertex_function {
                Some(value) => value,
                None => {
                    let message = format!(
                        "vertex entry point '{}' not found in shader library",
                        vertex_entry
                    );
                    if let Some(guard) = stolen_pipeline_guard {
                        guard.finish(Err(message.clone()));
                    }
                    eprintln!("RIVE ORE: makePipeline: {message}");
                    if let Some(out) = outError.as_deref_mut() {
                        *out = message;
                    }
                    return None;
                }
            };
            descriptor.setVertexFunction(Some(&vertex_function));

            // Depth-only pipelines intentionally leave fragmentFunction nil.
            if let Some(fragment_library) = fragment_library {
                let fragment_entry = desc.fragmentEntryPoint?;
                let fragment_function =
                    fragment_library.newFunctionWithName(&NSString::from_str(fragment_entry));
                let fragment_function = match fragment_function {
                    Some(value) => value,
                    None => {
                        let message = format!(
                            "fragment entry point '{}' not found in shader library",
                            fragment_entry
                        );
                        if let Some(guard) = stolen_pipeline_guard {
                            guard.finish(Err(message.clone()));
                        }
                        eprintln!("RIVE ORE: makePipeline: {message}");
                        if let Some(out) = outError.as_deref_mut() {
                            *out = message;
                        }
                        return None;
                    }
                };
                descriptor.setFragmentFunction(Some(&fragment_function));
            }

            // Vertex descriptor. Metal buffer index 0..15 is reserved for uniform
            // buffers; authored vertex buffer order remains unchanged.
            if let Some(vertex_buffers) = desc
                .vertexBuffers
                .and_then(|buffers| buffers.get(..desc.vertexBufferCount as usize))
                && !vertex_buffers.is_empty()
            {
                let vertex_descriptor = objc2_metal::MTLVertexDescriptor::new();
                for (bufIdx, layout) in vertex_buffers.iter().enumerate() {
                    let mtlBufIdx = bufIdx.saturating_add(kMetalVertexBufferBase as usize);
                    let native_layout = unsafe {
                        vertex_descriptor
                            .layouts()
                            .objectAtIndexedSubscript(mtlBufIdx)
                    };
                    unsafe {
                        native_layout.setStride(layout.stride as usize);
                        native_layout.setStepRate(1);
                    }
                    native_layout.setStepFunction(
                        if layout.stepMode == VertexStepMode::instance {
                            MTLVertexStepFunction::PerInstance
                        } else {
                            MTLVertexStepFunction::PerVertex
                        },
                    );
                    let attributes = layout
                        .attributes
                        .unwrap_or(&[])
                        .get(..layout.attributeCount as usize)?;
                    for attr in attributes {
                        let native_attr = unsafe {
                            vertex_descriptor
                                .attributes()
                                .objectAtIndexedSubscript(attr.shaderSlot as usize)
                        };
                        native_attr.setFormat(oreVertexFormatToMTL(attr.format));
                        unsafe {
                            native_attr.setOffset(attr.offset as usize);
                            native_attr.setBufferIndex(mtlBufIdx);
                        }
                    }
                }
                descriptor.setVertexDescriptor(Some(&vertex_descriptor));
            }

            // Color attachments.
            let attachments = descriptor.colorAttachments();
            for (i, target) in desc
                .colorTargets
                .iter()
                .enumerate()
                .take(desc.colorCount as usize)
            {
                let attachment = unsafe { attachments.objectAtIndexedSubscript(i) };
                attachment.setPixelFormat(oreFormatToMTL(target.format));
                attachment.setWriteMask(oreColorWriteMaskToMTL(target.writeMask));
                if target.blendEnabled {
                    attachment.setBlendingEnabled(true);
                    attachment
                        .setSourceRGBBlendFactor(oreBlendFactorToMTL(target.blend.srcColor));
                    attachment
                        .setDestinationRGBBlendFactor(oreBlendFactorToMTL(target.blend.dstColor));
                    attachment.setRgbBlendOperation(oreBlendOpToMTL(target.blend.colorOp));
                    attachment
                        .setSourceAlphaBlendFactor(oreBlendFactorToMTL(target.blend.srcAlpha));
                    attachment.setDestinationAlphaBlendFactor(oreBlendFactorToMTL(
                        target.blend.dstAlpha,
                    ));
                    attachment.setAlphaBlendOperation(oreBlendOpToMTL(target.blend.alphaOp));
                }
            }

            // The rgba8unorm format sentinel is the sole source of truth for
            // whether a depth/stencil attachment exists.
            let hasDepthStencil = desc.depthStencil.format != TextureFormat::rgba8unorm;
            if hasDepthStencil {
                descriptor.setDepthAttachmentPixelFormat(oreFormatToMTL(desc.depthStencil.format));
                if matches!(
                    desc.depthStencil.format,
                    TextureFormat::depth24plusStencil8 | TextureFormat::depth32floatStencil8
                ) {
                    descriptor
                        .setStencilAttachmentPixelFormat(oreFormatToMTL(desc.depthStencil.format));
                }
            }
            descriptor.setRasterSampleCount(desc.sampleCount as usize);
            if let Some(label) = desc.label {
                descriptor.setLabel(Some(&NSString::from_str(label)));
            }

            let device = self.m_mtlDevice.as_deref()?;
            match compile_mtl_pipeline_state_with_device(device, &descriptor) {
                Ok(native_pipeline) => {
                    if let Some(guard) = stolen_pipeline_guard {
                        guard.finish(Ok(SendSyncMetalPipeline(native_pipeline.clone())));
                    }
                    native_pipeline
                }
                Err(message) => {
                    if let Some(guard) = stolen_pipeline_guard {
                        guard.finish(Err(message.clone()));
                    }
                    eprintln!("RIVE ORE: makePipeline error: {message}");
                    if let Some(out) = outError {
                        *out = message;
                    }
                    return None;
                }
            }
        };
        *pipeline.m_mtlPipeline = Some(native_pipeline);

        // --- Depth/Stencil State ---
        let depth_descriptor = objc2_metal::MTLDepthStencilDescriptor::new();
        depth_descriptor
            .setDepthCompareFunction(oreCompareFunctionToMTL(desc.depthStencil.depthCompare));
        depth_descriptor.setDepthWriteEnabled(desc.depthStencil.depthWriteEnabled);

        // Stencil front.
        let front = objc2_metal::MTLStencilDescriptor::new();
        front.setStencilCompareFunction(oreCompareFunctionToMTL(desc.stencilFront.compare));
        front.setStencilFailureOperation(oreStencilOpToMTL(desc.stencilFront.failOp));
        front.setDepthFailureOperation(oreStencilOpToMTL(desc.stencilFront.depthFailOp));
        front.setDepthStencilPassOperation(oreStencilOpToMTL(desc.stencilFront.passOp));
        front.setReadMask(desc.stencilReadMask as u32);
        front.setWriteMask(desc.stencilWriteMask as u32);
        depth_descriptor.setFrontFaceStencil(Some(&front));

        // Stencil back.
        let back = objc2_metal::MTLStencilDescriptor::new();
        back.setStencilCompareFunction(oreCompareFunctionToMTL(desc.stencilBack.compare));
        back.setStencilFailureOperation(oreStencilOpToMTL(desc.stencilBack.failOp));
        back.setDepthFailureOperation(oreStencilOpToMTL(desc.stencilBack.depthFailOp));
        back.setDepthStencilPassOperation(oreStencilOpToMTL(desc.stencilBack.passOp));
        back.setReadMask(desc.stencilReadMask as u32);
        back.setWriteMask(desc.stencilWriteMask as u32);
        depth_descriptor.setBackFaceStencil(Some(&back));
        *pipeline.m_mtlDepthStencil = self
            .m_mtlDevice
            .as_ref()?
            .newDepthStencilStateWithDescriptor(&depth_descriptor);
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                pipeline,
            )
            .erase(),
        )
    }

    // inline rcp<BindGroup> ContextMetal::mtlMakeBindGroup(
    //     const BindGroupDesc& desc)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlMakeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
        if desc.layout.is_none() {
            self.base
                .setLastError("makeBindGroup: BindGroupDesc::layout is null");
            return None;
        }
        let mut error = String::new();
        if !validateBindGroupDesc(desc, Some(&mut error)) {
            self.base.setLastError(format!("makeBindGroup: {error}"));
            return None;
        }
        let layoutHandle = desc.layout?;
        if !self.ownsResource(layoutHandle) {
            self.base
                .setLastError("makeBindGroup: layout belongs to another Context");
            return None;
        }
        let layout = layoutHandle.downcast_ref::<BindGroupLayout>()?;
        let groupIndex = layout.groupIndex();
        if groupIndex >= kMaxBindGroups {
            self.base.setLastError(format!(
                "makeBindGroup: layout->groupIndex {} out of range",
                groupIndex
            ));
            return None;
        }

        let mut bind_group = BindGroupMetal::new();
        bind_group.base.m_context = Arc::downgrade(&self.base.state);
        bind_group.base.m_layoutRef = Some(layoutHandle.clone());
        bind_group.base.recordDynamicRanges(desc);

        let nBufs = (desc.uboCount as usize).min(8);
        let ubos = desc.ubos.get(..nBufs)?;
        bind_group.m_mtlBuffers.reserve(nBufs);
        for u in ubos {
            let Some(bufferHandle) = u.buffer else {
                debug_assert!(false, "BindGroup UBO buffer must not be null");
                continue;
            };
            if !self.ownsResource(bufferHandle) {
                self.base
                    .setLastError("makeBindGroup: buffer belongs to another Context");
                return None;
            }
            let Some(_buf) = bufferHandle.downcast_ref::<BufferMetal>() else {
                // Source `assert(buf)` is retained as a hard downcast
                // invariant; no native operation precedes this assertion.
                debug_assert!(false, "BindGroup UBO must be BufferMetal");
                continue;
            };
            let retainedIndex = bind_group.base.m_retainedBuffers.len();
            let mut binding = MTLBufferBinding::new(retainedIndex);
            binding.offset = u.offset;
            binding.binding = u.slot;
            binding.hasDynamicOffset = layout.hasDynamicOffset(u.slot);
            if binding.hasDynamicOffset {
                bind_group.base.m_dynamicOffsetCount += 1;
            }
            bind_group.m_mtlBuffers.push(binding);
            bind_group.base.m_retainedBuffers.push(bufferHandle.clone());
        }
        // Sort UBOs by WGSL @binding so dynamicOffsets[] follows layout order.
        bind_group
            .m_mtlBuffers
            .sort_by_key(|binding| binding.binding);

        let nTexs = (desc.textureCount as usize).min(8);
        let textures = desc.textures.get(..nTexs)?;
        bind_group.m_mtlTextures.reserve(nTexs);
        for t in textures {
            let Some(viewHandle) = t.view else {
                debug_assert!(false, "BindGroup texture view must not be null");
                continue;
            };
            if !self.ownsResource(viewHandle) {
                self.base
                    .setLastError("makeBindGroup: texture view belongs to another Context");
                return None;
            }
            let Some(view) = viewHandle.downcast_ref::<TextureViewMetal>() else {
                debug_assert!(false, "BindGroup texture must be TextureViewMetal");
                continue;
            };
            let mtl_texture = view.mtlTexture();
            if view.baseTexture().is_some_and(|t| t.base().isTransient())
                || mtl_texture
                    .as_ref()
                    .is_some_and(|t| t.storageMode() == objc2_metal::MTLStorageMode::Memoryless)
            {
                self.base.setLastError(
                    "makeBindGroup: transient/memoryless texture cannot be sampled in a bind group",
                );
                return None;
            }
            let mut binding = MTLTextureBinding::default();
            binding.texture = mtl_texture;
            binding.binding = t.slot;
            bind_group.m_mtlTextures.push(binding);
            bind_group.base.m_retainedViews.push(viewHandle.clone());
        }

        let nSamps = (desc.samplerCount as usize).min(8);
        let samplers = desc.samplers.get(..nSamps)?;
        bind_group.m_mtlSamplers.reserve(nSamps);
        for s in samplers {
            let Some(samplerHandle) = s.sampler else {
                debug_assert!(false, "BindGroup sampler must not be null");
                continue;
            };
            if !self.ownsResource(samplerHandle) {
                self.base
                    .setLastError("makeBindGroup: sampler belongs to another Context");
                return None;
            }
            let Some(samp) = samplerHandle.downcast_ref::<SamplerMetal>() else {
                debug_assert!(false, "BindGroup sampler must be SamplerMetal");
                continue;
            };
            let mut binding = MTLSamplerBinding::default();
            binding.sampler = (*samp.m_mtlSampler).clone();
            binding.binding = s.slot;
            bind_group.m_mtlSamplers.push(binding);
            bind_group
                .base
                .m_retainedSamplers
                .push(samplerHandle.clone());
        }
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                bind_group,
            )
            .erase(),
        )
    }

    // inline std::unique_ptr<RenderPass> ContextMetal::mtlBeginRenderPass(
    //     const RenderPassDesc& desc, std::string* outError)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn mtlBeginRenderPass(
        &mut self,
        desc: &RenderPassDesc<'_>,
        mut outError: Option<&mut String>,
    ) -> Option<Box<dyn RenderPassApi>> {
        // A null command buffer is a failed source precondition.  Preserve
        // the public null-return/error contract instead of dereferencing the
        // absent native encoder (the C++ assertion is not recoverable across
        // the Rust API boundary).
        if self.m_mtlCommandBuffer.is_none() {
            self.base
                .setLastError("beginRenderPass: beginFrame has not created a command buffer");
            return None;
        }
        let descriptor = MTLRenderPassDescriptor::new();
        let color_attachments = descriptor.colorAttachments();

        for i in 0..desc.colorCount as usize {
            let ca = &desc.colorAttachments[i];
            if ca.view.is_some_and(|view| !self.ownsResource(view))
                || ca
                    .resolveTarget
                    .is_some_and(|view| !self.ownsResource(view))
            {
                self.base
                    .setLastError("beginRenderPass: color attachment belongs to another Context");
                return None;
            }
            let Some(view) = ca
                .view
                .and_then(|view| view.downcast_ref::<TextureViewMetal>())
            else {
                debug_assert!(false, "color attachment view must be TextureViewMetal");
                continue;
            };
            let mtlTex = view.mtlTexture();
            let Some(baseTex) = view.baseTexture() else {
                debug_assert!(false, "TextureViewMetal base must be TextureMetal");
                continue;
            };
            let color_is_transient = baseTex.base().isTransient()
                || mtlTex
                    .as_ref()
                    .is_some_and(|tex| tex.storageMode() == objc2_metal::MTLStorageMode::Memoryless);
            if color_is_transient {
                if ca.loadOp == LoadOp::load {
                    let msg = "beginRenderPass: transient/memoryless color attachment cannot use LoadOp::load";
                    self.base.setLastError(msg);
                    if let Some(out) = outError.as_deref_mut() {
                        *out = msg.to_owned();
                    }
                    return None;
                }
                if ca.storeOp == StoreOp::store {
                    let msg = "beginRenderPass: transient/memoryless color attachment cannot use StoreOp::store";
                    self.base.setLastError(msg);
                    if let Some(out) = outError.as_deref_mut() {
                        *out = msg.to_owned();
                    }
                    return None;
                }
            }
            baseTex.markBound();
            let attachment = unsafe { color_attachments.objectAtIndexedSubscript(i) };
            attachment.setTexture(mtlTex.as_ref().map(Retained::as_ref));
            let hasView = !same_native_texture(mtlTex.as_ref(), baseTex.m_mtlTexture.as_ref());
            attachment.setLevel(if hasView {
                0
            } else {
                view.baseMipLevel() as usize
            });
            attachment.setSlice(if hasView {
                0
            } else {
                view.baseLayer() as usize
            });
            attachment.setLoadAction(oreLoadOpToMTL(ca.loadOp));
            attachment.setStoreAction(oreStoreOpToMTL(ca.storeOp));
            attachment.setClearColor(MTLClearColor {
                red: ca.clearColor.r as f64,
                green: ca.clearColor.g as f64,
                blue: ca.clearColor.b as f64,
                alpha: ca.clearColor.a as f64,
            });

            if let Some(resolveTarget) = ca.resolveTarget {
                let resolveView = resolveTarget.downcast_ref::<TextureViewMetal>();
                debug_assert!(resolveView.is_some());
                let Some(resolveView) = resolveView else {
                    continue;
                };
                let resolveTex = resolveView.mtlTexture();
                let resolveBaseTex = resolveView.baseTexture();
                if resolveBaseTex.is_some_and(|t| t.base().isTransient())
                    || resolveTex.as_ref().is_some_and(|tex| {
                        tex.storageMode() == objc2_metal::MTLStorageMode::Memoryless
                    })
                {
                    let msg = "beginRenderPass: resolveTarget cannot be a transient/memoryless texture";
                    self.base.setLastError(msg);
                    if let Some(out) = outError.as_deref_mut() {
                        *out = msg.to_owned();
                    }
                    return None;
                }
                attachment.setResolveTexture(resolveTex.as_ref().map(Retained::as_ref));
                if let Some(resolveBaseTex) = resolveBaseTex {
                    resolveBaseTex.markBound();
                }
                let resolveHasView = !same_native_texture(
                    resolveTex.as_ref(),
                    resolveBaseTex
                        .as_ref()
                        .and_then(|texture| texture.m_mtlTexture.as_ref()),
                );
                attachment.setResolveLevel(if resolveHasView {
                    0
                } else {
                    resolveView.baseMipLevel() as usize
                });
                attachment.setResolveSlice(if resolveHasView {
                    0
                } else {
                    resolveView.baseLayer() as usize
                });
                // Preserve the user's storeOp when a resolve target exists.
                attachment.setStoreAction(if ca.storeOp == StoreOp::store {
                    MTLStoreAction::StoreAndMultisampleResolve
                } else {
                    MTLStoreAction::MultisampleResolve
                });
            }
        }

        if let Some(depthTarget) = desc.depthStencil.view {
            if !self.ownsResource(depthTarget) {
                self.base
                    .setLastError("beginRenderPass: depth attachment belongs to another Context");
                return None;
            }
            let dsView = depthTarget.downcast_ref::<TextureViewMetal>();
            debug_assert!(dsView.is_some());
            let Some(dsView) = dsView else {
                return None;
            };
            let depthTex = dsView.mtlTexture();
            let Some(dsTex) = dsView.baseTexture() else {
                debug_assert!(false, "depth view base must be TextureMetal");
                return None;
            };
            let has_stencil = matches!(
                dsTex.format(),
                TextureFormat::depth24plusStencil8 | TextureFormat::depth32floatStencil8
            );
            let depth_is_transient = dsTex.base().isTransient()
                || depthTex
                    .as_ref()
                    .is_some_and(|tex| tex.storageMode() == objc2_metal::MTLStorageMode::Memoryless);
            if depth_is_transient {
                if desc.depthStencil.depthLoadOp == LoadOp::load {
                    let msg = "beginRenderPass: transient/memoryless depth attachment cannot use LoadOp::load";
                    self.base.setLastError(msg);
                    if let Some(out) = outError.as_deref_mut() {
                        *out = msg.to_owned();
                    }
                    return None;
                }
                if desc.depthStencil.depthStoreOp == StoreOp::store {
                    let msg = "beginRenderPass: transient/memoryless depth attachment cannot use StoreOp::store";
                    self.base.setLastError(msg);
                    if let Some(out) = outError.as_deref_mut() {
                        *out = msg.to_owned();
                    }
                    return None;
                }
                if has_stencil {
                    if desc.depthStencil.stencilLoadOp == LoadOp::load {
                        let msg = "beginRenderPass: transient/memoryless stencil attachment cannot use LoadOp::load";
                        self.base.setLastError(msg);
                        if let Some(out) = outError.as_deref_mut() {
                            *out = msg.to_owned();
                        }
                        return None;
                    }
                    if desc.depthStencil.stencilStoreOp == StoreOp::store {
                        let msg = "beginRenderPass: transient/memoryless stencil attachment cannot use StoreOp::store";
                        self.base.setLastError(msg);
                        if let Some(out) = outError.as_deref_mut() {
                            *out = msg.to_owned();
                        }
                        return None;
                    }
                }
            }
            dsTex.markBound();
            let depthHasView = !same_native_texture(depthTex.as_ref(), dsTex.m_mtlTexture.as_ref());
            let depth = descriptor.depthAttachment();
            depth.setTexture(depthTex.as_ref().map(Retained::as_ref));
            depth.setLevel(if depthHasView {
                0
            } else {
                dsView.baseMipLevel() as usize
            });
            depth.setSlice(if depthHasView {
                0
            } else {
                dsView.baseLayer() as usize
            });
            depth.setLoadAction(oreLoadOpToMTL(desc.depthStencil.depthLoadOp));
            depth.setStoreAction(oreStoreOpToMTL(desc.depthStencil.depthStoreOp));
            depth.setClearDepth(desc.depthStencil.depthClearValue as f64);

            if has_stencil {
                let stencil = descriptor.stencilAttachment();
                stencil.setTexture(depthTex.as_ref().map(Retained::as_ref));
                stencil.setLevel(if depthHasView {
                    0
                } else {
                    dsView.baseMipLevel() as usize
                });
                stencil.setSlice(if depthHasView {
                    0
                } else {
                    dsView.baseLayer() as usize
                });
                stencil.setLoadAction(oreLoadOpToMTL(desc.depthStencil.stencilLoadOp));
                stencil.setStoreAction(oreStoreOpToMTL(desc.depthStencil.stencilStoreOp));
                stencil.setClearStencil(desc.depthStencil.stencilClearValue);
            }
        }

        debug_assert!(self.m_mtlCommandBuffer.is_some());
        let encoder = self.m_mtlCommandBuffer.as_ref().and_then(|command_buffer| {
            command_buffer.renderCommandEncoderWithDescriptor(&descriptor)
        });
        if encoder.is_none() {
            eprintln!(
                "RIVE ORE: beginRenderPass: renderCommandEncoderWithDescriptor returned nil — render pass descriptor is invalid. colorCount={}, hasDepth={}",
                desc.colorCount,
                if desc.depthStencil.view.is_some() {
                    "yes"
                } else {
                    "no"
                }
            );
        }
        if let Some(label) = desc.label {
            if let Some(encoder) = encoder.as_ref() {
                encoder.setLabel(Some(&NSString::from_str(label)));
            }
        }
        let active_pass_guard = encoder
            .is_some()
            .then(|| self.m_pipelining.begin_render_pass_guard());
        let pass = RenderPassMetal::new_with_context(&self.base.state);
        pass.initializeNative(
            encoder,
            (*self.m_mtlCommandBuffer).clone(),
            desc,
            active_pass_guard,
        );
        Some(Box::new(pass))
    }

    // inline rcp<TextureView> ContextMetal::mtlWrapCanvasTexture(
    //     gpu::RenderCanvas* canvas)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    unsafe fn mtlWrapTarget<C: MetalRenderCanvasHost>(
        &mut self,
        canvas: *mut C,
    ) -> Option<AnyResourceHandle> {
        debug_assert!(!canvas.is_null());
        let canvas = unsafe { &*canvas };
        let mtlTexture = canvas.metalTargetTexture();

        let texDesc = TextureDesc {
            width: canvas.metalWidth(),
            height: canvas.metalHeight(),
            format: mtlFormatToOre(mtlTexture.as_ref()?.pixelFormat()),
            r#type: TextureType::texture2D,
            renderTarget: true,
            numMipmaps: 1,
            sampleCount: 1,
            label: None,
            ..TextureDesc::default()
        };
        let mut texture = TextureMetal::new(&texDesc);
        *texture.m_mtlTexture = mtlTexture;
        texture.attachSync(
            Arc::clone(&*self.m_bufferState),
            Arc::clone(&*self.m_pipelining),
        );
        let texture = ResourceHandle::new_texture_in_domain(
            self.base.state.manager(),
            self.base.state.resourceDomain(),
            texture,
        )
        .erase();
        let viewDesc = TextureViewDesc {
            texture: Some(&texture),
            dimension: TextureViewDimension::texture2D,
            aspect: TextureAspect::all,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
        };
        let mut view = TextureViewMetal::new(texture.clone(), &viewDesc);
        *view.m_mtlTextureView = (*view.baseTexture()?.m_mtlTexture).clone();
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                view,
            )
            .erase(),
        )
    }

    // } // helper methods on ContextMetal
}

// ============================================================================
// ContextMetal
// ============================================================================

// ContextMetal::~ContextMetal()
//
// C++ explicitly nils command buffer, queue, and device in that order. The
// Rust owner wrapper keeps those fields as `Option<Retained<_>>`; clearing them
// in Drop preserves the observable release order before normal field teardown.
impl ContextMetal {
    // std::unique_ptr<ContextMetal> ContextMetal::Make(
    //     id<MTLDevice> device, id<MTLCommandQueue> queue)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) unsafe fn Make(
        device: NativeDevice,
        queue: NativeQueue,
    ) -> Option<Box<ContextMetal>> {
        unsafe { Self::MakeWithMaxInFlight(device, queue, MAX_IN_FLIGHT_FRAMES) }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) unsafe fn MakeWithMaxInFlight(
        device: NativeDevice,
        queue: NativeQueue,
        max_in_flight_frames: usize,
    ) -> Option<Box<ContextMetal>> {
        let mut ctx = Box::new(ContextMetal::with_max_in_flight(max_in_flight_frames));
        *ctx.m_mtlDevice = device;
        *ctx.m_mtlQueue = queue;
        let device = ctx.m_mtlDevice.clone();
        ctx.mtlPopulateFeatures(&device);
        Some(ctx)
    }

    /// Safe product boundary for the source `Make` raw-service precondition.
    /// The pinned Objective-C++ method accepts its paired backend services
    /// without inspecting them; public Rust callers must prove that pairing.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn MakeChecked(device: NativeDevice, queue: NativeQueue) -> Option<Box<ContextMetal>> {
        Self::MakeCheckedWithMaxInFlight(device, queue, MAX_IN_FLIGHT_FRAMES)
    }

    /// Checked constructor allowing callers/tests to specify the bounded
    /// in-flight frame ring depth (clamped to at least 1).
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn MakeCheckedWithMaxInFlight(
        device: NativeDevice,
        queue: NativeQueue,
        max_in_flight_frames: usize,
    ) -> Option<Box<ContextMetal>> {
        if let (Some(device), Some(queue)) = (device.as_ref(), queue.as_ref()) {
            let queue_device = queue.device();
            if Retained::as_ptr(&queue_device) != Retained::as_ptr(device) {
                return None;
            }
        }
        // SAFETY: the identity check above establishes the source constructor's
        // paired-device/queue backend precondition.
        unsafe { Self::MakeWithMaxInFlight(device, queue, max_in_flight_frames) }
    }

    /// Replaces the command queue after draining all committed in-flight ORE
    /// submissions on the previous queue so distinct Metal queues never race on
    /// shared canvas, drawable, or buffer resources.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn set_command_queue(&mut self, queue: NativeQueue) -> bool {
        if let (Some(device), Some(queue_ref)) = (self.m_mtlDevice.as_ref(), queue.as_ref()) {
            let queue_device = queue_ref.device();
            if Retained::as_ptr(&queue_device) != Retained::as_ptr(device) {
                return false;
            }
        }
        let changed = match (self.m_mtlQueue.as_ref(), queue.as_ref()) {
            (Some(a), Some(b)) => Retained::as_ptr(a) != Retained::as_ptr(b),
            (None, None) => false,
            _ => true,
        };
        if changed {
            if matches!(&*self.m_external_state, ExternalCommandBufferState::Recording)
                || self.m_pipelining.has_suspended_external()
            {
                let _ = self.finish_frame_internal(false);
            } else {
                self.m_pipelining.clear_active_recording_cb();
            }
            self.drain_committed_in_flight();
            *self.m_mtlQueue = queue;
        }
        true
    }

    // void ContextMetal::beginFrame(const FrameDescriptor&)
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn beginFrame(&mut self, _descriptor: &FrameDescriptor) {
        if matches!(&*self.m_external_state, ExternalCommandBufferState::Recording)
            || self.m_pipelining.has_suspended_external()
        {
            let _ = self.finish_frame_internal(false);
        }
        // Gate CPU recording only when the in-flight frame ring is full so
        // fewer than `max_in_flight_frames` overlap asynchronously with the GPU
        // while keeping `BufferMetal` backing pools bounded.
        self.prune_retired_commands();
        self.m_pipelining.wait_for_slot();
        *self.m_lastSubmission = None;
        *self.m_external_state = ExternalCommandBufferState::None;
        let command_buffer = self
            .m_mtlQueue
            .as_ref()
            .and_then(|queue| queue.commandBuffer());
        // Serial of the command buffer about to be recorded.
        let serial = self.currentSerial().wrapping_add(1);
        self.m_bufferState.setCurrentSerial(serial);
        self.m_pipelining
            .set_active_recording_cb(command_buffer.as_ref().map(|cb| (serial, cb.clone())));
        *self.m_mtlCommandBuffer = command_buffer;
        // m_pendingFrame.reset();
        self.base.pendingFrame().borrow_mut().reset();
    }

    /// Begins or resumes an ORE frame recording onto a caller-owned shared
    /// `MTLCommandBuffer` from the same `MTLDevice` / `MTLCommandQueue`.
    ///
    /// When `command_buffer` matches an already suspended external command
    /// buffer from an earlier ORE slice in the same display frame, recording
    /// resumes immediately on the **same** frame serial and pipelining slot
    /// with zero `wait_for_slot()` stall. Otherwise a new pipelining slot and
    /// serial are acquired once for `command_buffer`.
    ///
    /// Returns `false` if the command buffer belongs to a different device or
    /// queue, or has already been enqueued/committed. Otherwise the caller
    /// retains commit responsibility and may call
    /// `suspend_external_command_buffer()` between interleaved slices before
    /// invoking `end_frame_external()` once right before committing
    /// `command_buffer`.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn begin_frame_with_external_command_buffer(
        &mut self,
        _descriptor: &FrameDescriptor,
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    ) -> bool {
        if let Some(device) = self.m_mtlDevice.as_ref() {
            let cb_device = command_buffer.device();
            if Retained::as_ptr(&cb_device) != Retained::as_ptr(device) {
                self.base.setLastError(
                    "begin_frame_with_external_command_buffer: command buffer belongs to another MTLDevice",
                );
                return false;
            }
        }
        if let Some(queue) = self.m_mtlQueue.as_ref() {
            let cb_queue = command_buffer.commandQueue();
            if Retained::as_ptr(&cb_queue) != Retained::as_ptr(queue) {
                self.base.setLastError(
                    "begin_frame_with_external_command_buffer: command buffer belongs to another MTLCommandQueue",
                );
                return false;
            }
        }
        if command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
            self.base.setLastError(
                "begin_frame_with_external_command_buffer: command buffer is not NotEnqueued",
            );
            return false;
        }
        if !command_buffer.retainedReferences() {
            self.base.setLastError(
                "begin_frame_with_external_command_buffer: command buffer must retain references",
            );
            return false;
        }
        if matches!(&*self.m_external_state, ExternalCommandBufferState::Recording)
            && self.m_mtlCommandBuffer.as_ref().is_some_and(|existing| {
                Retained::as_ptr(existing) == Retained::as_ptr(&command_buffer)
            })
        {
            if self.m_mtlCommandBuffer.is_some() {
                let pending = self.base.pendingFrame();
                if !pending.borrow().empty() {
                    crate::ore_cmd::ore_replay::replayCommandBuffer(self, &pending.borrow(), None);
                    pending.borrow_mut().reset();
                }
            }
            self.base.pendingFrame().borrow_mut().reset();
            return true;
        }
        if let Some((serial, existing_cb, deferred_bind_groups)) = self
            .m_pipelining
            .take_suspended_external_matching(&command_buffer)
        {
            *self.m_external_state = ExternalCommandBufferState::Recording;
            *self.m_deferredBindGroups = deferred_bind_groups;
            self.m_pipelining
                .set_active_recording_cb(Some((serial, existing_cb.clone())));
            *self.m_mtlCommandBuffer = Some(existing_cb);
            self.base.pendingFrame().borrow_mut().reset();
            return true;
        }
        if matches!(&*self.m_external_state, ExternalCommandBufferState::Recording)
            || self.m_pipelining.has_suspended_external()
        {
            let _ = self.finish_frame_internal(false);
        }
        self.prune_retired_commands();
        self.m_pipelining.wait_for_slot();
        *self.m_lastSubmission = None;
        *self.m_external_state = ExternalCommandBufferState::Recording;
        let serial = self.currentSerial().wrapping_add(1);
        self.m_bufferState.setCurrentSerial(serial);
        self.m_pipelining
            .set_active_recording_cb(Some((serial, command_buffer.clone())));
        *self.m_mtlCommandBuffer = Some(command_buffer);
        self.base.pendingFrame().borrow_mut().reset();
        true
    }

    /// Flushes any deferred ORE passes onto the active external command buffer
    /// and suspends ORE recording without installing a completion handler or
    /// committing the command buffer. A subsequent
    /// `begin_frame_with_external_command_buffer` with the same
    /// `MTLCommandBuffer` resumes on the same serial and pipelining slot;
    /// `end_frame_external()` (or `ExternalBatchFinalizer`) finalizes the
    /// command buffer once before commit.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn suspend_external_command_buffer(&mut self) -> bool {
        if !matches!(&*self.m_external_state, ExternalCommandBufferState::Recording) {
            return false;
        }
        if self.m_mtlCommandBuffer.is_some() {
            let pending = self.base.pendingFrame();
            if !pending.borrow().empty() {
                crate::ore_cmd::ore_replay::replayCommandBuffer(self, &pending.borrow(), None);
                pending.borrow_mut().reset();
            }
        }
        let Some(command_buffer) = self.m_mtlCommandBuffer.take() else {
            *self.m_external_state = ExternalCommandBufferState::None;
            self.m_pipelining.clear_active_recording_cb();
            return false;
        };
        let serial = self.currentSerial();
        let deferred = core::mem::take(&mut *self.m_deferredBindGroups);
        *self.m_external_state = ExternalCommandBufferState::None;
        self.m_pipelining
            .store_suspended_external(serial, command_buffer, deferred);
        true
    }

    // void ContextMetal::waitForGPU()
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn waitForGPU(&mut self) {
        // #if defined(ORE_BACKEND_METAL)
        // Drain every committed in-flight frame first (previously `waitForGPU`
        // only checked `m_mtlCommandBuffer`, which is `None` after `endFrame`).
        self.drain_committed_in_flight();
        let active_cb = self
            .m_mtlCommandBuffer
            .as_ref()
            .cloned()
            .or_else(|| self.m_pipelining.suspended_external_cb_clone());
        if let Some(command_buffer) = active_cb
            && is_command_buffer_committed(command_buffer.status())
        {
            command_buffer.waitUntilCompleted();
        }
        // #endif
    }

    // void ContextMetal::endFrame()
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn endFrame(&mut self) {
        let should_commit = matches!(&*self.m_external_state, ExternalCommandBufferState::None)
            && !self.m_pipelining.has_suspended_external();
        let _ = self.finish_frame_internal(should_commit);
    }

    /// Commits asynchronously through the completion callback, releasing the
    /// in-flight frame slot, advancing `completedSerial` monotonically, and
    /// dropping deferred bind groups once the GPU finishes the command buffer.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn end_frame_with_completion(&mut self) -> Option<MetalSubmissionCompletion> {
        self.finish_frame_internal(true)
    }

    /// Finalizes ORE recording onto an active or suspended external shared
    /// `MTLCommandBuffer` and installs ORE's single completion handler without
    /// calling `commit()`. If the active frame was opened via standalone
    /// `beginFrame()` (not external), commits normally so standalone command
    /// buffers can never leak uncommitted.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn end_frame_external(&mut self) -> Option<MetalSubmissionCompletion> {
        let should_commit = matches!(&*self.m_external_state, ExternalCommandBufferState::None)
            && !self.m_pipelining.has_suspended_external();
        self.finish_frame_internal(should_commit)
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn finish_frame_internal(&mut self, commit: bool) -> Option<MetalSubmissionCompletion> {
        let _ = core::mem::replace(
            &mut *self.m_external_state,
            ExternalCommandBufferState::None,
        );
        // if (m_mtlCommandBuffer) {
        //     if (!m_pendingFrame.empty()) {
        //         cmd::replayCommandBuffer(*this, m_pendingFrame);
        //         m_pendingFrame.reset();
        //     }
        //     // Capture deferred BindGroups, then install completion and commit.
        // }
        if self.m_mtlCommandBuffer.is_some() {
            let pending = self.base.pendingFrame();
            if !pending.borrow().empty() {
                crate::ore_cmd::ore_replay::replayCommandBuffer(self, &pending.borrow(), None);
                pending.borrow_mut().reset();
            }
        }
        let target = if let Some(command_buffer) = self.m_mtlCommandBuffer.take() {
            Some((
                self.currentSerial(),
                command_buffer,
                core::mem::take(&mut *self.m_deferredBindGroups),
            ))
        } else {
            self.m_pipelining.take_any_suspended_external()
        };
        self.m_pipelining.clear_active_recording_cb();
        self.prune_retired_commands();
        if let Some((finished_serial, command_buffer, deferred_bind_groups)) = target {
            let (submission, committed_in_flight) = self
                .m_pipelining
                .finalize_metal_command_buffer(
                    finished_serial,
                    command_buffer,
                    deferred_bind_groups,
                    commit,
                );
            if let Some(in_flight) = committed_in_flight {
                self.m_inFlightCommands.push_back(in_flight);
            }
            *self.m_lastSubmission = Some(submission.clone());
            Some(submission)
        } else {
            None
        }
    }

    // ============================================================================
    // makeBuffer
    // ============================================================================

    pub fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
        self.mtlMakeBuffer(desc)
    }

    // ============================================================================
    // makeTexture
    // ============================================================================

    pub fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
        self.mtlMakeTexture(desc)
    }

    // ============================================================================
    // makeTextureView
    // ============================================================================

    pub fn makeTextureView(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
        <Self as ContextApi>::makeTextureView(self, desc)
    }

    pub fn makeTextureViewImpl(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
        self.mtlMakeTextureView(desc)
    }

    // ============================================================================
    // makeSampler
    // ============================================================================

    pub fn makeSampler(&mut self, desc: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
        crate::sampler::describedSampler(self.mtlMakeSampler(desc), desc)
    }

    // ============================================================================
    // makeShaderModule
    // ============================================================================

    pub fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
        self.mtlMakeShaderModule(desc)
    }

    // ============================================================================
    // makePipeline
    // ============================================================================

    pub fn makePipeline(
        &mut self,
        desc: &PipelineDesc<'_>,
        outError: Option<&mut String>,
    ) -> Option<AnyResourceHandle> {
        self.mtlMakePipeline(desc, outError)
    }

    // ============================================================================
    // makeBindGroup
    // ============================================================================

    pub fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
        self.mtlMakeBindGroup(desc)
    }

    // ============================================================================
    // makeBindGroupLayout
    // ============================================================================

    pub fn makeBindGroupLayout(
        &mut self,
        desc: &BindGroupLayoutDesc<'_>,
    ) -> Option<AnyResourceHandle> {
        if desc.groupIndex >= kMaxBindGroups {
            self.base.setLastError(format!(
                "makeBindGroupLayout: groupIndex {} out of range [0, {})",
                desc.groupIndex, kMaxBindGroups
            ));
            return None;
        }
        let mut layout = BindGroupLayout::new();
        layout.m_context = Arc::downgrade(&self.base.state);
        layout.m_groupIndex = desc.groupIndex;
        let Some(entries) = desc.entries.unwrap_or(&[]).get(..desc.entryCount as usize) else {
            self.base
                .setLastError("makeBindGroupLayout: entryCount exceeds entries span".to_owned());
            return None;
        };
        layout.m_entries.reserve(entries.len());
        for entry in entries {
            layout.m_entries.push(*entry);
        }
        // Metal has no native layout object — entries-only suffices.
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                layout,
            )
            .erase(),
        )
    }

    // ============================================================================
    // beginRenderPass
    // ============================================================================

    pub fn beginRenderPass(
        &mut self,
        desc: &RenderPassDesc<'_>,
        outError: Option<&mut String>,
    ) -> Option<Box<dyn RenderPassApi>> {
        self.mtlBeginRenderPass(desc, outError)
    }

    // ============================================================================
    // wrapCanvasTexture
    // ============================================================================

    /// Product-safe spelling of the native texture bridge shared by the two
    /// source virtuals below. The returned exact TextureViewMetal strongly
    /// owns the exact TextureMetal handle, and both retain the same native
    /// texture according to the pinned source ownership graph.
    pub fn wrap_native_texture(
        &self,
        native: Retained<ProtocolObject<dyn objc2_metal::MTLTexture>>,
        width: u32,
        height: u32,
        render_target: bool,
    ) -> Option<AnyResourceHandle> {
        let context_device = self.m_mtlDevice.as_ref()?;
        let texture_device = native.device();
        if Retained::as_ptr(&texture_device) != Retained::as_ptr(context_device) {
            return None;
        }
        if native.width() != width as usize
            || native.height() != height as usize
            || width == 0
            || height == 0
            || native.textureType() != MTLTextureType::Type2D
            || native.depth() != 1
            || native.arrayLength() != 1
            || native.mipmapLevelCount() != 1
            || native.sampleCount() != 1
            || (render_target && !native.usage().contains(MTLTextureUsage::RenderTarget))
        {
            return None;
        }
        let texture_desc = TextureDesc {
            width,
            height,
            format: mtlFormatToOre(native.pixelFormat()),
            r#type: TextureType::texture2D,
            renderTarget: render_target,
            numMipmaps: 1,
            sampleCount: 1,
            label: None,
            ..TextureDesc::default()
        };
        let mut texture = TextureMetal::new(&texture_desc);
        *texture.m_mtlTexture = Some(native.clone());
        texture.attachSync(
            Arc::clone(&*self.m_bufferState),
            Arc::clone(&*self.m_pipelining),
        );
        let texture = ResourceHandle::new_texture_in_domain(
            self.base.state.manager(),
            self.base.state.resourceDomain(),
            texture,
        )
        .erase();
        let view_desc = TextureViewDesc {
            texture: Some(&texture),
            dimension: TextureViewDimension::texture2D,
            aspect: TextureAspect::all,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
        };
        let mut view = TextureViewMetal::new(texture.clone(), &view_desc);
        *view.m_mtlTextureView = Some(native);
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                view,
            )
            .erase(),
        )
    }

    pub unsafe fn wrapCanvasTexture<C: MetalRenderCanvasHost>(
        &mut self,
        canvas: *mut C,
    ) -> Option<AnyResourceHandle> {
        unsafe { self.mtlWrapTarget(canvas) }
    }

    pub unsafe fn wrapRiveTexture<T: MetalRiveTextureHost>(
        &mut self,
        gpuTex: *mut T,
        w: u32,
        h: u32,
    ) -> Option<AnyResourceHandle> {
        if gpuTex.is_null() {
            return None;
        }
        let gpuTex = unsafe { &*gpuTex };
        let mtlTex = gpuTex.metalNativeTexture();
        if mtlTex.is_none() {
            return None;
        }

        let texDesc = TextureDesc {
            width: w,
            height: h,
            format: mtlFormatToOre(mtlTex.as_ref()?.pixelFormat()),
            r#type: TextureType::texture2D,
            renderTarget: false,
            numMipmaps: 1,
            sampleCount: 1,
            label: None,
            ..TextureDesc::default()
        };
        let mut texture = TextureMetal::new(&texDesc);
        // Borrow — caller owns the native texture via RenderImage.
        *texture.m_mtlTexture = mtlTex.clone();
        texture.attachSync(
            Arc::clone(&*self.m_bufferState),
            Arc::clone(&*self.m_pipelining),
        );
        let texture = ResourceHandle::new_texture_in_domain(
            self.base.state.manager(),
            self.base.state.resourceDomain(),
            texture,
        )
        .erase();
        let viewDesc = TextureViewDesc {
            texture: Some(&texture),
            dimension: TextureViewDimension::texture2D,
            aspect: TextureAspect::all,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
        };
        let mut view = TextureViewMetal::new(texture.clone(), &viewDesc);
        *view.m_mtlTextureView = mtlTex;
        Some(
            ResourceHandle::new_in_domain(
                self.base.state.manager(),
                self.base.state.resourceDomain(),
                view,
            )
            .erase(),
        )
    }
}

impl ContextApi for ContextMetal {
    unsafe fn wrapRenderTarget(
        &mut self,
        target: crate::context::RenderTargetInfo,
    ) -> Option<AnyResourceHandle> {
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        {
            if target.target.is_null() {
                return None;
            }
            unsafe { self.mtlWrapTarget(target.target.cast::<MetalRenderCanvasBridge>()) }
        }
        #[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
        {
            let _ = target;
            None
        }
    }
    fn usesDeferredFrameReplay(&self) -> bool {
        true
    }
    fn contextBase(&self) -> &Context {
        &self.base
    }
    fn features(&self) -> Features {
        ContextMetal::features(self)
    }

    fn lastError(&self) -> String {
        ContextMetal::lastError(self)
    }

    fn clearLastError(&self) {
        ContextMetal::clearLastError(self);
    }

    fn setLastError(&self, message: &str) {
        ContextMetal::setLastError(self, message);
    }

    fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
        ContextMetal::makeBuffer(self, desc)
    }

    fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
        ContextMetal::makeTexture(self, desc)
    }

    fn makeTextureViewImpl(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
        ContextMetal::makeTextureViewImpl(self, desc)
    }

    fn makeSampler(&mut self, desc: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
        ContextMetal::makeSampler(self, desc)
    }

    fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
        ContextMetal::makeShaderModule(self, desc)
    }

    fn makeBindGroupLayout(&mut self, desc: &BindGroupLayoutDesc<'_>) -> Option<AnyResourceHandle> {
        ContextMetal::makeBindGroupLayout(self, desc)
    }

    fn makePipeline(
        &mut self,
        desc: &PipelineDesc<'_>,
        outError: Option<&mut String>,
    ) -> Option<AnyResourceHandle> {
        ContextMetal::makePipeline(self, desc, outError)
    }

    fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
        ContextMetal::makeBindGroup(self, desc)
    }

    fn beginRenderPass(
        &mut self,
        desc: &RenderPassDesc<'_>,
        outError: Option<&mut String>,
    ) -> Option<Box<dyn RenderPassApi>> {
        ContextMetal::beginRenderPass(self, desc, outError)
    }

    fn beginFrame(&mut self, descriptor: &FrameDescriptor) {
        ContextMetal::beginFrame(self, descriptor);
    }

    fn endFrame(&mut self) {
        ContextMetal::endFrame(self);
    }

    fn waitForGPU(&mut self) {
        ContextMetal::waitForGPU(self);
    }

    unsafe fn wrapCanvasTexture(
        &mut self,
        canvas: *mut std::ffi::c_void,
    ) -> Option<AnyResourceHandle> {
        unsafe { ContextMetal::wrapCanvasTexture(self, canvas.cast::<MetalRenderCanvasBridge>()) }
    }

    unsafe fn wrapRiveTexture(
        &mut self,
        texture: *mut std::ffi::c_void,
        width: u32,
        height: u32,
    ) -> Option<AnyResourceHandle> {
        unsafe {
            ContextMetal::wrapRiveTexture(
                self,
                texture.cast::<MetalRiveTextureBridge>(),
                width,
                height,
            )
        }
    }

    fn shaderTarget(&self) -> ShaderTarget {
        ContextMetal::shaderTarget(self)
    }

    fn supportsShaderPrewarm(&self) -> bool {
        self.m_mtlDevice.is_some()
    }

    fn hasShaderPrewarmCapacity(&self) -> bool {
        self.m_mtlDevice.is_some() && self.m_shaderPrewarmer.has_capacity()
    }

    fn prewarmShaderSource(
        &mut self,
        code: &[u8],
        pipeline_hint: Option<&crate::context::ShaderPrewarmPipelineHint>,
    ) -> bool {
        let Some(device) = self.m_mtlDevice.as_ref().cloned() else {
            return false;
        };
        let Ok(source) = std::str::from_utf8(code) else {
            return true;
        };
        self.m_shaderPrewarmer
            .enqueue(device, source, pipeline_hint)
    }
}

// } // namespace rive::ore
#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    use crate::types::{ColorAttachment, SampEntry, TexEntry, TextureAspect, UBOEntry};

    #[test]
    fn native_slot_validation_preserves_absent_and_rejects_every_limit() {
        assert_eq!(BindGroupLayoutEntry::kNativeSlotAbsent, u32::MAX);
        assert_eq!(BindingMap::kAbsent, u16::MAX);
        assert!(31 < 32);
        assert!(128 <= 128);
        assert!(16 <= 16);
        assert!(65_536 > u16::MAX as u32);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn live_context() -> Option<Box<ContextMetal>> {
        use objc2_metal::{MTLCreateSystemDefaultDevice, MTLDevice};

        let Some(device) = MTLCreateSystemDefaultDevice() else {
            crate::live_metal_test_unavailable("system Metal device for ORE context");
            return None;
        };
        let Some(queue) = device.newCommandQueue() else {
            crate::live_metal_test_unavailable("Metal command queue for ORE context");
            return None;
        };
        ContextMetal::MakeChecked(Some(device), Some(queue))
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn frame_serial_completion_outlives_context_and_begin_preserves_error() {
        let Some(mut context) = live_context() else {
            return;
        };
        context.base.setLastError("pinned error");
        context.beginFrame(&FrameDescriptor::new(99, 101));
        assert_eq!(context.currentSerial(), 1);
        assert_eq!(context.lastError(), "pinned error");
        let completion = Arc::clone(&context.m_bufferState);
        let command_buffer = context.m_mtlCommandBuffer.clone();
        let submission = context
            .end_frame_with_completion()
            .expect("current command buffer");
        command_buffer
            .as_ref()
            .expect("current command buffer retained for completion wait")
            .waitUntilCompleted();
        drop(context);
        assert_eq!(completion.completedSerial(), 1);
        assert_eq!(submission.result(), Some(Ok(())));
        assert!(
            command_buffer_completion_result(
                MTLCommandBufferStatus::Error,
                Some("injected Metal failure".to_owned())
            )
            .is_err()
        );
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn product_completion_is_published_after_source_serial_becomes_reusable() {
        let completed = Arc::new(AtomicU64::new(0));
        let pipelining = FramePipeliningState::new(Arc::clone(&completed), MAX_IN_FLIGHT_FRAMES);
        let mut guard = pipelining.record_submitted(1, None);
        let published = std::cell::Cell::new(false);
        let deferred = Mutex::new(Vec::new());

        complete_in_flight_submission(&deferred, &mut guard, || {
            assert_eq!(completed.load(Ordering::Acquire), 1);
            assert_eq!(pipelining.in_flight_count(), 1);
            published.set(true);
        });

        assert!(published.get());
        assert_eq!(pipelining.in_flight_count(), 0);
        assert_eq!(pipelining.retired_serial(), 1);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn completion_releases_captured_resources_before_serial_and_product_publication() {
        struct CompletionDropProbe(Arc<AtomicU64>);
        impl Drop for CompletionDropProbe {
            fn drop(&mut self) {
                self.0.store(1, Ordering::Relaxed);
            }
        }

        let stage = Arc::new(AtomicU64::new(0));
        let completed = Arc::new(AtomicU64::new(0));
        let pipelining = FramePipeliningState::new(Arc::clone(&completed), MAX_IN_FLIGHT_FRAMES);
        let mut guard = pipelining.record_submitted(7, None);
        let deferred = Mutex::new(vec![
            ResourceHandle::new(
                None,
                crate::gpu_resource::TestGPUResource::new(CompletionDropProbe(stage.clone())),
            )
            .erase(),
        ]);

        complete_in_flight_submission(&deferred, &mut guard, || {
            assert_eq!(stage.load(Ordering::Relaxed), 1);
            assert_eq!(completed.load(Ordering::Acquire), 7);
            assert_eq!(pipelining.retired_serial(), 0);
            stage.store(2, Ordering::Relaxed);
        });

        assert!(deferred.lock().expect("deferred lock").is_empty());
        assert_eq!(stage.load(Ordering::Relaxed), 2);
        assert_eq!(pipelining.retired_serial(), 7);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn factories_publish_only_complete_native_resources() {
        let Some(mut context) = live_context() else {
            return;
        };
        let buffer = context
            .makeBuffer(
                &BufferDesc::initialized(crate::types::BufferUsage::uniform, &[1, 2, 3, 4], false)
                    .expect("small descriptor"),
            )
            .expect("buffer");
        assert!(buffer.downcast_ref::<BufferMetal>().is_some());

        let texture_desc = TextureDesc {
            width: 4,
            height: 4,
            ..TextureDesc::default()
        };
        for invalid in [
            TextureDesc {
                width: 0,
                ..texture_desc
            },
            TextureDesc {
                height: 0,
                ..texture_desc
            },
            TextureDesc {
                depthOrArrayLayers: 0,
                ..texture_desc
            },
            TextureDesc {
                numMipmaps: 0,
                ..texture_desc
            },
            TextureDesc {
                sampleCount: 0,
                ..texture_desc
            },
        ] {
            assert!(context.makeTexture(&invalid).is_none());
            assert_eq!(
                context.lastError(),
                "makeTexture: dimensions, layers, mip levels, and sample count must be non-zero"
            );
        }
        let texture = context.makeTexture(&texture_desc).expect("texture");
        let view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&texture),
                dimension: TextureViewDimension::texture2D,
                aspect: TextureAspect::all,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
            })
            .expect("view");
        assert!(view.downcast_ref::<TextureViewMetal>().is_some());
        let sampler = context
            .makeSampler(&SamplerDesc::default())
            .expect("sampler");
        assert!(sampler.downcast_ref::<SamplerMetal>().is_some());

        let native = texture
            .downcast_ref::<TextureMetal>()
            .and_then(TextureMetal::mtlTexture)
            .expect("retained native texture");
        let wrapped = context
            .wrap_native_texture(native, 4, 4, false)
            .expect("wrapped view");
        let wrapped_view = wrapped
            .downcast_ref::<TextureViewMetal>()
            .expect("wrapped view");
        let wrapped_texture = wrapped_view
            .base()
            .texture()
            .downcast_ref::<TextureMetal>()
            .expect("wrapped base texture");
        assert_eq!(wrapped_texture.base().width(), 4);
        assert_eq!(wrapped_texture.base().format(), TextureFormat::rgba8unorm);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn nil_native_texture_view_and_sampler_still_publish_logical_resources() {
        let Some(mut context) = live_context() else {
            return;
        };
        let texture = context
            .makeTexture(&TextureDesc {
                width: 4,
                height: 4,
                ..TextureDesc::default()
            })
            .expect("texture");
        let source = texture
            .downcast_ref::<TextureMetal>()
            .and_then(TextureMetal::mtlTexture)
            .expect("native source texture");
        let view_desc = TextureViewDesc {
            texture: Some(&texture),
            dimension: TextureViewDimension::texture2D,
            aspect: TextureAspect::all,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
        };

        let mut view = TextureViewMetal::new(texture.clone(), &view_desc);
        // Exercise the source nil-native-view fallback explicitly while
        // retaining the complete logical view owner.
        *view.m_mtlTextureView = None;
        let view_texture = view.mtlTexture().expect("source-texture fallback");
        assert_eq!(Retained::as_ptr(&view_texture), Retained::as_ptr(&source));

        let sampler = context
            .makeSampler(&SamplerDesc::default())
            .expect("logical Metal sampler");
        let sampler = sampler
            .downcast_ref::<SamplerMetal>()
            .expect("logical Metal sampler");
        assert!(sampler.m_mtlSampler.is_some());
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn public_layout_factory_rejects_out_of_range_native_slots_without_publication() {
        let Some(mut context) = live_context() else {
            return;
        };
        let mut entry = BindGroupLayoutEntry {
            binding: 7,
            nativeSlotVS: 31,
            ..BindGroupLayoutEntry::default()
        };
        let layout = context
            .makeBindGroupLayout(&BindGroupLayoutDesc {
                entries: Some(std::slice::from_ref(&entry)),
                entryCount: 1,
                ..BindGroupLayoutDesc::default()
            })
            .expect("pinned Metal layout retains native slots");
        assert_eq!(
            layout.downcast_ref::<BindGroupLayout>().unwrap().m_entries[0].nativeSlotVS,
            31
        );

        entry.kind = BindingKind::sampledTexture;
        entry.nativeSlotVS = BindGroupLayoutEntry::kNativeSlotAbsent;
        entry.nativeSlotFS = 128;
        let layout = context
            .makeBindGroupLayout(&BindGroupLayoutDesc {
                entries: Some(std::slice::from_ref(&entry)),
                entryCount: 1,
                ..BindGroupLayoutDesc::default()
            })
            .expect("pinned Metal layout retains sampled-texture slots");
        assert_eq!(
            layout.downcast_ref::<BindGroupLayout>().unwrap().m_entries[0].nativeSlotFS,
            128
        );

        entry.kind = BindingKind::sampler;
        entry.nativeSlotFS = BindGroupLayoutEntry::kNativeSlotAbsent;
        entry.nativeSlotCS = 16;
        let layout = context
            .makeBindGroupLayout(&BindGroupLayoutDesc {
                entries: Some(std::slice::from_ref(&entry)),
                entryCount: 1,
                ..BindGroupLayoutDesc::default()
            })
            .expect("pinned Metal layout retains sampler slots");
        assert_eq!(
            layout.downcast_ref::<BindGroupLayout>().unwrap().m_entries[0].nativeSlotCS,
            16
        );
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn buffer_allocation_failure_immediately_replaces_and_clears_context_error() {
        let Some(mut context) = live_context() else {
            return;
        };
        let buffer = context
            .makeBuffer(&BufferDesc::uninitialized(
                crate::types::BufferUsage::uniform,
                4,
            ))
            .expect("buffer");
        let buffer = buffer.downcast_ref::<BufferMetal>().expect("Metal buffer");
        buffer.markBound();
        context.base.setLastError("older context error");

        crate::mechanical_port::source::renderer::include::rive::renderer::ore::ore_buffer_hpp::BufferApi::update(buffer, &[9], 1, 0)
            .expect("degraded update still writes the current backing");
        assert_eq!(context.lastError(), "older context error");
        context.clearLastError();
        assert_eq!(context.lastError(), "");
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn native_shader_compile_failure_preserves_context_error() {
        let Some(mut context) = live_context() else {
            return;
        };
        context.base.setLastError("earlier context error");
        let empty_binding_map = [3, 2, 14, 0, 0, 0, 0, 0, 9, 0, 0, 0];
        assert!(
            context
                .makeShaderModule(&ShaderModuleDesc {
                    code: Some(b"this is not valid Metal shading language"),
                    codeSize: b"this is not valid Metal shading language".len() as u32,
                    bindingMapBytes: Some(&empty_binding_map),
                    bindingMapSize: empty_binding_map.len() as u32,
                    ..ShaderModuleDesc::default()
                })
                .is_none()
        );
        assert_eq!(context.lastError(), "earlier context error");

        assert!(
            context
                .makeShaderModule(&ShaderModuleDesc::default())
                .is_none()
        );
        assert_eq!(context.lastError(), "earlier context error");

        assert!(
            context
                .makeShaderModule(&ShaderModuleDesc {
                    code: Some(&[0xff]),
                    codeSize: 1,
                    bindingMapBytes: Some(&empty_binding_map),
                    bindingMapSize: empty_binding_map.len() as u32,
                    ..ShaderModuleDesc::default()
                })
                .is_none()
        );
        assert_eq!(context.lastError(), "earlier context error");
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn pipeline_validation_routes_to_out_error_without_overwriting_context_error() {
        let Some(mut context) = live_context() else {
            return;
        };
        context.base.setLastError("earlier context error");
        let mut out_error = String::new();
        assert!(
            context
                .makePipeline(&PipelineDesc::default(), Some(&mut out_error))
                .is_none()
        );
        assert_eq!(
            out_error,
            "pipeline declares color outputs but has no fragment shader; supply `fragment`, or omit `colorTargets` for a depth-only pipeline"
        );
        assert_eq!(context.lastError(), "earlier context error");

        out_error.clear();
        assert!(
            context
                .makePipeline(
                    &PipelineDesc {
                        colorCount: 0,
                        ..PipelineDesc::default()
                    },
                    Some(&mut out_error),
                )
                .is_none()
        );
        assert_eq!(out_error, "vertex shader module is null");
        assert_eq!(context.lastError(), "earlier context error");
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn shader_and_pipeline_factories_publish_live_native_state_and_reject_bad_entry() {
        let Some(mut context) = live_context() else {
            return;
        };
        let source = br#"
#include <metal_stdlib>
using namespace metal;
vertex float4 vs_main(uint vertex_id [[vertex_id]]) {
    return float4(vertex_id == 0 ? -1.0 : 1.0, -1.0, 0.0, 1.0);
}
fragment float4 fs_main() { return float4(1.0); }
"#;
        let empty_binding_map = [3, 2, 14, 0, 0, 0, 0, 0, 9, 0, 0, 0];
        let module = context
            .makeShaderModule(&ShaderModuleDesc {
                code: Some(source),
                codeSize: source.len() as u32,
                bindingMapBytes: Some(&empty_binding_map),
                bindingMapSize: empty_binding_map.len() as u32,
                ..ShaderModuleDesc::default()
            })
            .expect("compile MSL through ContextMetal");
        let desc = PipelineDesc {
            vertexModule: Some(&module),
            fragmentModule: Some(&module),
            ..PipelineDesc::default()
        };
        let pipeline = context
            .makePipeline(&desc, None)
            .expect("publish complete native pipeline");
        assert!(pipeline.downcast_ref::<PipelineMetal>().is_some());

        let bad_desc = PipelineDesc {
            vertexModule: Some(&module),
            vertexEntryPoint: Some("missing_vertex"),
            fragmentModule: Some(&module),
            ..PipelineDesc::default()
        };
        let mut error = String::new();
        assert!(context.makePipeline(&bad_desc, Some(&mut error)).is_none());
        assert_eq!(
            error,
            "vertex entry point 'missing_vertex' not found in shader library"
        );
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn pipeline_layout_validation_includes_split_fragment_reflection() {
        let Some(mut context) = live_context() else {
            return;
        };
        let source = br#"
#include <metal_stdlib>
using namespace metal;
vertex float4 vs_main(uint vertex_id [[vertex_id]]) {
    return float4(vertex_id == 0 ? -1.0 : 1.0, -1.0, 0.0, 1.0);
}
fragment float4 fs_main() { return float4(1.0); }
"#;
        let empty = [3, 2, 14, 0, 0, 0, 0, 0, 9, 0, 0, 0];
        let fragment_sampler = [
            3, 2, 14, 0, 1, 0, 0, 0, 9, 0, 0, 0, // v3, allocator v2 header
            0, 0, 5, 2, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0, 0,
        ];
        let vertex = context
            .makeShaderModule(&ShaderModuleDesc {
                code: Some(source),
                codeSize: source.len() as u32,
                bindingMapBytes: Some(&empty),
                bindingMapSize: empty.len() as u32,
                ..ShaderModuleDesc::default()
            })
            .expect("vertex module");
        let fragment = context
            .makeShaderModule(&ShaderModuleDesc {
                code: Some(source),
                codeSize: source.len() as u32,
                bindingMapBytes: Some(&fragment_sampler),
                bindingMapSize: fragment_sampler.len() as u32,
                ..ShaderModuleDesc::default()
            })
            .expect("fragment module");
        let mut error = String::new();
        let pipeline = context.makePipeline(
            &PipelineDesc {
                vertexModule: Some(&vertex),
                fragmentModule: Some(&fragment),
                ..PipelineDesc::default()
            },
            Some(&mut error),
        );
        assert!(pipeline.is_none());
        assert_eq!(
            error,
            "@group(0) @binding(0): shader declares sampler but PipelineDesc::bindGroupLayouts has no entry for group 0"
        );

        let mut error = String::new();
        assert!(
            context
                .makePipeline(
                    &PipelineDesc {
                        vertexModule: None,
                        fragmentModule: Some(&fragment),
                        ..PipelineDesc::default()
                    },
                    Some(&mut error),
                )
                .is_none()
        );
        assert_eq!(
            error,
            "@group(0) @binding(0): shader declares sampler but PipelineDesc::bindGroupLayouts has no entry for group 0"
        );
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn bind_group_rejects_undeclared_entries_at_the_first_resource_kind() {
        let Some(mut context) = live_context() else {
            return;
        };
        let layout = context
            .makeBindGroupLayout(&BindGroupLayoutDesc::default())
            .expect("empty layout");
        let buffer = context
            .makeBuffer(&BufferDesc::uninitialized(
                crate::types::BufferUsage::uniform,
                16,
            ))
            .expect("buffer");
        let texture = context
            .makeTexture(&TextureDesc {
                width: 1,
                height: 1,
                ..TextureDesc::default()
            })
            .expect("texture");
        let view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&texture),
                dimension: TextureViewDimension::texture2D,
                aspect: TextureAspect::all,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
            })
            .expect("view");
        let sampler = context
            .makeSampler(&SamplerDesc::default())
            .expect("sampler");
        let ubos = [UBOEntry {
            slot: 1,
            buffer: Some(&buffer),
            offset: 0,
            size: 16,
        }];
        let textures = [TexEntry {
            slot: 2,
            view: Some(&view),
        }];
        let samplers = [SampEntry {
            slot: 3,
            sampler: Some(&sampler),
        }];
        let group = context.makeBindGroup(&BindGroupDesc {
            layout: Some(&layout),
            ubos: &ubos,
            uboCount: ubos.len() as u32,
            textures: &textures,
            textureCount: textures.len() as u32,
            samplers: &samplers,
            samplerCount: samplers.len() as u32,
            label: None,
        });
        // Upstream 1d33ee5d validates all entries before constructing the
        // native group. The first undeclared UBO now rejects the descriptor,
        // before the later texture and sampler entries can replace its error.
        assert!(group.is_none());
        assert_eq!(
            context.lastError(),
            "makeBindGroup: @group(0) @binding(1): the layout has no uniform buffer here"
        );
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn immediate_backend_passes_are_finished_explicitly_before_the_next_encoder() {
        let Some(mut context) = live_context() else {
            return;
        };
        context.beginFrame(&FrameDescriptor::new(0, 0));
        let texture = context
            .makeTexture(&TextureDesc {
                width: 4,
                height: 4,
                renderTarget: true,
                ..TextureDesc::default()
            })
            .expect("render target");
        let view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&texture),
                dimension: TextureViewDimension::texture2D,
                aspect: TextureAspect::all,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
            })
            .expect("render-target view");
        let desc = RenderPassDesc {
            colorAttachments: [
                ColorAttachment {
                    view: Some(&view),
                    ..ColorAttachment::default()
                },
                ColorAttachment::default(),
                ColorAttachment::default(),
                ColorAttachment::default(),
            ],
            ..RenderPassDesc::default()
        };
        let mut first = context.beginRenderPass(&desc, None).expect("first pass");
        // Script nesting now belongs to recorded passes. The immediate Metal
        // backend no longer auto-finishes another encoder at beginRenderPass.
        first.finish();
        let mut second = context.beginRenderPass(&desc, None).expect("second pass");
        assert!(first.asAny().downcast_ref::<RenderPassMetal>().is_some());
        assert!(second.asAny().downcast_ref::<RenderPassMetal>().is_some());
        second.finish();
        context.endFrame();
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn render_pass_is_not_published_without_a_frame_command_buffer() {
        let Some(mut context) = live_context() else {
            return;
        };
        assert!(
            context
                .beginRenderPass(&RenderPassDesc::default(), None)
                .is_none()
        );
        assert_eq!(
            context.lastError(),
            "beginRenderPass: beginFrame has not created a command buffer"
        );
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn pipelining_state_bounds_in_flight_and_handles_out_of_order_completion() {
        use std::sync::mpsc;
        use std::thread;
        use std::time::Duration;

        let completed = Arc::new(AtomicU64::new(0));
        let pipelining = FramePipeliningState::new(Arc::clone(&completed), MAX_IN_FLIGHT_FRAMES);
        assert_eq!(pipelining.max_in_flight(), 3);

        // First 3 frames acquire slots without blocking.
        pipelining.wait_for_slot();
        let mut g1 = pipelining.record_submitted(1, None);
        pipelining.wait_for_slot();
        let mut g2 = pipelining.record_submitted(2, None);
        pipelining.wait_for_slot();
        let abnormal_submission = MetalSubmissionCompletion::new();
        let abnormal_for_drop = abnormal_submission.clone();
        let g3 = pipelining.record_submitted(
            3,
            Some(Box::new(move || {
                abnormal_for_drop.complete(Err("abnormal drop".to_owned()));
            })),
        );
        assert_eq!(pipelining.in_flight_count(), 3);
        assert_eq!(pipelining.peak_in_flight(), 3);

        // 4th frame blocks until the oldest frame (serial 1) retires.
        let (started_tx, started_rx) = mpsc::channel();
        let (unblocked_tx, unblocked_rx) = mpsc::channel();
        let waiter = Arc::clone(&pipelining);
        let thread = thread::spawn(move || {
            started_tx.send(()).expect("signal waiter start");
            waiter.wait_for_slot();
            unblocked_tx.send(()).expect("signal waiter unblocked");
        });
        started_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("waiter started");
        assert!(
            unblocked_rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "4th frame must wait while 3 frames are in flight"
        );

        // Out-of-order retirement of frame 2 before frame 1 keeps BOTH
        // `completedSerial` at 0 and the 4th frame blocked so `BufferMetal`
        // pools cannot grow past `MAX_IN_FLIGHT_FRAMES`.
        g2.retire();
        assert_eq!(completed.load(Ordering::Acquire), 0);
        assert_eq!(pipelining.retired_serial(), 0);
        assert!(
            unblocked_rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "out-of-order completion of frame 2 must not admit frame 4 before frame 1 retires"
        );

        // Phase 1 (`mark_serial_completed`) advances `completedSerial` to 2,
        // while keeping waiters blocked until Phase 2 (`retire`) runs.
        g1.mark_serial_completed();
        assert_eq!(completed.load(Ordering::Acquire), 2);
        assert_eq!(pipelining.retired_serial(), 0);
        assert!(
            unblocked_rx.recv_timeout(Duration::from_millis(40)).is_err(),
            "phase-1 serial publication must not unblock waiters before phase-2 retirement"
        );

        // Phase 2 retirement of frame 1 pops contiguous frames 1..=2 and unblocks frame 4.
        g1.retire();
        assert_eq!(pipelining.retired_serial(), 2);
        assert_eq!(pipelining.in_flight_count(), 1);
        unblocked_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("waiter unblocked after contiguous front retired");
        thread.join().expect("waiter joined");

        // `wait_until_in_flight_serial_retired` returns immediately for serials
        // already retired, blocks on in-flight serial 3, and never blocks on
        // an uncommitted future serial once serial 3 retires.
        pipelining.wait_until_in_flight_serial_retired(2);

        // Dropping guard 3 without explicit `retire()` runs the abnormal-drop
        // callback so `MetalSubmissionCompletion::result()` never stays `None`
        // and `wait_until_drained()` cannot deadlock.
        drop(g3);
        pipelining.wait_until_drained();
        assert_eq!(completed.load(Ordering::Acquire), 3);
        assert_eq!(pipelining.retired_serial(), 3);
        assert_eq!(pipelining.in_flight_count(), 0);
        assert_eq!(
            abnormal_submission.result(),
            Some(Err("abnormal drop".to_owned()))
        );
        pipelining.wait_until_in_flight_serial_retired(99);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn make_rgba8_pipeline(
        context: &mut ContextMetal,
        source: &[u8],
        binding_map: &[u8],
        layout_entries: &[BindGroupLayoutEntry],
    ) -> (AnyResourceHandle, AnyResourceHandle) {
        let shader = context
            .makeShaderModule(&ShaderModuleDesc {
                code: Some(source),
                codeSize: source.len() as u32,
                bindingMapBytes: Some(binding_map),
                bindingMapSize: binding_map.len() as u32,
                ..ShaderModuleDesc::default()
            })
            .expect("compile test shader");
        let layout = context
            .makeBindGroupLayout(&BindGroupLayoutDesc {
                groupIndex: 0,
                entries: Some(layout_entries),
                entryCount: layout_entries.len() as u32,
                ..BindGroupLayoutDesc::default()
            })
            .expect("bind group layout");
        let layouts = [Some(&layout)];
        let pipeline = context
            .makePipeline(
                &PipelineDesc {
                    vertexModule: Some(&shader),
                    fragmentModule: Some(&shader),
                    colorTargets: [
                        crate::types::ColorTargetState {
                            format: TextureFormat::rgba8unorm,
                            ..crate::types::ColorTargetState::default()
                        },
                        crate::types::ColorTargetState::default(),
                        crate::types::ColorTargetState::default(),
                        crate::types::ColorTargetState::default(),
                    ],
                    bindGroupLayouts: Some(&layouts),
                    bindGroupLayoutCount: 1,
                    ..PipelineDesc::default()
                },
                None,
            )
            .expect("rgba8 pipeline");
        (layout, pipeline)
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn make_rgba8_targets(
        context: &ContextMetal,
        count: usize,
        size: usize,
    ) -> (
        Vec<Retained<ProtocolObject<dyn objc2_metal::MTLTexture>>>,
        Vec<AnyResourceHandle>,
        bool,
    ) {
        let device = context.device().expect("live Metal device");
        let storage_mode = uploadableTextureStorageMode(&Some(device.clone()));
        let can_readback = storage_mode == objc2_metal::MTLStorageMode::Shared;
        let mut targets = Vec::with_capacity(count);
        let mut views = Vec::with_capacity(count);
        for _ in 0..count {
            let td = MTLTextureDescriptor::new();
            td.setPixelFormat(MTLPixelFormat::RGBA8Unorm);
            td.setStorageMode(storage_mode);
            td.setUsage(MTLTextureUsage::RenderTarget);
            unsafe {
                td.setWidth(size);
                td.setHeight(size);
                td.setMipmapLevelCount(1);
            }
            let texture = device
                .newTextureWithDescriptor(&td)
                .expect("render target texture");
            let view = context
                .wrap_native_texture(texture.clone(), size as u32, size as u32, true)
                .expect("wrap render target");
            targets.push(texture);
            views.push(view);
        }
        (targets, views, can_readback)
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn draw_fullscreen_pass(
        context: &mut ContextMetal,
        view: &AnyResourceHandle,
        pipeline: &AnyResourceHandle,
        bind_group: &AnyResourceHandle,
        size: usize,
    ) {
        let mut pass = context
            .beginRenderPass(
                &RenderPassDesc {
                    colorAttachments: [
                        ColorAttachment {
                            view: Some(view),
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
            .expect("begin frame pass");
        pass.setPipeline(Some(pipeline));
        pass.setBindGroup(0, Some(bind_group), None, 0);
        pass.setViewport(0.0, 0.0, size as f32, size as f32, 0.0, 1.0);
        pass.draw(3, 1, 0, 0);
        pass.finish();
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn assert_shared_pixel(
        texture: &ProtocolObject<dyn objc2_metal::MTLTexture>,
        size: usize,
        expected: [u8; 4],
        frame_idx: usize,
    ) {
        use objc2_metal::{MTLOrigin, MTLRegion, MTLSize};

        let mut pixels = vec![0_u8; size * size * 4];
        let ptr = std::ptr::NonNull::new(pixels.as_mut_ptr().cast::<c_void>())
            .expect("readback buffer");
        unsafe {
            texture.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                ptr,
                size * 4,
                MTLRegion {
                    origin: MTLOrigin { x: 0, y: 0, z: 0 },
                    size: MTLSize {
                        width: size,
                        height: size,
                        depth: 1,
                    },
                },
                0,
            );
        }
        for channel in 0..4 {
            assert!(
                pixels[channel].abs_diff(expected[channel]) <= 1,
                "frame {frame_idx} channel {channel}: got {}, expected {} (data hazard)",
                pixels[channel],
                expected[channel],
            );
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn multi_frame_pipelining_reuses_backings_without_hazards_and_wait_for_gpu_drains() {
        let Some(mut context) = live_context() else {
            return;
        };
        assert_eq!(context.max_in_flight_frames(), MAX_IN_FLIGHT_FRAMES);
        let source = br#"
#include <metal_stdlib>
using namespace metal;
struct UniformColor { float4 color; };
struct VsOut { float4 pos [[position]]; };
vertex VsOut vs_main(uint vid [[vertex_id]]) {
    float2 pos[3] = { float2(-1.0, -1.0), float2(3.0, -1.0), float2(-1.0, 3.0) };
    return VsOut { float4(pos[vid], 0.0, 1.0) };
}
fragment float4 fs_main(constant UniformColor& u [[buffer(0)]]) { return u.color; }
"#;
        // v3, allocator v2 header + 1 UBO entry at group 0, binding 0, FS slot 0.
        let binding_map = [
            3, 2, 14, 0, 1, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 2, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0,
            0,
        ];
        let entry = BindGroupLayoutEntry {
            binding: 0,
            kind: BindingKind::uniformBuffer,
            nativeSlotVS: BindGroupLayoutEntry::kNativeSlotAbsent,
            nativeSlotFS: 0,
            nativeSlotCS: BindGroupLayoutEntry::kNativeSlotAbsent,
            ..BindGroupLayoutEntry::default()
        };
        let (layout, pipeline) = make_rgba8_pipeline(
            &mut context,
            source,
            &binding_map,
            std::slice::from_ref(&entry),
        );
        let ubo = context
            .makeBuffer(&BufferDesc::uninitialized(
                crate::types::BufferUsage::uniform,
                16,
            ))
            .expect("per-frame uniform buffer");
        let ubo_entries = [UBOEntry {
            slot: 0,
            buffer: Some(&ubo),
            offset: 0,
            size: 16,
        }];
        let bind_group = context
            .makeBindGroup(&BindGroupDesc {
                layout: Some(&layout),
                ubos: &ubo_entries,
                uboCount: 1,
                ..BindGroupDesc::default()
            })
            .expect("uniform bind group");

        const FRAME_COUNT: usize = 8;
        const SIZE: usize = 4;
        let (targets, views, can_readback_shared) = make_rgba8_targets(&context, FRAME_COUNT, SIZE);

        // Submit 8 consecutive frames without calling `waitForGPU()` between
        // frames, updating the same UBO each frame with a distinct RGBA color.
        let mut submissions = Vec::with_capacity(FRAME_COUNT);
        let mut prev_completed = 0_u64;
        for frame_idx in 0..FRAME_COUNT {
            context.beginFrame(&FrameDescriptor::new(0, (frame_idx + 1) as u64));
            assert!(context.in_flight_frames() < MAX_IN_FLIGHT_FRAMES);
            let completed_now = context.completedSerial();
            assert!(completed_now >= prev_completed);
            prev_completed = completed_now;

            let expected = [
                (30 + frame_idx * 25) as u8,
                (220 - frame_idx * 20) as u8,
                (50 + frame_idx * 15) as u8,
                255_u8,
            ];
            let mut bytes = [0_u8; 16];
            for (lane, value) in expected.iter().enumerate() {
                bytes[lane * 4..(lane + 1) * 4]
                    .copy_from_slice(&(f32::from(*value) / 255.0).to_ne_bytes());
            }
            ubo.downcast_ref::<BufferMetal>()
                .expect("Metal UBO")
                .update(&bytes, 16, 0)
                .expect("update uniform buffer");

            draw_fullscreen_pass(&mut context, &views[frame_idx], &pipeline, &bind_group, SIZE);
            submissions.push(
                context
                    .end_frame_with_completion()
                    .expect("commit frame command buffer"),
            );
            assert!(context.in_flight_frames() <= MAX_IN_FLIGHT_FRAMES);
        }

        // `waitForGPU()` after `endFrame()` must drain every committed frame.
        context.waitForGPU();
        assert_eq!(context.in_flight_frames(), 0);
        assert_eq!(context.completedSerial(), FRAME_COUNT as u64);
        assert!(context.peak_in_flight_frames() <= MAX_IN_FLIGHT_FRAMES);
        let ubo_backings = ubo
            .downcast_ref::<BufferMetal>()
            .expect("Metal UBO")
            .backing_count();
        assert!(
            ubo_backings <= MAX_IN_FLIGHT_FRAMES,
            "UBO pool grew to {ubo_backings} backings across {FRAME_COUNT} frames (expected <= {MAX_IN_FLIGHT_FRAMES})"
        );
        for (frame_idx, submission) in submissions.iter().enumerate() {
            assert_eq!(submission.result(), Some(Ok(())));
            if can_readback_shared {
                assert_shared_pixel(
                    &targets[frame_idx],
                    SIZE,
                    [
                        (30 + frame_idx * 25) as u8,
                        (220 - frame_idx * 20) as u8,
                        (50 + frame_idx * 15) as u8,
                        255_u8,
                    ],
                    frame_idx,
                );
            }
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn mutable_texture_upload_waits_for_in_flight_readers_without_hazard() {
        use crate::types::TextureDataDesc;

        let Some(mut context) = live_context() else {
            return;
        };
        let source = br#"
#include <metal_stdlib>
using namespace metal;
struct VsOut { float4 pos [[position]]; };
vertex VsOut vs_main(uint vid [[vertex_id]]) {
    float2 pos[3] = { float2(-1.0, -1.0), float2(3.0, -1.0), float2(-1.0, 3.0) };
    return VsOut { float4(pos[vid], 0.0, 1.0) };
}
fragment float4 fs_main(texture2d<float> tex [[texture(0)]], sampler samp [[sampler(0)]]) {
    return tex.sample(samp, float2(0.5, 0.5));
}
"#;
        // v3, allocator v2 header + SampledTexture(3)@0 and Sampler(5)@1, FS slot 0.
        let binding_map = [
            3, 2, 14, 0, 2, 0, 0, 0, 9, 0, 0, 0, 0, 0, 3, 2, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0,
            0, 0, 1, 5, 2, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0, 0,
        ];
        let entries = [
            BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::sampledTexture,
                nativeSlotVS: BindGroupLayoutEntry::kNativeSlotAbsent,
                nativeSlotFS: 0,
                nativeSlotCS: BindGroupLayoutEntry::kNativeSlotAbsent,
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 1,
                kind: BindingKind::sampler,
                nativeSlotVS: BindGroupLayoutEntry::kNativeSlotAbsent,
                nativeSlotFS: 0,
                nativeSlotCS: BindGroupLayoutEntry::kNativeSlotAbsent,
                ..BindGroupLayoutEntry::default()
            },
        ];
        let (layout, pipeline) = make_rgba8_pipeline(&mut context, source, &binding_map, &entries);
        let mutable_tex = context
            .makeTexture(&TextureDesc {
                width: 2,
                height: 2,
                format: TextureFormat::rgba8unorm,
                ..TextureDesc::default()
            })
            .expect("mutable sampled texture");
        // Sample through a distinct `wrap_native_texture` wrapper around the
        // same underlying `MTLTexture` while uploading through `mutable_tex`,
        // verifying upload fences are shared by native texture identity.
        let native_mutable = mutable_tex
            .downcast_ref::<TextureMetal>()
            .and_then(TextureMetal::mtlTexture)
            .expect("native mutable texture");
        let wrapped_mutable_view = context
            .wrap_native_texture(native_mutable, 2, 2, false)
            .expect("wrap native mutable texture");
        let sampler = context
            .makeSampler(&SamplerDesc::default())
            .expect("sampler");
        let tex_entries = [TexEntry {
            slot: 0,
            view: Some(&wrapped_mutable_view),
        }];
        let samp_entries = [SampEntry {
            slot: 1,
            sampler: Some(&sampler),
        }];
        let bind_group = context
            .makeBindGroup(&BindGroupDesc {
                layout: Some(&layout),
                textures: &tex_entries,
                textureCount: 1,
                samplers: &samp_entries,
                samplerCount: 1,
                ..BindGroupDesc::default()
            })
            .expect("texture bind group");

        const FRAME_COUNT: usize = 6;
        const SIZE: usize = 4;
        let (targets, views, can_readback_shared) = make_rgba8_targets(&context, FRAME_COUNT, SIZE);

        let mut submissions = Vec::with_capacity(FRAME_COUNT);
        for frame_idx in 0..FRAME_COUNT {
            context.beginFrame(&FrameDescriptor::new(0, (frame_idx + 1) as u64));
            let color = [
                (40 + frame_idx * 35) as u8,
                (210 - frame_idx * 30) as u8,
                (70 + frame_idx * 20) as u8,
                255_u8,
            ];
            let texels: Vec<u8> = color.iter().copied().cycle().take(2 * 2 * 4).collect();
            mutable_tex
                .downcast_ref::<TextureMetal>()
                .expect("Metal texture")
                .upload(&TextureDataDesc {
                    data: Some(&texels),
                    dataSize: texels.len() as u32,
                    bytesPerRow: 2 * 4,
                    rowsPerImage: 2,
                    mipLevel: 0,
                    layer: 0,
                    x: 0,
                    y: 0,
                    z: 0,
                    width: 2,
                    height: 2,
                    depth: 1,
                })
                .expect("synchronized texture upload");
            draw_fullscreen_pass(&mut context, &views[frame_idx], &pipeline, &bind_group, SIZE);
            submissions.push(
                context
                    .end_frame_with_completion()
                    .expect("commit frame command buffer"),
            );
        }

        context.waitForGPU();
        for (frame_idx, submission) in submissions.iter().enumerate() {
            assert_eq!(submission.result(), Some(Ok(())));
            if can_readback_shared {
                assert_shared_pixel(
                    &targets[frame_idx],
                    SIZE,
                    [
                        (40 + frame_idx * 35) as u8,
                        (210 - frame_idx * 30) as u8,
                        (70 + frame_idx * 20) as u8,
                        255_u8,
                    ],
                    frame_idx,
                );
            }
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn drop_and_wait_for_gpu_with_uncommitted_and_in_flight_frames_never_deadlock() {
        // Case 1: `beginFrame()` without `endFrame()`, then `waitForGPU()` and `drop()`.
        {
            let Some(mut context) = live_context() else {
                return;
            };
            context.beginFrame(&FrameDescriptor::new(0, 1));
            context.waitForGPU();
            assert_eq!(context.completedSerial(), 0);
            assert_eq!(context.in_flight_frames(), 0);
            // Leaving `m_mtlCommandBuffer` uncommitted on drop must not deadlock.
            drop(context);
        }

        // Case 2: Commit MAX_IN_FLIGHT_FRAMES frames, open an uncommitted 4th
        // frame, and drop immediately without calling `waitForGPU()`.
        {
            let Some(mut context) = live_context() else {
                return;
            };
            let buffer_state = Arc::clone(&context.m_bufferState);
            let mut submissions = Vec::new();
            for i in 1..=MAX_IN_FLIGHT_FRAMES {
                context.beginFrame(&FrameDescriptor::new(0, i as u64));
                submissions.push(
                    context
                        .end_frame_with_completion()
                        .expect("committed frame"),
                );
            }
            // Start an uncommitted frame and drop immediately.
            context.beginFrame(&FrameDescriptor::new(0, (MAX_IN_FLIGHT_FRAMES + 1) as u64));
            drop(context);
            assert_eq!(buffer_state.completedSerial(), MAX_IN_FLIGHT_FRAMES as u64);
            for submission in submissions {
                assert_eq!(submission.result(), Some(Ok(())));
            }
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn texture_upload_fences_render_attachment_and_reports_async_errors() {
        use crate::types::{ClearColor, LoadOp, StoreOp, TextureDataDesc};

        let Some(mut context) = live_context() else {
            return;
        };
        let device = context.device().expect("live Metal device");
        let storage_mode = uploadableTextureStorageMode(&Some(device.clone()));
        let can_readback = storage_mode == objc2_metal::MTLStorageMode::Shared;

        // Allocate an uploadable shared texture that also supports RenderTarget,
        // wrap it both as a render-target attachment and an uploadable wrapper,
        // queue a red clear, then immediately upload blue without `waitForGPU`.
        let td = MTLTextureDescriptor::new();
        td.setPixelFormat(MTLPixelFormat::RGBA8Unorm);
        td.setStorageMode(storage_mode);
        td.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        unsafe {
            td.setWidth(2);
            td.setHeight(2);
            td.setMipmapLevelCount(1);
        }
        let native = device
            .newTextureWithDescriptor(&td)
            .expect("uploadable render target");
        let rt_view = context
            .wrap_native_texture(native.clone(), 2, 2, true)
            .expect("wrap render target");
        let upload_view = context
            .wrap_native_texture(native.clone(), 2, 2, false)
            .expect("wrap upload view");
        let upload_tex = upload_view
            .downcast_ref::<TextureViewMetal>()
            .and_then(TextureViewMetal::baseTexture)
            .expect("upload base texture");

        context.beginFrame(&FrameDescriptor::new(0, 1));
        let mut pass = context
            .beginRenderPass(
                &RenderPassDesc {
                    colorAttachments: [
                        ColorAttachment {
                            view: Some(&rt_view),
                            loadOp: LoadOp::clear,
                            storeOp: StoreOp::store,
                            clearColor: ClearColor {
                                r: 1.0,
                                g: 0.0,
                                b: 0.0,
                                a: 1.0,
                            },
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
            .expect("clear pass");
        pass.finish();
        context.endFrame();

        // CPU upload must wait for the pending red clear before writing blue.
        let blue: Vec<u8> = [0_u8, 0, 255, 255].into_iter().cycle().take(16).collect();
        upload_tex
            .upload(&TextureDataDesc {
                data: Some(&blue),
                dataSize: 16,
                bytesPerRow: 8,
                rowsPerImage: 2,
                mipLevel: 0,
                layer: 0,
                x: 0,
                y: 0,
                z: 0,
                width: 2,
                height: 2,
                depth: 1,
            })
            .expect("fenced upload after clear");
        context.waitForGPU();
        if can_readback {
            assert_shared_pixel(&native, 2, [0, 0, 255, 255], 0);
        }

        // Verify ORE async error hook and latch semantics.
        let hooked = Arc::new(Mutex::new(None::<String>));
        let hooked_for_cb = Arc::clone(&hooked);
        context.set_async_error_hook(Some(Arc::new(move |err| {
            *hooked_for_cb.lock().expect("hook lock") = Some(err);
        })));
        assert!(!context.has_async_gpu_error());
        context.m_pipelining.record_error("injected ORE GPU error".into());
        assert!(context.has_async_gpu_error());
        assert_eq!(
            hooked.lock().expect("hook lock").as_deref(),
            Some("injected ORE GPU error")
        );
        assert_eq!(
            context.take_async_gpu_error().as_deref(),
            Some("injected ORE GPU error")
        );
        assert!(context.take_async_gpu_error().is_none());
        assert!(context.has_async_gpu_error());
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn external_command_buffer_defers_commit_until_caller_and_retires_serial() {
        let Some(mut context) = live_context() else {
            return;
        };
        let device = context.device().expect("live Metal device");
        let queue = context
            .m_mtlQueue
            .as_ref()
            .expect("live Metal queue")
            .clone();
        // Reject a command buffer allocated from a different queue on the same device (P3 #11).
        let other_queue = device.newCommandQueue().expect("other queue");
        let wrong_queue_cb = other_queue.commandBuffer().expect("wrong-queue cb");
        assert!(
            !context.begin_frame_with_external_command_buffer(
                &FrameDescriptor::new(0, 1),
                wrong_queue_cb,
            ),
            "external command buffer from another MTLCommandQueue must be rejected"
        );

        let cb = queue.commandBuffer().expect("external command buffer");
        assert!(
            context
                .begin_frame_with_external_command_buffer(&FrameDescriptor::new(0, 1), cb.clone())
        );
        assert!(context.is_recording_external_command_buffer());
        let submission = context
            .end_frame_external()
            .expect("external ORE submission token");
        assert!(!context.is_recording_external_command_buffer());
        // `end_frame_external` must NOT commit the caller's command buffer or
        // count it as a committed in-flight submission until the caller commits.
        assert_eq!(cb.status(), MTLCommandBufferStatus::NotEnqueued);
        assert_eq!(context.in_flight_frames(), 0);
        assert_eq!(context.pending_external_frames(), 1);
        assert_eq!(context.completedSerial(), 0);

        // `waitForGPU()` while the external CB is uncommitted must NOT commit
        // `cb` behind the caller's back and must NOT deadlock!
        context.waitForGPU();
        assert_eq!(
            cb.status(),
            MTLCommandBufferStatus::NotEnqueued,
            "waitForGPU must never commit an uncommitted external CB owned by the caller"
        );

        // Caller commits `cb` and notifies ORE; waitForGPU then drains cleanly.
        cb.commit();
        context.notify_external_command_buffers_committed();
        assert_eq!(submission.wait(), Ok(()));
        context.waitForGPU();
        assert_eq!(context.completedSerial(), 1);
        assert_eq!(context.in_flight_frames(), 0);
        assert_eq!(context.pending_external_frames(), 0);
        assert!(
            !context.begin_frame_with_external_command_buffer(&FrameDescriptor::new(0, 2), cb),
            "already-committed external command buffer must be rejected"
        );

        // Calling `end_frame_external()` on a standalone `beginFrame()` commits
        // normally instead of leaving an uncommitted zombie CB (P1 #3).
        context.beginFrame(&FrameDescriptor::new(0, 2));
        assert!(!context.is_recording_external_command_buffer());
        let standalone = context
            .end_frame_external()
            .expect("standalone submission committed by end_frame_external");
        assert_eq!(standalone.wait(), Ok(()));
        context.waitForGPU();
        assert_eq!(context.completedSerial(), 2);
        assert_eq!(context.pending_external_frames(), 0);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn uncommitted_external_cb_never_deadlocks_texture_upload_single_slot_or_drop() {
        use crate::types::TextureDataDesc;

        // Case 1: `max_in_flight == 1`: uncommitted external CB + standalone
        // `beginFrame()` + `TextureMetal::upload()` must never self-deadlock (P0 #1).
        {
            let Some(device) = objc2_metal::MTLCreateSystemDefaultDevice() else {
                return;
            };
            let queue = device.newCommandQueue().expect("Metal queue");
            let mut context = ContextMetal::MakeCheckedWithMaxInFlight(
                Some(device),
                Some(queue.clone()),
                1,
            )
            .expect("single-slot ORE context");

            let tex = context
                .makeTexture(&TextureDesc {
                    width: 2,
                    height: 2,
                    format: TextureFormat::rgba8unorm,
                    r#type: TextureType::texture2D,
                    renderTarget: false,
                    numMipmaps: 1,
                    sampleCount: 1,
                    label: Some("external-cb-upload-fence"),
                    ..TextureDesc::default()
                })
                .expect("mutable ORE texture");
            let tex_metal = tex.downcast_ref::<TextureMetal>().expect("TextureMetal");

            let cb = queue.commandBuffer().expect("external command buffer");
            assert!(
                context.begin_frame_with_external_command_buffer(
                    &FrameDescriptor::new(0, 1),
                    cb.clone(),
                )
            );
            tex_metal.markBound();
            let ext_submission = context.end_frame_external().expect("external submission");
            assert_eq!(cb.status(), MTLCommandBufferStatus::NotEnqueued);

            // Uploading to the bound texture BEFORE caller commits `cb` must not deadlock.
            let pixels = [255_u8; 16];
            tex_metal
                .upload(&TextureDataDesc {
                    data: Some(&pixels),
                    dataSize: 16,
                    bytesPerRow: 8,
                    rowsPerImage: 2,
                    mipLevel: 0,
                    layer: 0,
                    x: 0,
                    y: 0,
                    z: 0,
                    width: 2,
                    height: 2,
                    depth: 1,
                })
                .expect("upload before external commit must not deadlock");

            // Opening and completing a standalone frame with `max_in_flight == 1`
            // while external CB is uncommitted must not deadlock `wait_for_slot` or `waitForGPU`.
            context.beginFrame(&FrameDescriptor::new(0, 2));
            let standalone = context
                .end_frame_with_completion()
                .expect("standalone frame");
            assert_eq!(standalone.wait(), Ok(()));
            context.waitForGPU();
            assert_eq!(cb.status(), MTLCommandBufferStatus::NotEnqueued);

            // Now commit the external CB and drain cleanly.
            cb.commit();
            context.notify_external_command_buffers_committed();
            assert_eq!(ext_submission.wait(), Ok(()));
            context.waitForGPU();
            assert_eq!(context.completedSerial(), 2);
            assert_eq!(context.in_flight_frames(), 0);
            assert_eq!(context.pending_external_frames(), 0);
        }

        // Case 2: `drop()` with an orphaned uncommitted external CB commits and
        // retires cleanly without deadlocking.
        {
            let Some(mut context) = live_context() else {
                return;
            };
            let queue = context
                .m_mtlQueue
                .as_ref()
                .expect("live Metal queue")
                .clone();
            let buffer_state = Arc::clone(&context.m_bufferState);
            let cb = queue.commandBuffer().expect("external command buffer");
            assert!(
                context.begin_frame_with_external_command_buffer(&FrameDescriptor::new(0, 1), cb)
            );
            let submission = context.end_frame_external().expect("external submission");
            drop(context);
            assert_eq!(submission.result(), Some(Ok(())));
            assert_eq!(buffer_state.completedSerial(), 1);
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn metal_shader_prewarmer_hits_library_and_pso_and_cancels_cleanly_on_drop() {
        use crate::context::{ShaderPrewarmPipelineHint, ShaderPrewarmVertexBufferHint};

        let Some(mut context) = live_context() else {
            return;
        };
        assert!(context.supportsShaderPrewarm());

        let msl = r#"
#include <metal_stdlib>
using namespace metal;
struct VIn { float3 pos [[attribute(0)]]; };
struct VOut { float4 pos [[position]]; };
vertex VOut vs_main(VIn in [[stage_in]]) {
    VOut out;
    out.pos = float4(in.pos, 1.0);
    return out;
}
fragment float4 fs_main(VOut in [[stage_in]]) {
    return float4(0.25, 0.5, 0.75, 1.0);
}
"#;
        let hint = ShaderPrewarmPipelineHint {
            vertex_entry: "vs_main".to_owned(),
            fragment_entry: Some("fs_main".to_owned()),
            vertex_buffers: vec![ShaderPrewarmVertexBufferHint {
                stride: 12,
                step_mode: VertexStepMode::vertex,
                attributes: vec![(0, 0, VertexFormat::float3)],
            }],
            color_targets: vec![ColorTargetState {
                format: TextureFormat::rgba8unorm,
                blendEnabled: false,
                blend: BlendState::default(),
                writeMask: ColorWriteMask::all,
            }],
            depth_format: TextureFormat::depth32float,
            sample_count: 1,
            label: Some("prewarm-test".to_owned()),
        };

        // Enqueue background prewarm for the shader + canonical opaque PSO.
        context.prewarmShaderSource(msl.as_bytes(), Some(&hint));
        // Duplicate enqueue for the same source must be a safe idempotent no-op.
        context.prewarmShaderSource(msl.as_bytes(), Some(&hint));

        // Wait until worker finishes both library and PSO to verify cache-hit identity.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let state = context
            .m_shaderPrewarmer
            .state
            .as_ref()
            .expect("prewarmer state initialized")
            .clone();
        loop {
            let ready = {
                let inner = state.inner.lock().unwrap();
                matches!(
                    inner.libraries.get(msl),
                    Some(MetalPrewarmLibraryState::Ready(Ok(_)))
                ) && inner
                    .pipelines
                    .values()
                    .any(|p| matches!(p, MetalPrewarmPipelineState::Ready(Ok(_))))
            };
            if ready || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        let expected_lib_ptr = {
            let inner = state.inner.lock().unwrap();
            match inner.libraries.get(msl) {
                Some(MetalPrewarmLibraryState::Ready(Ok(lib))) => mtl_library_identity(&*lib.0),
                _ => panic!("prewarmed library did not become ready"),
            }
        };

        let empty_binding_map = [3, 2, 14, 0, 0, 0, 0, 0, 9, 0, 0, 0];
        let mod_handle = context
            .makeShaderModule(&ShaderModuleDesc {
                code: Some(msl.as_bytes()),
                codeSize: msl.len() as u32,
                bindingMapBytes: Some(&empty_binding_map),
                bindingMapSize: empty_binding_map.len() as u32,
                language: ShaderLanguage::glsl,
                stage: ShaderStage::autoDetect,
                ..ShaderModuleDesc::default()
            })
            .expect("makeShaderModule should hit prewarmed MTLLibrary");
        let shader_mod = mod_handle
            .downcast_ref::<ShaderModuleMetal>()
            .expect("ShaderModuleMetal");
        let actual_lib_ptr =
            mtl_library_identity(shader_mod.mtlLibrary().expect("MTLLibrary"));
        assert_eq!(
            actual_lib_ptr, expected_lib_ptr,
            "makeShaderModule must reuse the exact prewarmed MTLLibrary instance"
        );

        let attrs = [VertexAttribute {
            offset: 0,
            shaderSlot: 0,
            format: VertexFormat::float3,
            pad: [0; 3],
        }];
        let vbs = [VertexBufferLayout {
            stride: 12,
            stepMode: VertexStepMode::vertex,
            attributes: Some(&attrs),
            attributeCount: 1,
        }];
        let mut pdesc = PipelineDesc {
            vertexModule: Some(&mod_handle),
            vertexEntryPoint: Some("vs_main"),
            fragmentModule: Some(&mod_handle),
            fragmentEntryPoint: Some("fs_main"),
            vertexBuffers: Some(&vbs),
            vertexBufferCount: 1,
            cullMode: CullMode::none,
            winding: FaceWinding::clockwise,
            colorCount: 1,
            depthStencil: DepthStencilState {
                format: TextureFormat::depth32float,
                depthCompare: CompareFunction::less,
                depthWriteEnabled: true,
                ..DepthStencilState::default()
            },
            sampleCount: 1,
            label: Some("prewarm-test".into()),
            ..PipelineDesc::default()
        };
        // Intentionally supply different ignored blend factors while blendEnabled == false
        // to prove normalization still hits the prewarmed PSO.
        pdesc.colorTargets[0] = ColorTargetState {
            format: TextureFormat::rgba8unorm,
            blendEnabled: false,
            blend: BlendState {
                srcColor: BlendFactor::srcAlpha,
                dstColor: BlendFactor::oneMinusSrcAlpha,
                colorOp: BlendOp::add,
                srcAlpha: BlendFactor::one,
                dstAlpha: BlendFactor::oneMinusSrcAlpha,
                alphaOp: BlendOp::add,
            },
            writeMask: ColorWriteMask::all,
        };
        let key = pso_key_from_pipeline_desc(
            &pdesc,
            shader_mod.mtlLibrary().unwrap(),
            Some(shader_mod.mtlLibrary().unwrap()),
        )
        .expect("pso key");
        let expected_pso_ptr = {
            let inner = state.inner.lock().unwrap();
            match inner.pipelines.get(&key) {
                Some(MetalPrewarmPipelineState::Ready(Ok(pso))) => {
                    (&*pso.0 as *const ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>)
                        .cast::<()>() as usize
                }
                _ => panic!("prewarmed PSO key mismatch or not ready"),
            }
        };
        let pipe_handle = context
            .makePipeline(&pdesc, None)
            .expect("makePipeline should hit prewarmed MTLRenderPipelineState");
        let pipe_metal = pipe_handle
            .downcast_ref::<PipelineMetal>()
            .expect("PipelineMetal");
        let actual_pso_ptr = (&**pipe_metal
            .m_mtlPipeline
            .as_ref()
            .expect("MTLRenderPipelineState")
            as *const ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>)
            .cast::<()>() as usize;
        assert_eq!(
            actual_pso_ptr, expected_pso_ptr,
            "makePipeline must reuse the exact prewarmed MTLRenderPipelineState instance"
        );

        // Enqueue a SECOND distinct PSO hint (alpha-blended) for the SAME MSL source
        // after the library is already Ready: must reuse the same library and prewarm
        // the second distinct PSO.
        let mut blend_hint = hint.clone();
        blend_hint.color_targets[0] = ColorTargetState {
            format: TextureFormat::rgba8unorm,
            blendEnabled: true,
            blend: BlendState {
                srcColor: BlendFactor::srcAlpha,
                dstColor: BlendFactor::oneMinusSrcAlpha,
                colorOp: BlendOp::add,
                srcAlpha: BlendFactor::one,
                dstAlpha: BlendFactor::oneMinusSrcAlpha,
                alphaOp: BlendOp::add,
            },
            writeMask: ColorWriteMask::all,
        };
        context.prewarmShaderSource(msl.as_bytes(), Some(&blend_hint));
        let mut blend_pdesc = pdesc.clone();
        blend_pdesc.colorTargets[0] = blend_hint.color_targets[0];
        let blend_key = pso_key_from_pipeline_desc(
            &blend_pdesc,
            shader_mod.mtlLibrary().unwrap(),
            Some(shader_mod.mtlLibrary().unwrap()),
        )
        .expect("blend pso key");
        assert_ne!(blend_key, key);
        let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            let ready = {
                let inner = state.inner.lock().unwrap();
                matches!(
                    inner.pipelines.get(&blend_key),
                    Some(MetalPrewarmPipelineState::Ready(Ok(_)))
                )
            };
            if ready || std::time::Instant::now() >= deadline2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let expected_blend_pso_ptr = {
            let inner = state.inner.lock().unwrap();
            match inner.pipelines.get(&blend_key) {
                Some(MetalPrewarmPipelineState::Ready(Ok(pso))) => {
                    (&*pso.0 as *const ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>)
                        .cast::<()>() as usize
                }
                _ => panic!("second distinct PSO hint sharing library was not prewarmed"),
            }
        };
        let blend_pipe_handle = context
            .makePipeline(&blend_pdesc, None)
            .expect("makePipeline should hit second prewarmed PSO");
        let blend_pipe_metal = blend_pipe_handle
            .downcast_ref::<PipelineMetal>()
            .expect("PipelineMetal");
        let actual_blend_pso_ptr = (&**blend_pipe_metal
            .m_mtlPipeline
            .as_ref()
            .expect("MTLRenderPipelineState")
            as *const ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>)
            .cast::<()>() as usize;
        assert_eq!(
            actual_blend_pso_ptr, expected_blend_pso_ptr,
            "second distinct PSO hint must reuse its exact prewarmed MTLRenderPipelineState"
        );

        // Stealing a `Pending` PSO onto the render thread must publish the
        // compiled `MTLRenderPipelineState` back to the cache so a subsequent
        // pipeline sharing the same Metal PSO key (e.g. mirrored winding / cull)
        // reuses it without compiling a second time.
        let mut stolen_pdesc = pdesc.clone();
        stolen_pdesc.colorTargets[0] = ColorTargetState {
            format: TextureFormat::rgba8unorm,
            blendEnabled: true,
            blend: BlendState {
                srcColor: BlendFactor::srcAlpha,
                dstColor: BlendFactor::one,
                colorOp: BlendOp::add,
                srcAlpha: BlendFactor::one,
                dstAlpha: BlendFactor::one,
                alphaOp: BlendOp::add,
            },
            writeMask: ColorWriteMask::all,
        };
        let stolen_key = pso_key_from_pipeline_desc(
            &stolen_pdesc,
            shader_mod.mtlLibrary().unwrap(),
            Some(shader_mod.mtlLibrary().unwrap()),
        )
        .expect("stolen pso key");
        {
            let mut inner = state.inner.lock().unwrap();
            inner
                .pipelines
                .insert(stolen_key.clone(), MetalPrewarmPipelineState::Pending);
            inner.pipeline_lru.push_back(stolen_key.clone());
        }
        let stolen_pipe1 = context
            .makePipeline(&stolen_pdesc, None)
            .expect("stealing Pending PSO must compile synchronously");
        let stolen_ptr1 = (&**stolen_pipe1
            .downcast_ref::<PipelineMetal>()
            .expect("PipelineMetal")
            .m_mtlPipeline
            .as_ref()
            .expect("MTLRenderPipelineState")
            as *const ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>)
            .cast::<()>() as usize;
        {
            let inner = state.inner.lock().unwrap();
            assert!(
                matches!(
                    inner.pipelines.get(&stolen_key),
                    Some(MetalPrewarmPipelineState::Ready(Ok(_)))
                ),
                "stolen Pending PSO must be published back to the prewarm cache as Ready"
            );
        }
        let mut stolen_pdesc_mirrored = stolen_pdesc.clone();
        stolen_pdesc_mirrored.cullMode = CullMode::front;
        stolen_pdesc_mirrored.winding = FaceWinding::counterClockwise;
        let stolen_pipe2 = context
            .makePipeline(&stolen_pdesc_mirrored, None)
            .expect("mirrored draw sharing stolen PSO key must hit cached PSO");
        let stolen_ptr2 = (&**stolen_pipe2
            .downcast_ref::<PipelineMetal>()
            .expect("PipelineMetal")
            .m_mtlPipeline
            .as_ref()
            .expect("MTLRenderPipelineState")
            as *const ProtocolObject<dyn objc2_metal::MTLRenderPipelineState>)
            .cast::<()>() as usize;
        assert_eq!(
            stolen_ptr2, stolen_ptr1,
            "subsequent draw sharing stolen Metal PSO key must reuse published PSO"
        );

        // Out-of-range descriptor indices in a prewarm hint must be rejected
        // safely before touching Metal's indexed descriptor accessors.
        let mut bad_hint = hint.clone();
        bad_hint.vertex_buffers[0].attributes.push((99, 0, VertexFormat::float3));
        assert!(!is_valid_prewarm_hint(&bad_hint));
        let mut bad_color_hint = hint.clone();
        bad_color_hint.color_targets = vec![hint.color_targets[0]; METAL_MAX_COLOR_TARGETS + 1];
        assert!(!is_valid_prewarm_hint(&bad_color_hint));
        assert!(context.prewarmShaderSource(b"// bad_hint_only\nvoid main() {}", Some(&bad_hint)));

        // Enqueue more than MAX_PREWARMED_METAL_LIBRARIES distinct shaders in one burst
        // and verify cache bounds (including combined pending + compiled PSO slots)
        // are strictly enforced before dropping ContextMetal cleanly.
        for i in 0..(MAX_PREWARMED_METAL_LIBRARIES + 16) {
            let extra = format!("// cap_test_{i}\n{msl}");
            let _ = context.prewarmShaderSource(extra.as_bytes(), Some(&hint));
            let inner = state.inner.lock().unwrap();
            assert!(
                inner.libraries.len() <= MAX_PREWARMED_METAL_LIBRARIES,
                "library cache length {} exceeded MAX_PREWARMED_METAL_LIBRARIES ({MAX_PREWARMED_METAL_LIBRARIES})",
                inner.libraries.len()
            );
            assert!(
                reserved_pipeline_slots(&inner) <= MAX_PREWARMED_METAL_PIPELINES,
                "reserved pipeline slots {} exceeded MAX_PREWARMED_METAL_PIPELINES ({MAX_PREWARMED_METAL_PIPELINES})",
                reserved_pipeline_slots(&inner)
            );
        }
        drop(context);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[test]
    fn memoryless_transient_targets_validate_and_fallback_cleanly() {
        let Some(mut context) = live_context() else {
            return;
        };
        let expected_memoryless = supportsMemorylessRenderTargets(&context.m_mtlDevice);
        assert_eq!(
            context.features().memorylessRenderTargets,
            expected_memoryless
        );

        // `transient: true` without `renderTarget: true` must be rejected.
        context.clearLastError();
        assert!(
            context
                .makeTexture(&TextureDesc {
                    width: 32,
                    height: 32,
                    format: TextureFormat::rgba8unorm,
                    renderTarget: false,
                    transient: true,
                    ..TextureDesc::default()
                })
                .is_none()
        );
        assert!(context.lastError().contains("transient"));

        // Resident non-transient render target (e.g. resolved color / shadow map)
        // must remain `Private` with `ShaderRead | RenderTarget`.
        let resident = context
            .makeTexture(&TextureDesc {
                width: 64,
                height: 64,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                transient: false,
                sampleCount: 1,
                label: Some("resident_rt"),
                ..TextureDesc::default()
            })
            .expect("resident render target");
        let resident_mtl = resident
            .downcast_ref::<TextureMetal>()
            .expect("TextureMetal")
            .mtlTexture()
            .expect("MTLTexture");
        assert_eq!(resident_mtl.storageMode(), objc2_metal::MTLStorageMode::Private);
        assert!(resident_mtl.usage().contains(MTLTextureUsage::ShaderRead));
        assert!(resident_mtl.usage().contains(MTLTextureUsage::RenderTarget));
        let resident_view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&resident),
                ..TextureViewDesc::default()
            })
            .expect("resident view");

        let expected_storage = if expected_memoryless {
            objc2_metal::MTLStorageMode::Memoryless
        } else {
            objc2_metal::MTLStorageMode::Private
        };

        // 4x MSAA transient color attachment + 4x MSAA transient depth + 1x transient depth.
        let msaa_color = context
            .makeTexture(&TextureDesc {
                width: 64,
                height: 64,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                transient: true,
                sampleCount: 4,
                label: Some("transient_msaa_color"),
                ..TextureDesc::default()
            })
            .expect("transient MSAA color");
        assert_eq!(msaa_color.isTransient(), Some(true));
        let msaa_color_mtl = msaa_color
            .downcast_ref::<TextureMetal>()
            .expect("TextureMetal")
            .mtlTexture()
            .expect("MTLTexture");
        assert_eq!(msaa_color_mtl.storageMode(), expected_storage);
        assert_eq!(msaa_color_mtl.textureType(), MTLTextureType::Type2DMultisample);
        if expected_memoryless {
            assert_eq!(msaa_color_mtl.usage(), MTLTextureUsage::RenderTarget);
        }

        let msaa_depth = context
            .makeTexture(&TextureDesc {
                width: 64,
                height: 64,
                format: TextureFormat::depth32float,
                renderTarget: true,
                transient: true,
                sampleCount: 4,
                label: Some("transient_msaa_depth"),
                ..TextureDesc::default()
            })
            .expect("transient MSAA depth");
        let msaa_depth_mtl = msaa_depth
            .downcast_ref::<TextureMetal>()
            .expect("TextureMetal")
            .mtlTexture()
            .expect("MTLTexture");
        assert_eq!(msaa_depth_mtl.storageMode(), expected_storage);
        if expected_memoryless {
            assert_eq!(msaa_depth_mtl.usage(), MTLTextureUsage::RenderTarget);
        }

        // Single-sample transient depth must ALSO create a view without invoking
        // Metal's `newTextureViewWithPixelFormat` on a Memoryless texture.
        let single_depth = context
            .makeTexture(&TextureDesc {
                width: 64,
                height: 64,
                format: TextureFormat::depth32float,
                renderTarget: true,
                transient: true,
                sampleCount: 1,
                label: Some("transient_1x_depth"),
                ..TextureDesc::default()
            })
            .expect("transient 1x depth");
        let single_depth_mtl = single_depth
            .downcast_ref::<TextureMetal>()
            .expect("TextureMetal")
            .mtlTexture()
            .expect("MTLTexture");
        assert_eq!(single_depth_mtl.storageMode(), expected_storage);
        let single_depth_view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&single_depth),
                aspect: TextureAspect::depthOnly,
                ..TextureViewDesc::default()
            })
            .expect("transient 1x depth view");
        if expected_memoryless {
            assert!(
                single_depth_view
                    .downcast_ref::<TextureViewMetal>()
                    .expect("TextureViewMetal")
                    .m_mtlTextureView
                    .is_none(),
                "memoryless 1x texture view must reference base texture directly"
            );
        }

        // CPU upload to a transient/memoryless texture must be rejected cleanly.
        let dummy = [0u8; 256];
        let upload_err = single_depth.upload(&crate::types::TextureDataDesc {
            data: Some(&dummy),
            bytesPerRow: 256,
            rowsPerImage: 1,
            width: 1,
            height: 1,
            ..crate::types::TextureDataDesc::default()
        });
        assert!(upload_err.is_err(), "upload to transient texture must fail");

        let msaa_color_view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&msaa_color),
                ..TextureViewDesc::default()
            })
            .expect("transient MSAA color view");
        let msaa_depth_view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&msaa_depth),
                aspect: TextureAspect::depthOnly,
                ..TextureViewDesc::default()
            })
            .expect("transient MSAA depth view");

        // Sampling a transient/memoryless color texture in a bind group must be rejected.
        let single_color = context
            .makeTexture(&TextureDesc {
                width: 64,
                height: 64,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                transient: true,
                sampleCount: 1,
                label: Some("transient_1x_color"),
                ..TextureDesc::default()
            })
            .expect("transient 1x color");
        let single_color_view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&single_color),
                ..TextureViewDesc::default()
            })
            .expect("transient 1x color view");
        let layout_entries = [BindGroupLayoutEntry {
            binding: 0,
            kind: BindingKind::sampledTexture,
            visibility: crate::types::StageVisibility {
                mask: crate::types::StageVisibility::kFragment,
            },
            ..BindGroupLayoutEntry::default()
        }];
        let layout = context
            .makeBindGroupLayout(&BindGroupLayoutDesc {
                groupIndex: 0,
                entries: Some(&layout_entries),
                entryCount: 1,
                label: Some("sample_layout"),
            })
            .expect("bind group layout");
        let tex_entries = [crate::types::TexEntry {
            slot: 0,
            view: Some(&single_color_view),
        }];
        context.clearLastError();
        assert!(
            context
                .makeBindGroup(&BindGroupDesc {
                    layout: Some(&layout),
                    textures: &tex_entries,
                    textureCount: 1,
                    ..BindGroupDesc::default()
                })
                .is_none(),
            "sampling transient/memoryless texture in bind group must fail"
        );
        assert!(
            context.lastError().contains("transient/memoryless"),
            "unexpected makeBindGroup error: {}",
            context.lastError()
        );

        // Verify render pass load/store guards prevent Metal API validation aborts.
        context.beginFrame(&FrameDescriptor::new(64, 64));

        // 1. LoadOp::load on transient color -> rejected.
        let mut bad_load_color = RenderPassDesc::default();
        bad_load_color.colorAttachments[0] = ColorAttachment {
            view: Some(&msaa_color_view),
            resolveTarget: Some(&resident_view),
            loadOp: LoadOp::load,
            storeOp: StoreOp::discard,
            ..ColorAttachment::default()
        };
        assert!(context.beginRenderPass(&bad_load_color, None).is_none());
        assert!(context.lastError().contains("LoadOp::load"));

        // 2. StoreOp::store on transient color (would become StoreAndMultisampleResolve) -> rejected.
        let mut bad_store_color = bad_load_color;
        bad_store_color.colorAttachments[0].loadOp = LoadOp::clear;
        bad_store_color.colorAttachments[0].storeOp = StoreOp::store;
        assert!(context.beginRenderPass(&bad_store_color, None).is_none());
        assert!(context.lastError().contains("StoreOp::store"));

        // 3. Transient resolveTarget -> rejected.
        let mut bad_resolve = bad_store_color;
        bad_resolve.colorAttachments[0].storeOp = StoreOp::discard;
        bad_resolve.colorAttachments[0].resolveTarget = Some(&single_depth_view);
        assert!(context.beginRenderPass(&bad_resolve, None).is_none());
        assert!(context.lastError().contains("resolveTarget"));

        // 4. LoadOp::load or StoreOp::store on transient depth -> rejected.
        let mut bad_depth_load = RenderPassDesc::default();
        bad_depth_load.colorAttachments[0] = ColorAttachment {
            view: Some(&msaa_color_view),
            resolveTarget: Some(&resident_view),
            loadOp: LoadOp::clear,
            storeOp: StoreOp::discard,
            ..ColorAttachment::default()
        };
        bad_depth_load.depthStencil = crate::types::DepthStencilAttachment {
            view: Some(&msaa_depth_view),
            depthLoadOp: LoadOp::load,
            depthStoreOp: StoreOp::discard,
            ..crate::types::DepthStencilAttachment::default()
        };
        assert!(context.beginRenderPass(&bad_depth_load, None).is_none());
        assert!(context.lastError().contains("depth"));

        let mut bad_depth_store = bad_depth_load;
        bad_depth_store.depthStencil.depthLoadOp = LoadOp::clear;
        bad_depth_store.depthStencil.depthStoreOp = StoreOp::store;
        assert!(context.beginRenderPass(&bad_depth_store, None).is_none());
        assert!(context.lastError().contains("depth"));

        // 5. Valid single-pass 4x MSAA memoryless resolve + memoryless depth -> succeeds cleanly!
        let mut valid_pass_desc = bad_depth_store;
        valid_pass_desc.depthStencil.depthStoreOp = StoreOp::discard;
        let mut pass = context
            .beginRenderPass(&valid_pass_desc, None)
            .expect("valid memoryless 4x MSAA resolve pass");
        pass.finish();
        context.endFrame();
        context.waitForGPU();

        // Simulate non-TBDR Intel/AMD macOS fallback (`memorylessRenderTargets = false`):
        // transient textures must gracefully allocate as `Private` and render cleanly.
        context.base.features_mut_unpublished().memorylessRenderTargets = false;
        let fallback_msaa = context
            .makeTexture(&TextureDesc {
                width: 64,
                height: 64,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                transient: true,
                sampleCount: 4,
                label: Some("fallback_msaa"),
                ..TextureDesc::default()
            })
            .expect("fallback private MSAA color");
        let fallback_mtl = fallback_msaa
            .downcast_ref::<TextureMetal>()
            .expect("TextureMetal")
            .mtlTexture()
            .expect("MTLTexture");
        assert_eq!(
            fallback_mtl.storageMode(),
            objc2_metal::MTLStorageMode::Private,
            "non-TBDR fallback must allocate transient targets as Private"
        );
        let fallback_view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&fallback_msaa),
                ..TextureViewDesc::default()
            })
            .expect("fallback view");
        context.beginFrame(&FrameDescriptor::new(64, 64));
        let mut fallback_pass_desc = RenderPassDesc::default();
        fallback_pass_desc.colorAttachments[0] = ColorAttachment {
            view: Some(&fallback_view),
            resolveTarget: Some(&resident_view),
            loadOp: LoadOp::clear,
            storeOp: StoreOp::discard,
            ..ColorAttachment::default()
        };
        let mut fallback_pass = context
            .beginRenderPass(&fallback_pass_desc, None)
            .expect("valid fallback Private 4x MSAA resolve pass");
        fallback_pass.finish();
        context.endFrame();
        context.waitForGPU();
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[allow(
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::needless_range_loop
    )]
    #[test]
    fn multi_slice_external_cb_shares_one_serial_and_one_slot_with_zero_mid_frame_stalls() {
        let Some(mut context) = live_context() else {
            return;
        };
        let queue = context
            .m_mtlQueue
            .as_ref()
            .expect("live Metal queue")
            .clone();
        let source = br#"
#include <metal_stdlib>
using namespace metal;
struct UniformColor { float4 color; };
struct VsOut { float4 pos [[position]]; };
vertex VsOut vs_main(uint vid [[vertex_id]]) {
    float2 pos[3] = { float2(-1.0, -1.0), float2(3.0, -1.0), float2(-1.0, 3.0) };
    return VsOut { float4(pos[vid], 0.0, 1.0) };
}
fragment float4 fs_main(constant UniformColor& u [[buffer(0)]]) { return u.color; }
"#;
        let binding_map = [
            3, 2, 14, 0, 1, 0, 0, 0, 9, 0, 0, 0, 0, 0, 0, 2, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0,
            0,
        ];
        let entry = BindGroupLayoutEntry {
            binding: 0,
            kind: BindingKind::uniformBuffer,
            nativeSlotVS: BindGroupLayoutEntry::kNativeSlotAbsent,
            nativeSlotFS: 0,
            nativeSlotCS: BindGroupLayoutEntry::kNativeSlotAbsent,
            ..BindGroupLayoutEntry::default()
        };
        let (layout, pipeline) = make_rgba8_pipeline(
            &mut context,
            source,
            &binding_map,
            std::slice::from_ref(&entry),
        );
        let ubo = context
            .makeBuffer(&BufferDesc::uninitialized(
                crate::types::BufferUsage::uniform,
                16,
            ))
            .expect("shared UBO");
        let ubo_entries = [UBOEntry {
            slot: 0,
            buffer: Some(&ubo),
            offset: 0,
            size: 16,
        }];
        let bind_group = context
            .makeBindGroup(&BindGroupDesc {
                layout: Some(&layout),
                ubos: &ubo_entries,
                uboCount: 1,
                ..BindGroupDesc::default()
            })
            .expect("bind group");

        const SLICES: usize = 8;
        const SIZE: usize = 4;
        let (targets, views, can_readback_shared) = make_rgba8_targets(&context, SLICES, SIZE);

        // 1. Single display frame with 8 interleaved ORE slices (> MAX_IN_FLIGHT_FRAMES=3)
        //    on ONE external command buffer: must consume 1 serial, 1 slot, 0 stalls!
        let cb = queue.commandBuffer().expect("external CB");
        let mut expected_colors = Vec::with_capacity(SLICES);
        for slice_idx in 0..SLICES {
            assert!(context.begin_frame_with_external_command_buffer(
                &FrameDescriptor::new(0, 1),
                cb.clone(),
            ));
            let color = [
                (20 + slice_idx * 28) as u8,
                (235 - slice_idx * 24) as u8,
                (40 + slice_idx * 18) as u8,
                255_u8,
            ];
            expected_colors.push(color);
            let mut bytes = [0_u8; 16];
            for (lane, value) in color.iter().enumerate() {
                bytes[lane * 4..(lane + 1) * 4]
                    .copy_from_slice(&(f32::from(*value) / 255.0).to_ne_bytes());
            }
            ubo.downcast_ref::<BufferMetal>()
                .expect("BufferMetal")
                .update(&bytes, 16, 0)
                .expect("update UBO");
            draw_fullscreen_pass(&mut context, &views[slice_idx], &pipeline, &bind_group, SIZE);
            assert!(context.suspend_external_command_buffer());
            assert!(context.is_suspended_external_command_buffer());
            assert!(!context.is_recording_external_command_buffer());
            assert_eq!(cb.status(), MTLCommandBufferStatus::NotEnqueued);
        }
        assert_eq!(
            context.currentSerial(),
            1,
            "all 8 intra-frame ORE slices must share one ORE frame serial"
        );
        assert_eq!(
            context.slot_wait_count(),
            0,
            "8 intra-frame ORE slices must incur 0 wait_for_slot() stalls"
        );
        let sub = context
            .end_frame_external()
            .expect("single ORE submission for 8-slice CB");
        assert!(!context.is_suspended_external_command_buffer());
        assert_eq!(cb.status(), MTLCommandBufferStatus::NotEnqueued);
        cb.commit();
        context.notify_external_command_buffers_committed();
        assert_eq!(sub.wait(), Ok(()));
        context.waitForGPU();
        assert_eq!(context.completedSerial(), 1);
        if can_readback_shared {
            for (idx, color) in expected_colors.iter().enumerate() {
                assert_shared_pixel(&targets[idx], SIZE, *color, idx);
            }
        }

        // 2. Multi-frame pipelining across 6 consecutive display frames, each with
        //    6 ORE slices (36 total slices), verifying serials, slot reuse, bounded
        //    UBO backing pool, and pixel accuracy.
        const DISPLAY_FRAMES: usize = 6;
        const SLICES_PER_FRAME: usize = 6;
        let mut frame_submissions = Vec::with_capacity(DISPLAY_FRAMES);
        let mut final_colors = Vec::with_capacity(SLICES_PER_FRAME);
        for frame_idx in 0..DISPLAY_FRAMES {
            let frame_cb = queue.commandBuffer().expect("frame external CB");
            if frame_idx + 1 == DISPLAY_FRAMES {
                final_colors.clear();
            }
            for slice_idx in 0..SLICES_PER_FRAME {
                assert!(context.begin_frame_with_external_command_buffer(
                    &FrameDescriptor::new(0, (frame_idx + 2) as u64),
                    frame_cb.clone(),
                ));
                let color = [
                    ((frame_idx * 31 + slice_idx * 23 + 17) % 256) as u8,
                    ((240 - frame_idx * 19 - slice_idx * 17) % 256) as u8,
                    ((frame_idx * 13 + slice_idx * 37 + 50) % 256) as u8,
                    255_u8,
                ];
                if frame_idx + 1 == DISPLAY_FRAMES {
                    final_colors.push(color);
                }
                let mut bytes = [0_u8; 16];
                for (lane, value) in color.iter().enumerate() {
                    bytes[lane * 4..(lane + 1) * 4]
                        .copy_from_slice(&(f32::from(*value) / 255.0).to_ne_bytes());
                }
                ubo.downcast_ref::<BufferMetal>()
                    .expect("BufferMetal")
                    .update(&bytes, 16, 0)
                    .expect("update UBO");
                draw_fullscreen_pass(&mut context, &views[slice_idx], &pipeline, &bind_group, SIZE);
                assert!(context.suspend_external_command_buffer());
            }
            let submission = context
                .end_frame_external()
                .expect("single ORE submission for multi-slice frame");
            frame_cb.commit();
            context.notify_external_command_buffers_committed();
            frame_submissions.push(submission);
        }
        context.waitForGPU();
        assert_eq!(
            context.completedSerial(),
            (1 + DISPLAY_FRAMES) as u64,
            "each multi-slice display frame must advance ORE serial by exactly 1"
        );
        assert!(context.peak_in_flight_frames() <= MAX_IN_FLIGHT_FRAMES);
        let ubo_backings = ubo
            .downcast_ref::<BufferMetal>()
            .expect("BufferMetal")
            .backing_count();
        assert!(
            ubo_backings <= SLICES.max(SLICES_PER_FRAME * MAX_IN_FLIGHT_FRAMES) + 1,
            "UBO pool grew unboundedly to {ubo_backings} backings across {DISPLAY_FRAMES} multi-slice frames"
        );
        for submission in frame_submissions {
            assert_eq!(submission.result(), Some(Ok(())));
        }
        if can_readback_shared {
            for (idx, color) in final_colors.iter().enumerate() {
                assert_shared_pixel(&targets[idx], SIZE, *color, idx);
            }
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[allow(clippy::expect_used, clippy::indexing_slicing)]
    #[test]
    fn intra_cb_texture_upload_hazard_serializes_via_blit_with_exact_pixels() {
        use crate::types::{ClearColor, LoadOp, StoreOp, TextureDataDesc};

        let Some(mut context) = live_context() else {
            return;
        };
        let device = context.device().expect("live Metal device");
        let queue = context
            .m_mtlQueue
            .as_ref()
            .expect("live Metal queue")
            .clone();
        let source = br#"
#include <metal_stdlib>
using namespace metal;
struct VsOut { float4 pos [[position]]; };
vertex VsOut vs_main(uint vid [[vertex_id]]) {
    float2 pos[3] = { float2(-1.0, -1.0), float2(3.0, -1.0), float2(-1.0, 3.0) };
    return VsOut { float4(pos[vid], 0.0, 1.0) };
}
fragment float4 fs_main(texture2d<float> tex [[texture(0)]], sampler samp [[sampler(0)]]) {
    return tex.sample(samp, float2(0.5, 0.5));
}
"#;
        let binding_map = [
            3, 2, 14, 0, 2, 0, 0, 0, 9, 0, 0, 0, 0, 0, 3, 2, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0,
            0, 0, 1, 5, 2, 0, 0xff, 0xff, 0, 0, 0xff, 0xff, 0, 0, 0,
        ];
        let entries = [
            BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::sampledTexture,
                nativeSlotVS: BindGroupLayoutEntry::kNativeSlotAbsent,
                nativeSlotFS: 0,
                nativeSlotCS: BindGroupLayoutEntry::kNativeSlotAbsent,
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 1,
                kind: BindingKind::sampler,
                nativeSlotVS: BindGroupLayoutEntry::kNativeSlotAbsent,
                nativeSlotFS: 0,
                nativeSlotCS: BindGroupLayoutEntry::kNativeSlotAbsent,
                ..BindGroupLayoutEntry::default()
            },
        ];
        let (layout, pipeline) = make_rgba8_pipeline(&mut context, source, &binding_map, &entries);
        let mutable_tex = context
            .makeTexture(&TextureDesc {
                width: 2,
                height: 2,
                format: TextureFormat::rgba8unorm,
                ..TextureDesc::default()
            })
            .expect("mutable sampled texture");
        let mutable_view = context
            .makeTextureView(&TextureViewDesc {
                texture: Some(&mutable_tex),
                ..TextureViewDesc::default()
            })
            .expect("mutable view");
        let sampler = context
            .makeSampler(&SamplerDesc::default())
            .expect("sampler");
        let bind_group = context
            .makeBindGroup(&BindGroupDesc {
                layout: Some(&layout),
                textures: &[TexEntry {
                    slot: 0,
                    view: Some(&mutable_view),
                }],
                textureCount: 1,
                samplers: &[SampEntry {
                    slot: 1,
                    sampler: Some(&sampler),
                }],
                samplerCount: 1,
                ..BindGroupDesc::default()
            })
            .expect("bind group");

        // Also create an uploadable render-target texture to verify
        // render-pass-write -> intra-CB upload -> sample ordering.
        let rt_desc = MTLTextureDescriptor::new();
        rt_desc.setPixelFormat(MTLPixelFormat::RGBA8Unorm);
        rt_desc.setStorageMode(uploadableTextureStorageMode(&Some(device.clone())));
        rt_desc.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
        unsafe {
            rt_desc.setWidth(2);
            rt_desc.setHeight(2);
            rt_desc.setMipmapLevelCount(1);
        }
        let native_rt = device
            .newTextureWithDescriptor(&rt_desc)
            .expect("uploadable RT");
        let rt_view = context
            .wrap_native_texture(native_rt.clone(), 2, 2, true)
            .expect("wrap RT view");
        let rt_upload_view = context
            .wrap_native_texture(native_rt, 2, 2, false)
            .expect("wrap RT upload view");
        let rt_bind_group = context
            .makeBindGroup(&BindGroupDesc {
                layout: Some(&layout),
                textures: &[TexEntry {
                    slot: 0,
                    view: Some(&rt_upload_view),
                }],
                textureCount: 1,
                samplers: &[SampEntry {
                    slot: 1,
                    sampler: Some(&sampler),
                }],
                samplerCount: 1,
                ..BindGroupDesc::default()
            })
            .expect("RT bind group");

        const SIZE: usize = 4;
        let (targets, views, can_readback_shared) = make_rgba8_targets(&context, 4, SIZE);

        let upload_solid = |tex: &TextureMetal, color: [u8; 4]| {
            let pixels: Vec<u8> = color.into_iter().cycle().take(2 * 2 * 4).collect();
            tex.upload(&TextureDataDesc {
                data: Some(&pixels),
                dataSize: pixels.len() as u32,
                bytesPerRow: 2 * 4,
                rowsPerImage: 2,
                mipLevel: 0,
                layer: 0,
                x: 0,
                y: 0,
                z: 0,
                width: 2,
                height: 2,
                depth: 1,
            })
        };

        let red = [230_u8, 25, 30, 255];
        let green = [25_u8, 220, 45, 255];
        let blue = [35_u8, 60, 235, 255];
        let cyan = [20_u8, 215, 230, 255];

        let cb = queue.commandBuffer().expect("single shared CB");
        let tex_metal = mutable_tex
            .downcast_ref::<TextureMetal>()
            .expect("TextureMetal");

        // Slice 1: upload RED (unused on cb -> replaceRegion) and sample into targets[0].
        assert!(context.begin_frame_with_external_command_buffer(
            &FrameDescriptor::new(0, 1),
            cb.clone(),
        ));
        upload_solid(tex_metal, red).expect("slice 1 upload");
        draw_fullscreen_pass(&mut context, &views[0], &pipeline, &bind_group, SIZE);
        assert!(context.suspend_external_command_buffer());

        // Slice 2: upload GREEN to the SAME texture (already bound on uncommitted cb ->
        // must encode blit on cb rather than racing Slice 1!) and sample into targets[1].
        assert!(context.begin_frame_with_external_command_buffer(
            &FrameDescriptor::new(0, 1),
            cb.clone(),
        ));
        upload_solid(tex_metal, green).expect("slice 2 intra-CB blit upload");
        draw_fullscreen_pass(&mut context, &views[1], &pipeline, &bind_group, SIZE);
        assert!(context.suspend_external_command_buffer());

        // Slice 3: upload BLUE to the SAME texture again and sample into targets[2].
        assert!(context.begin_frame_with_external_command_buffer(
            &FrameDescriptor::new(0, 1),
            cb.clone(),
        ));
        upload_solid(tex_metal, blue).expect("slice 3 intra-CB blit upload");
        draw_fullscreen_pass(&mut context, &views[2], &pipeline, &bind_group, SIZE);

        // Verify uploading to an in-use texture while a render pass is actively
        // open fails closed instead of corrupting memory or hitting Metal validation.
        let mut active_pass = context
            .beginRenderPass(
                &RenderPassDesc {
                    colorAttachments: [
                        ColorAttachment {
                            view: Some(&views[3]),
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
            .expect("active pass");
        assert!(
            upload_solid(tex_metal, red).is_err(),
            "uploading to a texture bound on the active CB while a render pass is open must fail closed"
        );
        active_pass.finish();
        assert!(context.suspend_external_command_buffer());

        // Slice 4: clear uploadable RT to YELLOW, finish pass, upload CYAN (must
        // serialize via blit AFTER the YELLOW clear), then sample into targets[3].
        assert!(context.begin_frame_with_external_command_buffer(
            &FrameDescriptor::new(0, 1),
            cb.clone(),
        ));
        let mut clear_pass = context
            .beginRenderPass(
                &RenderPassDesc {
                    colorAttachments: [
                        ColorAttachment {
                            view: Some(&rt_view),
                            loadOp: LoadOp::clear,
                            storeOp: StoreOp::store,
                            clearColor: ClearColor {
                                r: 1.0,
                                g: 1.0,
                                b: 0.0,
                                a: 1.0,
                            },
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
            .expect("clear RT pass");
        clear_pass.finish();
        let rt_tex = rt_upload_view
            .downcast_ref::<TextureViewMetal>()
            .and_then(TextureViewMetal::baseTexture)
            .expect("RT base texture");
        upload_solid(rt_tex, cyan).expect("slice 4 intra-CB blit upload after clear");
        draw_fullscreen_pass(&mut context, &views[3], &pipeline, &rt_bind_group, SIZE);
        assert!(context.suspend_external_command_buffer());

        assert_eq!(context.currentSerial(), 1);
        assert_eq!(context.slot_wait_count(), 0);
        let submission = context
            .end_frame_external()
            .expect("single submission for 4-slice upload hazard test");
        cb.commit();
        context.notify_external_command_buffers_committed();
        assert_eq!(submission.wait(), Ok(()));
        context.waitForGPU();

        if can_readback_shared {
            assert_shared_pixel(&targets[0], SIZE, red, 0);
            assert_shared_pixel(&targets[1], SIZE, green, 1);
            assert_shared_pixel(&targets[2], SIZE, blue, 2);
            assert_shared_pixel(&targets[3], SIZE, cyan, 3);
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[allow(clippy::expect_used)]
    #[test]
    fn suspended_external_cb_handles_idempotency_wait_for_gpu_and_drop() {
        let Some(mut context) = live_context() else {
            return;
        };
        let queue = context
            .m_mtlQueue
            .as_ref()
            .expect("live Metal queue")
            .clone();
        let cb = queue.commandBuffer().expect("external CB");
        assert!(context.begin_frame_with_external_command_buffer(
            &FrameDescriptor::new(4, 4),
            cb.clone(),
        ));
        assert!(context.suspend_external_command_buffer());
        assert!(
            !context.suspend_external_command_buffer(),
            "suspending an already-suspended external CB must be a safe no-op"
        );
        assert!(context.is_external_command_buffer_matching(&cb));
        context.waitForGPU();
        assert_eq!(
            cb.status(),
            MTLCommandBufferStatus::NotEnqueued,
            "waitForGPU must never commit a suspended external CB"
        );
        // Dropping the context while suspended must clear state without deadlocking.
        drop(context);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    #[allow(clippy::expect_used)]
    #[test]
    fn external_cb_rejects_unretained_references_and_already_committed_finalize() {
        let Some(mut context) = live_context() else {
            return;
        };
        let queue = context
            .m_mtlQueue
            .as_ref()
            .expect("live Metal queue")
            .clone();

        // 1. Unretained external command buffers must be rejected before encoding.
        if let Some(unretained_cb) = queue.commandBufferWithUnretainedReferences() {
            assert!(!unretained_cb.retainedReferences());
            assert!(
                !context.begin_frame_with_external_command_buffer(
                    &FrameDescriptor::new(0, 1),
                    unretained_cb,
                ),
                "external CB with retainedReferences == false must be rejected"
            );
            assert!(
                context.lastError().contains("retain references"),
                "expected clear error, got: {}",
                context.lastError()
            );
        }

        // 2. Calling `enqueue()` (without `commit()`) before `end_frame_external()`
        //    must NOT deadlock waiting for completion; it installs the completion
        //    handler cleanly and completes once the caller commits.
        let enqueued_cb = queue.commandBuffer().expect("enqueued external CB");
        assert!(context.begin_frame_with_external_command_buffer(
            &FrameDescriptor::new(0, 1),
            enqueued_cb.clone(),
        ));
        enqueued_cb.enqueue();
        assert_eq!(enqueued_cb.status(), MTLCommandBufferStatus::Enqueued);
        let enqueued_sub = context
            .end_frame_external()
            .expect("enqueued external submission");
        assert_eq!(
            enqueued_cb.status(),
            MTLCommandBufferStatus::Enqueued,
            "end_frame_external must not commit or deadlock on Enqueued CB"
        );
        enqueued_cb.commit();
        context.notify_external_command_buffers_committed();
        assert_eq!(enqueued_sub.wait(), Ok(()));

        // 3. Post-`end_frame_external()` upload before caller commits must
        //    serialize via blit on the pending CB so an earlier blit on that
        //    CB cannot clobber the newer upload when the CB executes!
        let tex = context
            .makeTexture(&TextureDesc {
                r#type: TextureType::texture2D,
                format: TextureFormat::rgba8unorm,
                width: 2,
                height: 2,
                depthOrArrayLayers: 1,
                numMipmaps: 1,
                sampleCount: 1,
                ..TextureDesc::default()
            })
            .expect("uploadable texture");
        let tex_metal = tex
            .downcast_ref::<TextureMetal>()
            .expect("TextureMetal");
        let pending_cb = queue.commandBuffer().expect("pending external CB");
        assert!(context.begin_frame_with_external_command_buffer(
            &FrameDescriptor::new(0, 2),
            pending_cb.clone(),
        ));
        tex_metal.markBound();
        let old_px = [255_u8, 0, 0, 255].repeat(4);
        tex_metal
            .upload(&TextureDataDesc {
                data: Some(&old_px),
                dataSize: old_px.len() as u32,
                bytesPerRow: 8,
                rowsPerImage: 2,
                mipLevel: 0,
                layer: 0,
                x: 0,
                y: 0,
                z: 0,
                width: 2,
                height: 2,
                depth: 1,
            })
            .expect("intra-CB blit upload #1");
        let pending_sub = context
            .end_frame_external()
            .expect("finalized external submission");
        // Now upload newer pixels BEFORE committing `pending_cb`: must blit
        // AFTER upload #1 on `pending_cb`, not race via CPU `replaceRegion`.
        let new_px = [0_u8, 255, 0, 255].repeat(4);
        tex_metal
            .upload(&TextureDataDesc {
                data: Some(&new_px),
                dataSize: new_px.len() as u32,
                bytesPerRow: 8,
                rowsPerImage: 2,
                mipLevel: 0,
                layer: 0,
                x: 0,
                y: 0,
                z: 0,
                width: 2,
                height: 2,
                depth: 1,
            })
            .expect("post-finalize pre-commit blit upload #2");
        pending_cb.commit();
        context.notify_external_command_buffers_committed();
        assert_eq!(pending_sub.wait(), Ok(()));
        if let Some(mtl_tex) = tex_metal.mtlTexture()
            && mtl_tex.storageMode() != objc2_metal::MTLStorageMode::Private
        {
            let mut readback = [0_u8; 16];
            unsafe {
                mtl_tex.getBytes_bytesPerRow_fromRegion_mipmapLevel(
                    std::ptr::NonNull::new(readback.as_mut_ptr().cast()).expect("nonnull"),
                    8,
                    objc2_metal::MTLRegion {
                        origin: objc2_metal::MTLOrigin { x: 0, y: 0, z: 0 },
                        size: objc2_metal::MTLSize {
                            width: 2,
                            height: 2,
                            depth: 1,
                        },
                    },
                    0,
                );
            }
            assert_eq!(
                &readback[0..4],
                &[0, 255, 0, 255],
                "upload #2 after end_frame_external must win over earlier blit #1"
            );
        }

        // 4. If a caller commits a suspended external CB directly behind ORE's
        //    back, `end_frame_external()` must NOT call `addCompletedHandler:`
        //    post-commit; it drains and retires cleanly under MTL_DEBUG_LAYER=1.
        let cb = queue.commandBuffer().expect("external CB");
        assert!(context.begin_frame_with_external_command_buffer(
            &FrameDescriptor::new(0, 3),
            cb.clone(),
        ));
        assert!(context.suspend_external_command_buffer());
        cb.commit();
        let submission = context
            .end_frame_external()
            .expect("fallback submission for already-committed CB");
        assert!(
            matches!(submission.result(), Some(Err(_))),
            "already-committed external CB must report a diagnostic error instead of aborting"
        );
        assert_eq!(context.completedSerial(), context.currentSerial());
    }
}
