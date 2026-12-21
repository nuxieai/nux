//! Public Rust entry point for the translated Rive runtime.
//!
//! `File` is the upstream owner, not the former descriptor/graph facade.
//! Imports require a retained renderer factory. Artboard instances keep that
//! factory and draw with a renderer; there is no factory-free import, late
//! attachment, or backwards-compatibility execution path.
//!
//! Host authorization and allocation limits are explicit import boundaries.
//! Applications and bindings must migrate to this API separately.

#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unreachable,
        clippy::arithmetic_side_effects,
        clippy::unwrap_in_result
    )
)]

pub use nux_engine as engine;
pub use nux_riv_convert as riv_convert;
pub use nux_runtime::engine_now_micros;
#[cfg(all(
    target_arch = "wasm32",
    target_os = "unknown",
    not(feature = "js-host-seed")
))]
pub use nux_runtime::set_engine_clock;
pub use nux_runtime::source as runtime;
pub use nux_runtime::{page_player, video};
// Renderer DTOs have their own namespace; the primary math names below are
// the types accepted and returned by the native runtime owners.
pub use nux_render_api as render_api;
pub use runtime::{
    math::{aabb::Aabb, mat2d::Mat2D, path_types::PathVerb, raw_path::RawPath, vec2d::Vec2D},
    text_engine::{FontRef, TextAlign, TextOrigin, TextOverflow, TextSizing, TextWrap},
};

pub use nux_render_api::{
    BlendMode, ColorInt, Factory, FillRule, GpuCanvasAttachmentView, GpuCanvasBlendState,
    GpuCanvasColorAttachment, GpuCanvasColorTarget, GpuCanvasDepthStencilAttachment,
    GpuCanvasDepthStencilState, GpuCanvasDrawCommand, GpuCanvasError, GpuCanvasIndexBuffer,
    GpuCanvasIndexedDraw, GpuCanvasPassState, GpuCanvasPipelinePlan, GpuCanvasPipelineShaders,
    GpuCanvasPipelineState, GpuCanvasPlan, GpuCanvasRenderPass, GpuCanvasResourceLifetime,
    GpuCanvasSamplerBinding, GpuCanvasShader, GpuCanvasShaderArtifact, GpuCanvasShaderBinding,
    GpuCanvasShaderEntry, GpuCanvasShaderEntrySelection, GpuCanvasShaderLoad,
    GpuCanvasShaderProfile, GpuCanvasShaderResourceKind, GpuCanvasShaderStage,
    GpuCanvasShaderTextureSampleType, GpuCanvasShaderTextureViewDimension, GpuCanvasStencilFace,
    GpuCanvasTextureBinding, GpuCanvasTextureUpload, ImageDecodeError, ImageFilter, ImageSampler,
    ImageWrap, PersistentFactory, PersistentFactoryContext, RecordingFactory, RenderBuffer,
    RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError, RenderCanvasFrame,
    RenderGpuCanvasShader, RenderImage, RenderPaint, RenderPaintStyle, RenderPath, RenderShader,
    Renderer, StrokeCap, StrokeJoin, StrokePosition,
};
#[cfg(all(
    feature = "renderer-metal",
    any(
        target_os = "ios",
        target_os = "macos",
        target_os = "tvos",
        target_os = "visionos"
    )
))]
pub use nux_renderer::{
    NativeMetalContextOptions, NativeMetalDrawableFrame, NativeMetalExecutionInventory,
    NativeMetalFactory, NativeMetalFrame, NativeMetalFrameOutput,
    NativeMetalSynthesizedFailureType, ShaderCompilationMode,
};
#[cfg(feature = "renderer-vulkan")]
pub use nux_renderer::{NativeVulkanFactory, NativeVulkanFrame};
#[cfg(feature = "renderer-webgpu")]
pub use nux_renderer::{NativeWebGpuFactory, NativeWebGpuFrame};
#[cfg(any(
    feature = "renderer-metal",
    feature = "renderer-vulkan",
    feature = "renderer-webgpu",
    feature = "renderer-webgl2"
))]
pub use nux_renderer::{RenderMode, RendererError};
#[cfg(all(
    feature = "renderer-webgl2",
    target_arch = "wasm32",
    target_os = "unknown"
))]
pub use nux_renderer::{WebGl2Factory, WebGl2Frame};

pub use nux_runtime::{
    RuntimeBlobAsset, RuntimeFontAssetOwners, RuntimeImageAssetOwners, RuntimeScriptProgram,
    ScriptAssetRegistration, ScriptAssetRegistrationResult, ScriptDataConverterMethod,
    ScriptDataConverterOptionalCall, ScriptError, ScriptHost, ScriptInstance, ScriptMethod,
    ScriptOptionalMethodResult, ScriptProgramAdapter, ScriptValue, ScriptViewModel,
    ScriptedContextSource, ScriptingVm,
};

mod import_limits;
pub use import_limits::FileImportLimits;

#[cfg(feature = "scripting")]
mod script_import;
#[cfg(feature = "scripting")]
pub use nux_scripting::host_commands::{HostCommand, HostCommandLimits, HostValue};
#[cfg(feature = "scripting")]
pub use nux_scripting::vm::{
    DecodedImageRgba, ScriptExecutionLimits, ScriptImageDecodeHandle, ScriptImageDecoder, ScriptVm,
    ScriptingLogLevel, ScriptingLogSink,
};
#[cfg(feature = "scripting")]
pub use script_import::*;

#[cfg(all(
    feature = "ore-metal-authored-msl",
    any(target_os = "ios", target_os = "macos")
))]
#[doc(hidden)]
pub mod ore_metal_gpu_canvas;

// Assertions are retained, not disabled to conceal the deliberate API break.
// Adapting their old call sites is part of the later consumer/validation work.
#[cfg(test)]
mod previous_command_server_tests;
#[cfg(all(test, feature = "scripting"))]
mod scripted_interpolator_tests;
#[cfg(test)]
mod wave_c1_no_loader_owner_tests;
