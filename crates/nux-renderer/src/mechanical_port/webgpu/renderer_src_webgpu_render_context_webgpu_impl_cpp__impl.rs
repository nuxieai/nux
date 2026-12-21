//! Mechanical implementation translation of
//! `renderer/src/webgpu/render_context_webgpu_impl.cpp`.
//!
//! This file is completed in source order as one atomic SCC with the four Ore
//! WebGPU owners that call into it.

#![allow(non_snake_case, non_upper_case_globals)]

use crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::{
    BilinearClampImageSamplerKey, BilinearRepeatImageSamplerKey,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp as gpu;

use super::render_context_webgpu_decl::{
    BlitTextureAsDrawPipeline, Capabilities, ContextOptions, DrawPipelineLayout,
    PixelLocalStorageType, RenderContextWebGPUImpl, RenderTargetWebGPU, TextureWebGPUImpl,
};
use super::webgpu_cpp_decl::{
    Adapter, AdapterInfo, BackendType, BindGroup, BindGroupLayout, Buffer, CommandEncoder, Device,
    FeatureName, Queue, Sampler, ShaderModule, Texture as WagyuTexture, TextureFormat,
    TextureUsage, TextureView,
};
use super::webgpu_decl::{
    WGPUBindGroupDescriptor, WGPUBindGroupEntry, WGPUBindGroupLayout,
    WGPUBindGroupLayoutDescriptor, WGPUBindGroupLayoutEntry, WGPUBufferDescriptor,
    WGPUBufferBindingType_ReadOnlyStorage, WGPUBufferBindingType_Storage,
    WGPUBufferBindingType_Uniform, WGPUCompatibilityModeLimits, WGPUExtent3D, WGPULimits,
    WGPUOrigin3D, WGPUPipelineLayoutDescriptor, WGPUSamplerBindingType_Filtering,
    WGPUShaderModuleDescriptor, WGPUShaderSourceWGSL,
    WGPUShaderStage_Fragment, WGPUShaderStage_Vertex, WGPUStringView,
    WGPUBlendState, WGPUColorTargetState, WGPUFragmentState, WGPURenderPipelineDescriptor,
    WGPURenderPassColorAttachment, WGPURenderPassDescriptor, WGPUSamplerDescriptor,
    WGPUTextureViewDescriptor, WGPUVertexAttribute, WGPUVertexBufferLayout,
    WGPUTexelCopyBufferLayout, WGPUTexelCopyTextureInfo, WGPUTextureDescriptor,
    WGPUTextureSampleType_Float,
    WGPUTextureSampleType_Uint, WGPUTextureSampleType_UnfilterableFloat,
    WGPUTextureViewDimension_2D, WGPU_LIMIT_U32_UNDEFINED, WGPU_STRLEN,
};
use super::webgpu_wagyu_decl::{
    WGPUSType_WagyuInputTextureBindingLayout, WGPUWagyuInputTextureBindingLayout,
    WGPUTextureUsage_WagyuInputAttachment, WGPUTextureUsage_WagyuMSAAResolveSource,
    WGPUTextureUsage_WagyuTransientAttachment,
};
#[cfg(any(test, feature = "native-wagyu-experimental"))]
use crate::mechanical_port::webgl2::load_store_actions_ext_decl::LoadStoreActionsEXT;
#[cfg(feature = "native-wagyu-experimental")]
use crate::mechanical_port::webgl2::load_store_actions_ext_impl::{
    BuildLoadActionsEXT, BuildLoadStoreEXTGLSL,
};
use crate::mechanical_port::source::include::rive::refcnt_hpp::{make_rcp, rcp};
use crate::mechanical_port::source::include::utils::lite_rtti_hpp::LiteRttiTypeId;
use crate::mechanical_port::source::include::rive::refcnt_hpp::{static_rcp_cast, RefCntTarget};
use crate::mechanical_port::source::include::rive::renderer_hpp::{
    RenderBuffer, RenderBufferContract, RenderBufferFlags, RenderBufferType,
};
use crate::mechanical_port::source::include::rive::gpu_texture_format_hpp::GPUTextureFormat;
use crate::mechanical_port::source::renderer::include::rive::renderer::texture_hpp::Texture as RiveTexture;
use crate::mechanical_port::source::renderer::include::rive::renderer::buffer_ring_hpp::{
    BufferRing, BufferRingContract,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
    kBufferRingSize, ShaderFeatures, ShaderMiscFlags, StorageBufferStructure,
    INTERLOCK_MODE_COUNT,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_helper_impl_hpp::{
    RenderContextHelperBackendContract, RenderContextHelperBufferFactoryContract,
    RenderContextHelperImpl, RenderContextHelperImplAccess,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    RenderContext, RenderContextContract,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_impl_hpp::RenderContextImpl;
use crate::mechanical_port::source::renderer::src::gpu_cpp::{
    StorageTextureBufferSize, StorageTextureSize,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::render_target_hpp::{
    RenderTarget, IAABB,
};

pub(crate) const PINNED_SOURCE: &str =
    include_str!("source/renderer_src_webgpu_render_context_webgpu_impl.cpp");

pub(crate) const RIVE_FRONT_FACE: super::webgpu_cpp_decl::FrontFace =
    super::webgpu_cpp_decl::FrontFace::CW;
pub(crate) const MSAASampleCount: u32 = 4;
const PER_FLUSH_BINDINGS_SET: usize = 0;
const PER_DRAW_BINDINGS_SET: usize = 1;
const PLS_TEXTURE_BINDINGS_SET: usize = 2;
const WEBGPU_SAMPLER_BINDINGS_SET: usize = 3;
const WEBGPU_BINDINGS_SET_COUNT: usize = 4;
const FLUSH_UNIFORM_BUFFER_IDX: u32 = 0;
const PATH_BUFFER_IDX: u32 = 2;

const PAINT_AUX_BUFFER_IDX: u32 = 3;
const CONTOUR_BUFFER_IDX: u32 = 4;
const TESS_VERTEX_TEXTURE_IDX: u32 = 6;
const GRAD_TEXTURE_IDX: u32 = 7;
const GAUSSIAN_INTEGRAL_TEXTURE_IDX: u32 = 8;
const FEATHER_ATLAS_TEXTURE_IDX: u32 = 9;
const IMAGE_TEXTURE_IDX: u32 = 10;
const DST_COLOR_TEXTURE_IDX: u32 = 11;
const WEBGPU_IMAGE_SAMPLER_IDX: u32 = 12;
const COLOR_PLANE_IDX: u32 = 0;
const CLIP_PLANE_IDX: u32 = 1;
const COVERAGE_PLANE_IDX: u32 = 3;

fn stringView(value: &str) -> WGPUStringView {
    WGPUStringView {
        data: value.as_ptr().cast(),
        length: value.len(),
    }
}

#[allow(clippy::panic)]
const fn wgsl_utf8(bytes: &'static [u8]) -> &'static str {
    match std::str::from_utf8(bytes) {
        Ok(text) => text,
        Err(_) => panic!("build.rs emitted non-UTF-8 WGSL"),
    }
}

const WGSL_ATOMIC_DRAW_ATLAS_BLIT_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_atlas_blit.webgpu_fixedcolor_frag.wgsl")));
const WGSL_ATOMIC_DRAW_ATLAS_BLIT_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_atlas_blit.webgpu_frag.wgsl")));
const WGSL_ATOMIC_DRAW_ATLAS_BLIT_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_atlas_blit.webgpu_vert.wgsl")));
const WGSL_ATOMIC_DRAW_IMAGE_MESH_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_image_mesh.webgpu_fixedcolor_frag.wgsl")));
const WGSL_ATOMIC_DRAW_IMAGE_MESH_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_image_mesh.webgpu_frag.wgsl")));
const WGSL_ATOMIC_DRAW_IMAGE_MESH_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_image_mesh.webgpu_vert.wgsl")));
const WGSL_ATOMIC_DRAW_IMAGE_RECT_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_image_rect.webgpu_fixedcolor_frag.wgsl")));
const WGSL_ATOMIC_DRAW_IMAGE_RECT_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_image_rect.webgpu_frag.wgsl")));
const WGSL_ATOMIC_DRAW_IMAGE_RECT_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_image_rect.webgpu_vert.wgsl")));
const WGSL_ATOMIC_DRAW_INTERIOR_TRIANGLES_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_interior_triangles.webgpu_fixedcolor_frag.wgsl")));
const WGSL_ATOMIC_DRAW_INTERIOR_TRIANGLES_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_interior_triangles.webgpu_frag.wgsl")));
const WGSL_ATOMIC_DRAW_INTERIOR_TRIANGLES_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_interior_triangles.webgpu_vert.wgsl")));
const WGSL_ATOMIC_DRAW_PATH_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_path.webgpu_fixedcolor_frag.wgsl")));
const WGSL_ATOMIC_DRAW_PATH_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_path.webgpu_frag.wgsl")));
const WGSL_ATOMIC_DRAW_PATH_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_draw_path.webgpu_vert.wgsl")));
const WGSL_ATOMIC_INIT_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_init.webgpu_fixedcolor_frag.wgsl")));
const WGSL_ATOMIC_INIT_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_init.webgpu_frag.wgsl")));
const WGSL_ATOMIC_INIT_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_init.webgpu_vert.wgsl")));
const WGSL_ATOMIC_RESOLVE_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_resolve.webgpu_fixedcolor_frag.wgsl")));
const WGSL_ATOMIC_RESOLVE_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_resolve.webgpu_vert.wgsl")));
const WGSL_ATOMIC_RESOLVE_COALESCED_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_resolve_coalesced.webgpu_frag.wgsl")));
const WGSL_ATOMIC_RESOLVE_COALESCED_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/atomic_resolve_coalesced.webgpu_vert.wgsl")));
const WGSL_BLIT_TEXTURE_AS_DRAW_FILTERED_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/blit_texture_as_draw_filtered.webgpu_frag.wgsl")));
const WGSL_BLIT_TEXTURE_AS_DRAW_FILTERED_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/blit_texture_as_draw_filtered.webgpu_vert.wgsl")));
const WGSL_COLOR_RAMP_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/color_ramp.frag.wgsl")));
const WGSL_COLOR_RAMP_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/color_ramp.vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_atlas_blit.webgpu_fixedcolor_frag.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_atlas_blit.webgpu_frag.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_NOCLIPDISTANCE_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_atlas_blit.webgpu_noclipdistance_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_NOSSBO_NOCLIPDISTANCE_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_atlas_blit.webgpu_nossbo_noclipdistance_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_NOSSBO_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_atlas_blit.webgpu_nossbo_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_atlas_blit.webgpu_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_IMAGE_MESH_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_image_mesh.webgpu_fixedcolor_frag.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_IMAGE_MESH_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_image_mesh.webgpu_frag.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_IMAGE_MESH_WEBGPU_NOCLIPDISTANCE_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_image_mesh.webgpu_noclipdistance_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_IMAGE_MESH_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_image_mesh.webgpu_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_FIXEDCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_path.webgpu_fixedcolor_frag.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_path.webgpu_frag.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_NOCLIPDISTANCE_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_path.webgpu_noclipdistance_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_NOSSBO_NOCLIPDISTANCE_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_path.webgpu_nossbo_noclipdistance_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_NOSSBO_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_path.webgpu_nossbo_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_path.webgpu_vert.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_TRIANGLES_NOCOLOR_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_triangles_nocolor.frag.wgsl")));
const WGSL_DRAW_DEPTHSTENCIL_TRIANGLES_NOCOLOR_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/draw_depthstencil_triangles_nocolor.vert.wgsl")));
const WGSL_RENDER_ATLAS_WEBGPU_NOSSBO_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/render_atlas.webgpu_nossbo_vert.wgsl")));
const WGSL_RENDER_ATLAS_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/render_atlas.webgpu_vert.wgsl")));
const WGSL_RENDER_ATLAS_FILL_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/render_atlas_fill.webgpu_frag.wgsl")));
const WGSL_RENDER_ATLAS_STROKE_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/render_atlas_stroke.webgpu_frag.wgsl")));
const WGSL_TESSELLATE_WEBGPU_FRAG: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/tessellate.webgpu_frag.wgsl")));
const WGSL_TESSELLATE_WEBGPU_NOSSBO_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/tessellate.webgpu_nossbo_vert.wgsl")));
const WGSL_TESSELLATE_WEBGPU_VERT: &str = wgsl_utf8(include_bytes!(concat!(env!("OUT_DIR"), "/webgpu_wgsl/tessellate.webgpu_vert.wgsl")));

fn compileShaderModuleWGSL(device: &Device, source: &str, label: &str) -> ShaderModule {
    let mut shaderSource = WGPUShaderSourceWGSL::default();
    shaderSource.code = stringView(source);
    let mut descriptor = WGPUShaderModuleDescriptor::default();
    descriptor.nextInChain = &mut shaderSource.chain;
    descriptor.label = stringView(label);
    unsafe { device.CreateShaderModule(&descriptor) }
}

#[cfg(feature = "native-wagyu-experimental")]
fn compileShaderModuleWagyu(
    device: &Device,
    source: &str,
    language: super::webgpu_wagyu_decl::WGPUWagyuShaderLanguage,
) -> ShaderModule {
    let mut wagyuDescriptor = super::webgpu_wagyu_decl::WGPUWagyuShaderModuleDescriptor {
        chain: super::webgpu_decl::WGPUChainedStruct {
            next: std::ptr::null_mut(),
            sType: super::webgpu_wagyu_decl::WGPUSType_WagyuShaderModuleDescriptor,
        },
        codeSize: source.len(),
        code: source.as_ptr().cast(),
        language,
        compilationHintCount: 0,
        compilationHints: std::ptr::null(),
    };
    let mut descriptor = WGPUShaderModuleDescriptor::default();
    descriptor.nextInChain =
        (&mut wagyuDescriptor.chain as *mut super::webgpu_decl::WGPUChainedStruct).cast();
    unsafe { device.CreateShaderModule(&descriptor) }
}

#[cfg(feature = "native-wagyu-experimental")]
fn compileShaderModuleWagyuRaw(device: &Device, source: &str) -> ShaderModule {
    compileShaderModuleWagyu(
        device,
        source,
        super::webgpu_wagyu_decl::WGPUWagyuShaderLanguage_GLSLRAW,
    )
}

// Exact identifiers emitted by the pinned shader minifier (upstream `#ifdef RIVE_WAGYU`).
// The accompanying `*.exports.h` names match the header-embedded GLSL payloads shared
// with WebGL2; tests below pin these values back to those generated outputs.
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_VERTEX: &str = "BB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_FRAGMENT: &str = "EB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_POST_INVERT_Y: &str = "OC";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_DISABLE_SHADER_STORAGE_BUFFERS: &str = "WF";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_DRAW_PATH: &str = "SD";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_FEATHER: &str = "IB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_INSTANCE_INDEX: &str = "HE";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_BASE_INSTANCE_UNIFORM_NAME: &str = "IE";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ATLAS_FEATHERED_FILL: &str = "PC";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ATLAS_FEATHERED_STROKE: &str = "TC";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_CLEAR_COLOR: &str = "DF";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_LOAD_COLOR: &str = "FF";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_STORE_COLOR: &str = "KE";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_CLEAR_COVERAGE: &str = "LE";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_CLEAR_CLIP: &str = "DG";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_CLIPPING: &str = "N";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_CLIP_RECT: &str = "AB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_ADVANCED_BLEND: &str = "H";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_EVEN_ODD: &str = "XC";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_NESTED_CLIPPING: &str = "DD";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_HSL_BLEND_MODES: &str = "GC";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_DITHER: &str = "PB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_ANGULAR_GRADIENT: &str = "JE";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_ENABLE_MODULATED_IMAGE: &str = "GB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_TARGET_SPIRV: &str = "EC";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_USE_WEBGPU_SAMPLERS: &str = "VF";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_PLS_IMPL_EXT_NATIVE: &str = "YF";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_PLS_IMPL_NONE: &str = "AG";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_PLS_IMPL_SUBPASS_LOAD: &str = "ZF";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_DRAW_INTERIOR_TRIANGLES: &str = "DB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_FEATHER_ATLAS_BLIT: &str = "FB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_DRAW_IMAGE: &str = "SE";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_DRAW_IMAGE_RECT: &str = "ED";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_DRAW_IMAGE_MESH: &str = "OB";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_FIXED_FUNCTION_COLOR_OUTPUT: &str = "Q";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_CLOCKWISE_FILL: &str = "ME";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_BORROWED_COVERAGE_PASS: &str = "FC";
#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_OPTIONALLY_FLAT: &str = "NB";
#[cfg(feature = "native-wagyu-experimental")]
const BASE_INSTANCE_UNIFORM_NAME: &str = "nrdp_BaseInstance";

#[cfg(any(test, feature = "native-wagyu-experimental"))]
const GLSL_GLSL: &str = include_str!("../webgl2/source/generated_glsl_embedded/glsl.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_CONSTANTS: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/constants.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_FLUSH_UNIFORMS: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/flush_uniforms.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_COMMON: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/common.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_COLOR_RAMP: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/color_ramp.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_BEZIER_UTILS: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/bezier_utils.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_TESSELLATE: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/tessellate.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_RENDER_ATLAS: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/render_atlas.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_PLS_LOAD_STORE_EXT: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/pls_load_store_ext.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_ADVANCED_BLEND: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/advanced_blend.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_DRAW_PATH_COMMON: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/draw_path_common.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_GRADIENT_PACKING_COMMON: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/gradient_packing_common.minified.glsl");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_DRAW_PATH_VERT: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/draw_path.minified.vert");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_DRAW_RASTER_ORDER_PATH_FRAG: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/draw_raster_order_path.minified.frag");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_DRAW_CLOCKWISE_PATH_FRAG: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/draw_clockwise_path.minified.frag");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_DRAW_CLOCKWISE_CLIP_FRAG: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/draw_clockwise_clip.minified.frag");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_DRAW_IMAGE_MESH_VERT: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/draw_image_mesh.minified.vert");
#[cfg(feature = "native-wagyu-experimental")]
const GLSL_DRAW_MESH_FRAG: &str =
    include_str!("../webgl2/source/generated_glsl_embedded/draw_mesh.minified.frag");

#[cfg(any(test, feature = "native-wagyu-experimental"))]
fn appendGlslParts(output: &mut String, parts: &[&str]) {
    for part in parts {
        output.push_str(part);
        output.push('\n');
    }
}

#[cfg(any(test, feature = "native-wagyu-experimental"))]
fn loadStoreEXTPipelineKey(actions: LoadStoreActionsEXT, format: TextureFormat) -> u32 {
    const ACTION_BITS: u32 = 5;
    assert_eq!(format.0 << ACTION_BITS >> ACTION_BITS, format.0);
    assert!(actions.0 < 1 << ACTION_BITS);
    format.0 << ACTION_BITS | actions.0
}

const SCRATCH_COLOR_PLANE_IDX: usize = 2;
const PLS_PLANE_COUNT: usize = 4;
const IMAGE_RECT_ATTRIB_COUNT: usize = 11;
const IMAGE_MESH_ATTRIB_COUNT: usize = 8;
const SPECIALIZATION_COUNT: usize = 18;
const SPECIALIZATION_IDS: [&str; SPECIALIZATION_COUNT] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14", "15", "16",
    "17",
];

fn getWGPUVertexFormat(format: gpu::VertexElementFormat) -> super::webgpu_cpp_decl::VertexFormat {
    match format {
        gpu::VertexElementFormat::float1 => super::webgpu_cpp_decl::VertexFormat::Float32,
        gpu::VertexElementFormat::float2 => super::webgpu_cpp_decl::VertexFormat::Float32x2,
        gpu::VertexElementFormat::float3 => super::webgpu_cpp_decl::VertexFormat::Float32x3,
        gpu::VertexElementFormat::float4 => super::webgpu_cpp_decl::VertexFormat::Float32x4,
        gpu::VertexElementFormat::uint8x4 => super::webgpu_cpp_decl::VertexFormat::Uint8x4,
        gpu::VertexElementFormat::sint8x4 => super::webgpu_cpp_decl::VertexFormat::Sint8x4,
        gpu::VertexElementFormat::unorm8x4 => super::webgpu_cpp_decl::VertexFormat::Unorm8x4,
        gpu::VertexElementFormat::snorm8x4 => super::webgpu_cpp_decl::VertexFormat::Snorm8x4,
        gpu::VertexElementFormat::uint16x2 => super::webgpu_cpp_decl::VertexFormat::Uint16x2,
        gpu::VertexElementFormat::sint16x2 => super::webgpu_cpp_decl::VertexFormat::Sint16x2,
        gpu::VertexElementFormat::unorm16x2 => super::webgpu_cpp_decl::VertexFormat::Unorm16x2,
        gpu::VertexElementFormat::snorm16x2 => super::webgpu_cpp_decl::VertexFormat::Snorm16x2,
        gpu::VertexElementFormat::uint16x4 => super::webgpu_cpp_decl::VertexFormat::Uint16x4,
        gpu::VertexElementFormat::sint16x4 => super::webgpu_cpp_decl::VertexFormat::Sint16x4,
        gpu::VertexElementFormat::float16x2 => super::webgpu_cpp_decl::VertexFormat::Float16x2,
        gpu::VertexElementFormat::float16x4 => super::webgpu_cpp_decl::VertexFormat::Float16x4,
        gpu::VertexElementFormat::uint32 => super::webgpu_cpp_decl::VertexFormat::Uint32,
    }
}
fn appendImageDrawInstanceAttribs(
    attributes: &mut Vec<WGPUVertexAttribute>,
    source: &[gpu::VertexAttribute],
) {
    for attr in source {
        let mut attribute = WGPUVertexAttribute::default();
        attribute.format = getWGPUVertexFormat(attr.format).into();
        attribute.offset = u64::from(attr.byteOffset);
        attribute.shaderLocation = attr.attributeIndex;
        attributes.push(attribute);
    }
}

fn wgpuCullMode(
    face: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::CullFace,
) -> super::webgpu_decl::WGPUCullMode {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::CullFace;
    match face {
        CullFace::none => super::webgpu_cpp_decl::CullMode::None.into(),
        CullFace::clockwise => super::webgpu_cpp_decl::CullMode::Front.into(),
        CullFace::counterclockwise => super::webgpu_cpp_decl::CullMode::Back.into(),
    }
}

fn wgpuCompareFunction(
    operation: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::StencilCompareOp,
) -> super::webgpu_decl::WGPUCompareFunction {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::StencilCompareOp;
    match operation {
        StencilCompareOp::less => super::webgpu_cpp_decl::CompareFunction::Less.into(),
        StencilCompareOp::equal => super::webgpu_cpp_decl::CompareFunction::Equal.into(),
        StencilCompareOp::lessOrEqual => super::webgpu_cpp_decl::CompareFunction::LessEqual.into(),
        StencilCompareOp::notEqual => super::webgpu_cpp_decl::CompareFunction::NotEqual.into(),
        StencilCompareOp::always => super::webgpu_cpp_decl::CompareFunction::Always.into(),
    }
}

fn wgpuStencilOperation(
    operation: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::StencilOp,
) -> super::webgpu_decl::WGPUStencilOperation {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::StencilOp;
    match operation {
        StencilOp::keep => super::webgpu_cpp_decl::StencilOperation::Keep.into(),
        StencilOp::replace => super::webgpu_cpp_decl::StencilOperation::Replace.into(),
        StencilOp::zero => super::webgpu_cpp_decl::StencilOperation::Zero.into(),
        StencilOp::decrClamp => super::webgpu_cpp_decl::StencilOperation::DecrementClamp.into(),
        StencilOp::incrWrap => super::webgpu_cpp_decl::StencilOperation::IncrementWrap.into(),
        StencilOp::decrWrap => super::webgpu_cpp_decl::StencilOperation::DecrementWrap.into(),
    }
}

fn wgpuStencilFaceState(
    face: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::StencilFaceOps,
) -> super::webgpu_decl::WGPUStencilFaceState {
    super::webgpu_decl::WGPUStencilFaceState {
        compare: wgpuCompareFunction(face.compareOp),
        failOp: wgpuStencilOperation(face.stencilFailOp),
        depthFailOp: wgpuStencilOperation(face.depthFailOp),
        passOp: wgpuStencilOperation(face.depthStencilPassOp),
    }
}

fn disabledStencilFaceState() -> super::webgpu_decl::WGPUStencilFaceState {
    super::webgpu_decl::WGPUStencilFaceState {
        compare: super::webgpu_cpp_decl::CompareFunction::Always.into(),
        failOp: super::webgpu_cpp_decl::StencilOperation::Keep.into(),
        depthFailOp: super::webgpu_cpp_decl::StencilOperation::Keep.into(),
        passOp: super::webgpu_cpp_decl::StencilOperation::Keep.into(),
    }
}

fn wgpuBlendOperation(
    equation: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::BlendEquation,
) -> super::webgpu_decl::WGPUBlendOperation {
    use super::webgpu_wagyu_decl as wagyu;
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::BlendEquation;
    match equation {
        BlendEquation::none | BlendEquation::srcOver | BlendEquation::plus => {
            super::webgpu_cpp_decl::BlendOperation::Add.into()
        }
        BlendEquation::min => super::webgpu_cpp_decl::BlendOperation::Min.into(),
        BlendEquation::max => super::webgpu_cpp_decl::BlendOperation::Max.into(),
        // The pipeline builder does not vary the source factor to ZERO;
        // supportsDepthStencilLayerMask remains false.
        BlendEquation::layerMask => panic!("RIVE_UNREACHABLE"),
        BlendEquation::multiply => wagyu::WGPUBlendOperation_WagyuMultiply,
        BlendEquation::screen => wagyu::WGPUBlendOperation_WagyuScreen,
        BlendEquation::overlay => wagyu::WGPUBlendOperation_WagyuOverlay,
        BlendEquation::darken => wagyu::WGPUBlendOperation_WagyuDarken,
        BlendEquation::lighten => wagyu::WGPUBlendOperation_WagyuLighten,
        BlendEquation::colorDodge => wagyu::WGPUBlendOperation_WagyuColorDodge,
        BlendEquation::colorBurn => wagyu::WGPUBlendOperation_WagyuColorBurn,
        BlendEquation::hardLight => wagyu::WGPUBlendOperation_WagyuHardLight,
        BlendEquation::softLight => wagyu::WGPUBlendOperation_WagyuSoftLight,
        BlendEquation::difference => wagyu::WGPUBlendOperation_WagyuDifference,
        BlendEquation::exclusion => wagyu::WGPUBlendOperation_WagyuExclusion,
        BlendEquation::hue => wagyu::WGPUBlendOperation_WagyuHue,
        BlendEquation::saturation => wagyu::WGPUBlendOperation_WagyuSaturation,
        BlendEquation::color => wagyu::WGPUBlendOperation_WagyuColor,
        BlendEquation::luminosity => wagyu::WGPUBlendOperation_WagyuLuminosity,
    }
}

fn wgpuDstBlendFactor(
    equation: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::BlendEquation,
) -> super::webgpu_decl::WGPUBlendFactor {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::BlendEquation;
    match equation {
        BlendEquation::plus | BlendEquation::min | BlendEquation::max => {
            super::webgpu_cpp_decl::BlendFactor::One.into()
        }
        BlendEquation::layerMask => panic!("RIVE_UNREACHABLE"),
        _ => super::webgpu_cpp_decl::BlendFactor::OneMinusSrcAlpha.into(),
    }
}

fn shaderUsesOverride(source: &str, index: usize) -> bool {
    source.contains(&format!("@id({index}) override"))
}

fn buildConstantEntries(
    source: Option<&str>,
    values: &[f64; SPECIALIZATION_COUNT],
) -> Vec<super::webgpu_decl::WGPUConstantEntry> {
    let Some(source) = source else {
        return Vec::new();
    };
    SPECIALIZATION_IDS
        .iter()
        .enumerate()
        .filter(|(index, _)| shaderUsesOverride(source, *index))
        .map(|(index, key)| {
            let mut entry = super::webgpu_decl::WGPUConstantEntry::default();
            entry.key = stringView(key);
            entry.value = values[index];
            entry
        })
        .collect()
}

fn shaderPermutationFlags(
    drawType: gpu::DrawType,
    shaderFeatures: ShaderFeatures,
    shaderMiscFlags: ShaderMiscFlags,
) -> [f64; SPECIALIZATION_COUNT] {
    let hasFeature = |feature: ShaderFeatures| shaderFeatures.0 & feature.0 != 0;
    let hasMisc = |flag: ShaderMiscFlags| shaderMiscFlags.0 & flag.0 != 0;
    [
        hasFeature(ShaderFeatures::ENABLE_CLIPPING) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_CLIP_RECT) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_ADVANCED_BLEND) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_FEATHER) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_MODULATED_IMAGE) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_EVEN_ODD) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_NESTED_CLIPPING) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_HSL_BLEND_MODES) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_DITHER) as u8 as f64,
        hasFeature(ShaderFeatures::ENABLE_ANGULAR_GRADIENT) as u8 as f64,
        hasMisc(ShaderMiscFlags::clockwiseFill) as u8 as f64,
        hasMisc(ShaderMiscFlags::nestedClipUpdateOnly) as u8 as f64,
        hasMisc(ShaderMiscFlags::borrowedCoveragePass) as u8 as f64,
        hasMisc(ShaderMiscFlags::storeColorClear) as u8 as f64,
        hasMisc(ShaderMiscFlags::loadColorFromDstTexture) as u8 as f64,
        0.0, // VULKAN_VENDOR_ARM — ignored for WebGPU.
        gpu::drawTypeIsDepthStencilPolarStroke(drawType) as u8 as f64,
        (drawType == gpu::DrawType::depthAAOuterHairline) as u8 as f64,
    ]
}

fn checkedScissorRect(bounds: &IAABB) -> [u32; 4] {
    let width = bounds
        .right
        .checked_sub(bounds.left)
        .and_then(|value| u32::try_from(value).ok())
        .expect("WebGPU scissor width must be nonnegative and fit u32");
    let height = bounds
        .bottom
        .checked_sub(bounds.top)
        .and_then(|value| u32::try_from(value).ok())
        .expect("WebGPU scissor height must be nonnegative and fit u32");
    let left = u32::try_from(bounds.left).expect("WebGPU scissor left must be nonnegative");
    let top = u32::try_from(bounds.top).expect("WebGPU scissor top must be nonnegative");
    [left, top, width, height]
}

#[cfg(feature = "native-wagyu-experimental")]
fn newLoadStoreEXTPipeline(
    context: &RenderContextWebGPUImpl,
    actions: LoadStoreActionsEXT,
    framebufferFormat: TextureFormat,
) -> super::render_context_webgpu_decl::LoadStoreEXTPipeline {
    let device = context.device();
    let mut bindGroupLayout = BindGroupLayout::default();
    let mut pipelineLayoutDescriptor = WGPUPipelineLayoutDescriptor::default();
    let rawLayout;
    if actions.has(LoadStoreActionsEXT::clearColor) {
        let mut entry = WGPUBindGroupLayoutEntry::default();
        entry.binding = 0;
        entry.visibility = WGPUShaderStage_Fragment;
        entry.buffer.r#type = WGPUBufferBindingType_Uniform;
        bindGroupLayout = createLayout(&device, &[entry]);
        rawLayout = bindGroupLayout.Get();
        pipelineLayoutDescriptor.bindGroupLayoutCount = 1;
        pipelineLayoutDescriptor.bindGroupLayouts = &rawLayout;
    }
    let pipelineLayout = unsafe { device.CreatePipelineLayout(&pipelineLayoutDescriptor) };

    let mut fragmentSource = format!(
        "#version 310 es\n#define {GLSL_FRAGMENT} true\n#define {GLSL_ENABLE_CLIPPING} true\n"
    );
    BuildLoadStoreEXTGLSL(&mut fragmentSource, actions);
    let fragmentModule = compileShaderModuleWagyuRaw(&device, &fragmentSource);
    let mut colorTarget = WGPUColorTargetState::default();
    colorTarget.format = framebufferFormat.into();
    let mut fragmentState = WGPUFragmentState::default();
    fragmentState.module = fragmentModule.Get();
    fragmentState.entryPoint = stringView("main");
    fragmentState.targetCount = 1;
    fragmentState.targets = &colorTarget;
    let mut descriptor = WGPURenderPipelineDescriptor::default();
    descriptor.label = stringView("RIVE_LoadStoreEXTPipeline");
    descriptor.layout = pipelineLayout.Get();
    descriptor.vertex.module = context.m_loadStoreEXTVertexShader.Get();
    descriptor.vertex.entryPoint = stringView("main");
    descriptor.primitive.topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleStrip.into();
    descriptor.primitive.frontFace = RIVE_FRONT_FACE.into();
    descriptor.primitive.cullMode = super::webgpu_cpp_decl::CullMode::None.into();
    descriptor.fragment = &fragmentState;
    let renderPipeline = unsafe { device.CreateRenderPipeline(&descriptor) };
    super::render_context_webgpu_decl::LoadStoreEXTPipeline {
        m_framebufferFormat: framebufferFormat,
        m_bindGroupLayout: std::mem::ManuallyDrop::new(bindGroupLayout),
        m_renderPipeline: std::mem::ManuallyDrop::new(renderPipeline),
    }
}

/// Concrete source subclasses add native-buffer and texture-view access to the
/// complete `BufferRing` virtual contract.
pub(crate) trait BufferRingWebGPUApi: BufferRingContract {
    fn submittedBuffer(&self) -> Buffer;
    fn textureView(&self) -> Option<TextureView> {
        None
    }
}

#[repr(C)]
pub(crate) struct RenderBufferWebGPUImpl {
    pub(crate) base: std::mem::ManuallyDrop<RenderBuffer>,
    pub(crate) m_device: std::mem::ManuallyDrop<Device>,
    pub(crate) m_queue: std::mem::ManuallyDrop<Queue>,
    pub(crate) m_buffers: std::mem::ManuallyDrop<[Buffer; kBufferRingSize as usize]>,
    pub(crate) m_submittedBufferIdx: i32,
    pub(crate) m_stagingBuffer: std::mem::ManuallyDrop<Option<Box<[u8]>>>,
}

impl LiteRttiTypeId for RenderBufferWebGPUImpl {
    const LITE_RTTI_TYPE_ID: u32 =
        crate::mechanical_port::source::include::utils::lite_rtti_hpp::CONST_ID(
            "RenderBufferWebGPUImpl",
        );
}

impl RenderBufferWebGPUImpl {
    pub(crate) fn new(
        device: Device,
        queue: Queue,
        ty: RenderBufferType,
        flags: RenderBufferFlags,
        sizeInBytes: usize,
    ) -> Self {
        let mappedOnce = flags as i32 & RenderBufferFlags::mappedOnceAtInitialization as i32 != 0;
        let bufferCount = if mappedOnce {
            1
        } else {
            kBufferRingSize as usize
        };
        let mut desc = super::webgpu_decl::WGPUBufferDescriptor::default();
        let mut usage = if ty == RenderBufferType::index {
            super::webgpu_cpp_decl::BufferUsage::Index
        } else {
            super::webgpu_cpp_decl::BufferUsage::Vertex
        };
        desc.size = sizeInBytes.next_multiple_of(4) as u64;
        desc.mappedAtCreation = if mappedOnce {
            super::webgpu_decl::WGPU_TRUE
        } else {
            usage |= super::webgpu_cpp_decl::BufferUsage::CopyDst;
            super::webgpu_decl::WGPU_FALSE
        };
        desc.usage = usage.into();
        let mut buffers = std::array::from_fn(|_| Buffer::default());
        for buffer in &mut buffers[..bufferCount] {
            *buffer = unsafe { device.CreateBuffer(&desc) };
        }
        Self {
            base: std::mem::ManuallyDrop::new(unsafe {
                RenderBuffer::new_for_owner::<Self>(ty, flags, sizeInBytes)
            }),
            m_device: std::mem::ManuallyDrop::new(device),
            m_queue: std::mem::ManuallyDrop::new(queue),
            m_buffers: std::mem::ManuallyDrop::new(buffers),
            m_submittedBufferIdx: -1,
            m_stagingBuffer: std::mem::ManuallyDrop::new(None),
        }
    }

    pub(crate) fn submittedBuffer(&self) -> Buffer {
        (&self.m_buffers[self.m_submittedBufferIdx as usize]).clone()
    }
}

impl RenderBufferContract for RenderBufferWebGPUImpl {
    fn onMap(&mut self) -> *mut core::ffi::c_void {
        self.m_submittedBufferIdx = (self.m_submittedBufferIdx + 1) % kBufferRingSize;
        let buffer = &self.m_buffers[self.m_submittedBufferIdx as usize];
        assert!(!buffer.Get().is_null());
        if self.base.flags() as i32 & RenderBufferFlags::mappedOnceAtInitialization as i32 != 0 {
            unsafe { buffer.GetMappedRange(0, super::webgpu_decl::WGPU_WHOLE_MAP_SIZE) }
        } else {
            if self.m_stagingBuffer.is_none() {
                *self.m_stagingBuffer = Some(vec![0; self.base.sizeInBytes()].into_boxed_slice());
            }
            self.m_stagingBuffer
                .as_mut()
                .expect("staging buffer")
                .as_mut_ptr()
                .cast()
        }
    }

    fn onUnmap(&mut self) {
        let buffer = &self.m_buffers[self.m_submittedBufferIdx as usize];
        if self.base.flags() as i32 & RenderBufferFlags::mappedOnceAtInitialization as i32 != 0 {
            unsafe { buffer.Unmap() };
        } else {
            let staging = self
                .m_stagingBuffer
                .as_ref()
                .expect("mapped staging buffer");
            unsafe {
                self.m_queue.WriteBuffer(
                    buffer.Get(),
                    0,
                    staging.as_ptr().cast(),
                    self.base.sizeInBytes(),
                )
            };
        }
    }
}

unsafe impl RefCntTarget for RenderBufferWebGPUImpl {
    fn r#ref(&self) {
        self.base.r#ref();
    }
    unsafe fn unref(&self) {
        unsafe { self.base.unref() };
    }
    unsafe fn onRefCntReachedZero(ptr: *const Self) {
        unsafe { drop(Box::from_raw(ptr.cast_mut())) };
    }
}

impl Drop for RenderBufferWebGPUImpl {
    fn drop(&mut self) {
        unsafe {
            std::mem::ManuallyDrop::drop(&mut self.m_stagingBuffer);
            super::render_context_webgpu_decl::dropArrayReverse(&mut self.m_buffers);
            std::mem::ManuallyDrop::drop(&mut self.m_queue);
            std::mem::ManuallyDrop::drop(&mut self.m_device);
            std::mem::ManuallyDrop::drop(&mut self.base);
        }
    }
}

pub(crate) fn makeRenderBuffer(
    context: &RenderContextWebGPUImpl,
    ty: RenderBufferType,
    flags: RenderBufferFlags,
    sizeInBytes: usize,
) -> rcp<RenderBuffer> {
    let derived = make_rcp(|| {
        RenderBufferWebGPUImpl::new(
            (&*context.m_device).clone(),
            (&*context.m_queue).clone(),
            ty,
            flags,
            sizeInBytes,
        )
    });
    unsafe { static_rcp_cast(derived) }
}

#[repr(C)]
pub(crate) struct BufferWebGPU {
    pub(crate) base: std::mem::ManuallyDrop<BufferRing>,
    pub(crate) m_queue: std::mem::ManuallyDrop<Queue>,
    pub(crate) m_buffers: std::mem::ManuallyDrop<[Buffer; kBufferRingSize as usize]>,
}

impl BufferWebGPU {
    pub(crate) fn new(
        device: Device,
        queue: Queue,
        capacityInBytesUnrounded: usize,
        usage: super::webgpu_cpp_decl::BufferUsage,
    ) -> Self {
        let capacity = capacityInBytesUnrounded.max(1).next_multiple_of(4);
        let mut desc = super::webgpu_decl::WGPUBufferDescriptor::default();
        desc.usage = (super::webgpu_cpp_decl::BufferUsage::CopyDst | usage)
            .intoBitmask()
            .into();
        desc.size = capacity as u64;
        let buffers = std::array::from_fn(|_| unsafe { device.CreateBuffer(&desc) });
        Self {
            base: std::mem::ManuallyDrop::new(BufferRing::new(capacity)),
            m_queue: std::mem::ManuallyDrop::new(queue),
            m_buffers: std::mem::ManuallyDrop::new(buffers),
        }
    }
}

impl Drop for BufferWebGPU {
    fn drop(&mut self) {
        unsafe {
            super::render_context_webgpu_decl::dropArrayReverse(&mut self.m_buffers);
            std::mem::ManuallyDrop::drop(&mut self.m_queue);
            std::mem::ManuallyDrop::drop(&mut self.base);
        }
    }
}

impl BufferRingContract for BufferWebGPU {
    fn bufferRing(&self) -> &BufferRing {
        &self.base
    }
    fn bufferRingMut(&mut self) -> &mut BufferRing {
        &mut self.base
    }
    fn onMapBuffer(&mut self, _bufferIdx: i32, _mapSizeInBytes: usize) -> *mut core::ffi::c_void {
        self.base.shadowBuffer().cast()
    }
    fn onUnmapAndSubmitBuffer(&mut self, bufferIdx: i32, mapSizeInBytes: usize) {
        unsafe {
            self.m_queue.WriteBuffer(
                self.m_buffers[bufferIdx as usize].Get(),
                0,
                self.base.shadowBuffer().cast(),
                mapSizeInBytes,
            )
        };
    }
}

impl BufferRingWebGPUApi for BufferWebGPU {
    fn submittedBuffer(&self) -> Buffer {
        self.m_buffers[self.base.submittedBufferIdx() as usize].clone()
    }
}

fn storageTextureFormat(bufferStructure: StorageBufferStructure) -> TextureFormat {
    match bufferStructure {
        StorageBufferStructure::uint32x4 => TextureFormat::RGBA32Uint,
        StorageBufferStructure::uint32x2 => TextureFormat::RG32Uint,
        StorageBufferStructure::float32x4 => TextureFormat::RGBA32Float,
    }
}

#[repr(C)]
pub(crate) struct StorageTextureBufferWebGPU {
    pub(crate) base: std::mem::ManuallyDrop<BufferWebGPU>,
    pub(crate) m_bufferStructure: StorageBufferStructure,
    pub(crate) m_texture: std::mem::ManuallyDrop<WagyuTexture>,
    pub(crate) m_textureView: std::mem::ManuallyDrop<TextureView>,
}

impl StorageTextureBufferWebGPU {
    pub(crate) fn new(
        device: Device,
        queue: Queue,
        capacityInBytes: usize,
        bufferStructure: StorageBufferStructure,
    ) -> Self {
        let base = BufferWebGPU::new(
            device.clone(),
            queue,
            StorageTextureBufferSize(capacityInBytes, bufferStructure),
            super::webgpu_cpp_decl::BufferUsage::CopySrc,
        );
        let (width, height) = StorageTextureSize(base.base.capacityInBytes(), bufferStructure);
        let texture = makeTexture(
            &device,
            (TextureUsage::TextureBinding | TextureUsage::CopyDst).intoBitmask(),
            width,
            height,
            storageTextureFormat(bufferStructure),
            1,
        );
        let view = makeView(&texture);
        Self {
            base: std::mem::ManuallyDrop::new(base),
            m_bufferStructure: bufferStructure,
            m_texture: std::mem::ManuallyDrop::new(texture),
            m_textureView: std::mem::ManuallyDrop::new(view),
        }
    }

    pub(crate) fn updateTextureFromBuffer(
        &self,
        bindingSizeInBytes: usize,
        offsetSizeInBytes: usize,
        commandEncoder: &CommandEncoder,
    ) {
        let (width, height) = StorageTextureSize(bindingSizeInBytes, self.m_bufferStructure);
        let mut source = super::webgpu_decl::WGPUTexelCopyBufferInfo::default();
        source.layout.offset = offsetSizeInBytes as u64;
        source.layout.bytesPerRow = 2048
            * crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::StorageBufferElementSizeInBytes(
                self.m_bufferStructure,
            );
        source.buffer = self.base.submittedBuffer().Get();
        let mut destination = WGPUTexelCopyTextureInfo::default();
        destination.texture = self.m_texture.Get();
        let extent = WGPUExtent3D {
            width,
            height,
            depthOrArrayLayers: 1,
        };
        unsafe { commandEncoder.CopyBufferToTexture(&source, &destination, &extent) };
    }
}

impl BufferRingContract for StorageTextureBufferWebGPU {
    fn bufferRing(&self) -> &BufferRing {
        &self.base.base
    }
    fn bufferRingMut(&mut self) -> &mut BufferRing {
        &mut self.base.base
    }
    fn onMapBuffer(&mut self, bufferIdx: i32, mapSizeInBytes: usize) -> *mut core::ffi::c_void {
        self.base.onMapBuffer(bufferIdx, mapSizeInBytes)
    }
    fn onUnmapAndSubmitBuffer(&mut self, bufferIdx: i32, mapSizeInBytes: usize) {
        self.base.onUnmapAndSubmitBuffer(bufferIdx, mapSizeInBytes)
    }
}

impl BufferRingWebGPUApi for StorageTextureBufferWebGPU {
    fn submittedBuffer(&self) -> Buffer {
        self.base.submittedBuffer()
    }
    fn textureView(&self) -> Option<TextureView> {
        Some((&*self.m_textureView).clone())
    }
}

impl Drop for StorageTextureBufferWebGPU {
    fn drop(&mut self) {
        unsafe {
            std::mem::ManuallyDrop::drop(&mut self.m_textureView);
            std::mem::ManuallyDrop::drop(&mut self.m_texture);
            std::mem::ManuallyDrop::drop(&mut self.base);
        }
    }
}

pub(crate) fn makeUniformBufferRing(
    context: &RenderContextWebGPUImpl,
    capacityInBytes: usize,
) -> Box<dyn BufferRingWebGPUApi> {
    let capacity = capacityInBytes.max(256);
    assert_eq!(capacity % 256, 0);
    Box::new(BufferWebGPU::new(
        (&*context.m_device).clone(),
        (&*context.m_queue).clone(),
        capacity,
        super::webgpu_cpp_decl::BufferUsage::Uniform,
    ))
}

pub(crate) fn makeStorageBufferRing(
    context: &RenderContextWebGPUImpl,
    capacityInBytes: usize,
    bufferStructure: StorageBufferStructure,
) -> Box<dyn BufferRingWebGPUApi> {
    if context.m_capabilities.polyfillVertexStorageBuffers {
        Box::new(StorageTextureBufferWebGPU::new(
            (&*context.m_device).clone(),
            (&*context.m_queue).clone(),
            capacityInBytes,
            bufferStructure,
        ))
    } else {
        Box::new(BufferWebGPU::new(
            (&*context.m_device).clone(),
            (&*context.m_queue).clone(),
            capacityInBytes,
            super::webgpu_cpp_decl::BufferUsage::Storage,
        ))
    }
}

pub(crate) fn makeVertexBufferRing(
    context: &RenderContextWebGPUImpl,
    capacityInBytes: usize,
) -> Box<dyn BufferRingWebGPUApi> {
    Box::new(BufferWebGPU::new(
        (&*context.m_device).clone(),
        (&*context.m_queue).clone(),
        capacityInBytes,
        super::webgpu_cpp_decl::BufferUsage::Vertex,
    ))
}

fn newBlitTextureAsDrawPipeline(context: &RenderContextWebGPUImpl) -> BlitTextureAsDrawPipeline {
    let device = context.device();
    let entries = [
        textureLayoutEntry(
            IMAGE_TEXTURE_IDX,
            WGPUShaderStage_Fragment,
            WGPUTextureSampleType_Float,
        ),
        samplerLayoutEntry(WEBGPU_IMAGE_SAMPLER_IDX, WGPUShaderStage_Fragment),
    ];
    let perDrawBindGroupLayout = createLayout(&device, &entries);
    let layouts = [
        context.m_emptyBindingsLayout.Get(),
        perDrawBindGroupLayout.Get(),
    ];
    debug_assert_eq!(PER_DRAW_BINDINGS_SET, 1);
    let mut pipelineLayoutDescriptor = WGPUPipelineLayoutDescriptor::default();
    pipelineLayoutDescriptor.bindGroupLayoutCount = layouts.len();
    pipelineLayoutDescriptor.bindGroupLayouts = layouts.as_ptr();
    let pipelineLayout = unsafe { device.CreatePipelineLayout(&pipelineLayoutDescriptor) };

    let vertex = compileShaderModuleWGSL(
        &device,
        WGSL_BLIT_TEXTURE_AS_DRAW_FILTERED_WEBGPU_VERT,
        "blit_texture_as_draw_filtered.webgpu.vert",
    );
    let fragment = compileShaderModuleWGSL(
        &device,
        WGSL_BLIT_TEXTURE_AS_DRAW_FILTERED_WEBGPU_FRAG,
        "blit_texture_as_draw_filtered.webgpu.frag",
    );
    let mut colorTarget = WGPUColorTargetState::default();
    colorTarget.format = TextureFormat::RGBA8Unorm.into();
    let mut fragmentState = WGPUFragmentState::default();
    fragmentState.module = fragment.Get();
    fragmentState.entryPoint = stringView("main");
    fragmentState.targetCount = 1;
    fragmentState.targets = &colorTarget;
    let mut descriptor = WGPURenderPipelineDescriptor::default();
    descriptor.label = stringView("RIVE_BlitTextureAsDrawPipeline");
    descriptor.layout = pipelineLayout.Get();
    descriptor.vertex.module = vertex.Get();
    descriptor.vertex.entryPoint = stringView("main");
    descriptor.primitive.topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleStrip.into();
    descriptor.fragment = &fragmentState;
    let renderPipeline = unsafe { device.CreateRenderPipeline(&descriptor) };
    BlitTextureAsDrawPipeline {
        m_perDrawBindGroupLayout: std::mem::ManuallyDrop::new(perDrawBindGroupLayout),
        m_renderPipeline: std::mem::ManuallyDrop::new(renderPipeline),
    }
}

pub(crate) fn generateMipmaps(context: &mut RenderContextWebGPUImpl, texture: &WagyuTexture) {
    let encoder = unsafe { context.m_device.CreateCommandEncoder(std::ptr::null()) };
    if context.m_blitTextureAsDrawPipeline.is_none() {
        *context.m_blitTextureAsDrawPipeline =
            Some(Box::new(newBlitTextureAsDrawPipeline(context)));
    }
    let pipeline = context
        .m_blitTextureAsDrawPipeline
        .as_ref()
        .expect("mipmap blit pipeline");
    let mut textureViewDescriptor = WGPUTextureViewDescriptor::default();
    textureViewDescriptor.baseMipLevel = 0;
    textureViewDescriptor.mipLevelCount = 1;
    let mut sourceView = unsafe { texture.CreateView(&textureViewDescriptor) };
    for level in 1..unsafe { texture.GetMipLevelCount() } {
        textureViewDescriptor.baseMipLevel = level;
        let destinationView = unsafe { texture.CreateView(&textureViewDescriptor) };
        let mut attachment = WGPURenderPassColorAttachment::default();
        attachment.view = destinationView.Get();
        attachment.loadOp = super::webgpu_cpp_decl::LoadOp::Clear.into();
        attachment.storeOp = super::webgpu_cpp_decl::StoreOp::Store.into();
        let mut passDescriptor = WGPURenderPassDescriptor::default();
        passDescriptor.label = stringView("RIVE_MipMap_Generation_Pass");
        passDescriptor.colorAttachmentCount = 1;
        passDescriptor.colorAttachments = &attachment;
        let pass = unsafe { encoder.BeginRenderPass(&passDescriptor) };

        let mut textureEntry = WGPUBindGroupEntry::default();
        textureEntry.binding = IMAGE_TEXTURE_IDX;
        textureEntry.textureView = sourceView.Get();
        let mut samplerEntry = WGPUBindGroupEntry::default();
        samplerEntry.binding = WEBGPU_IMAGE_SAMPLER_IDX;
        samplerEntry.sampler = context.m_imageSamplers[BilinearClampImageSamplerKey as usize].Get();
        let entries = [textureEntry, samplerEntry];
        let mut bindGroupDescriptor = WGPUBindGroupDescriptor::default();
        bindGroupDescriptor.layout = pipeline.m_perDrawBindGroupLayout.Get();
        bindGroupDescriptor.entryCount = entries.len();
        bindGroupDescriptor.entries = entries.as_ptr();
        let bindings = unsafe { context.m_device.CreateBindGroup(&bindGroupDescriptor) };
        unsafe {
            pass.SetBindGroup(
                PER_DRAW_BINDINGS_SET as u32,
                bindings.Get(),
                0,
                std::ptr::null(),
            );
            pass.SetPipeline(pipeline.m_renderPipeline.Get());
            pass.Draw(4, 1, 0, 0);
            pass.End();
        }
        sourceView = destinationView;
    }
    let commands = unsafe { encoder.Finish(std::ptr::null()) };
    let raw = commands.Get();
    unsafe { context.m_queue.Submit(1, &raw) };
}

pub(crate) fn makeImageTexture(
    context: &mut RenderContextWebGPUImpl,
    width: u32,
    height: u32,
    mipLevelCount: u32,
    format: GPUTextureFormat,
    imageData: &[u8],
    blockWidth: u8,
    blockHeight: u8,
    _srgb: bool,
    generateRemainingMips: bool,
) -> rcp<RiveTexture> {
    let (wgpuFormat, bytesPerBlock, compressed) = match format {
        GPUTextureFormat::rgba32 => {
            assert!(blockWidth == 1 && blockHeight == 1);
            (TextureFormat::RGBA8Unorm, 4u32, false)
        }
        GPUTextureFormat::bc7 => (TextureFormat::BC7RGBAUnorm, 16, true),
        GPUTextureFormat::astc => {
            let index = crate::mechanical_port::source::decoders::include::rive::decoders::astc_footprints_hpp::astcFootprintIndex(
                blockWidth,
                blockHeight,
            );
            if index < 0 {
                debug_assert!(false, "unsupported ASTC block footprint");
                return rcp::new();
            }
            (
                TextureFormat(TextureFormat::ASTC4x4Unorm.0 + 2 * index as u32),
                16,
                true,
            )
        }
        GPUTextureFormat::etc2 => (TextureFormat::ETC2RGBA8Unorm, 16, true),
        _ => {
            debug_assert!(false, "unsupported format");
            return rcp::new();
        }
    };
    debug_assert!(
        !(generateRemainingMips && compressed),
        "WebGPU mip generation is undefined on compressed formats"
    );

    let mut usage = (TextureUsage::TextureBinding | TextureUsage::CopyDst).intoBitmask();
    if generateRemainingMips && mipLevelCount > 1 {
        #[cfg(feature = "native-wagyu-experimental")]
        {
            usage |= TextureUsage::CopySrc;
        }
        #[cfg(not(feature = "native-wagyu-experimental"))]
        {
            usage |= TextureUsage::RenderAttachment;
        }
    }
    let mut textureDesc = WGPUTextureDescriptor::default();
    textureDesc.usage = usage.into();
    textureDesc.dimension = super::webgpu_cpp_decl::TextureDimension::e2D.into();
    textureDesc.size.width = width;
    textureDesc.size.height = height;
    textureDesc.size.depthOrArrayLayers = 1;
    textureDesc.format = wgpuFormat.into();
    textureDesc.mipLevelCount = mipLevelCount;
    textureDesc.sampleCount = 1;
    let texture = unsafe { context.m_device.CreateTexture(&textureDesc) };

    let levelsToUpload = if generateRemainingMips {
        1
    } else {
        mipLevelCount
    };
    let mut sourceOffset = 0usize;
    for level in 0..levelsToUpload {
        let levelWidth = (width >> level).max(1);
        let levelHeight = (height >> level).max(1);
        let blocksX = levelWidth.div_ceil(u32::from(blockWidth));
        let blocksY = levelHeight.div_ceil(u32::from(blockHeight));
        let bytesPerRow = blocksX * bytesPerBlock;
        let levelBytes = bytesPerRow as usize * blocksY as usize;
        let Some(levelData) = imageData.get(sourceOffset..sourceOffset + levelBytes) else {
            return rcp::new();
        };
        let mut destination = WGPUTexelCopyTextureInfo::default();
        destination.texture = texture.Get();
        destination.mipLevel = level;
        let mut layout = super::webgpu_decl::WGPUTexelCopyBufferLayout::default();
        layout.bytesPerRow = bytesPerRow;
        let extent = WGPUExtent3D {
            width: levelWidth,
            height: levelHeight,
            depthOrArrayLayers: 1,
        };
        unsafe {
            context.m_queue.WriteTexture(
                &destination,
                levelData.as_ptr().cast(),
                levelBytes,
                &layout,
                &extent,
            )
        };
        sourceOffset += levelBytes;
    }
    if generateRemainingMips && mipLevelCount > 1 {
        generateMipmaps(context, &texture);
    }
    let derived = make_rcp(|| *TextureWebGPUImpl::new(width, height, texture));
    unsafe { static_rcp_cast(derived) }
}

fn resizeSampledRenderTexture(
    device: &Device,
    slot: &mut WagyuTexture,
    viewSlot: &mut TextureView,
    width: u32,
    height: u32,
    format: TextureFormat,
) {
    *slot = makeTexture(
        device,
        (TextureUsage::RenderAttachment | TextureUsage::TextureBinding).intoBitmask(),
        width.max(1),
        height.max(1),
        format,
        1,
    );
    *viewSlot = makeView(slot);
}

fn invalidate_cached_flush_bind_groups(context: &RenderContextWebGPUImpl) {
    context.m_cachedFlushBindGroups.borrow_mut().clear();
}

const MAX_CACHED_FLUSH_BIND_GROUPS: usize = 64;

enum MaybeCachedBindGroup {
    /// Borrowed raw handle owned by `context.m_cachedFlushBindGroups` (which
    /// only trims excess entries at the start of `flush`, never mid-flush).
    Cached(super::webgpu_decl::WGPUBindGroup),
    /// Uncached one-shot bind group released on drop.
    Owned(BindGroup),
}

impl MaybeCachedBindGroup {
    fn get(&self) -> super::webgpu_decl::WGPUBindGroup {
        match self {
            Self::Cached(raw) => *raw,
            Self::Owned(group) => group.Get(),
        }
    }
}

fn cached_flush_bind_group(
    context: &RenderContextWebGPUImpl,
    layout: super::webgpu_decl::WGPUBindGroupLayout,
    entries: &[WGPUBindGroupEntry],
) -> MaybeCachedBindGroup {
    if entries.len() > 9 {
        let mut descriptor = WGPUBindGroupDescriptor::default();
        descriptor.layout = layout;
        descriptor.entryCount = entries.len();
        descriptor.entries = entries.as_ptr();
        return MaybeCachedBindGroup::Owned(unsafe {
            context.m_device.CreateBindGroup(&descriptor)
        });
    }
    let mut key_entries = [(0u32, 0usize, 0u64, 0u64, 0usize, 0usize); 9];
    for (idx, entry) in entries.iter().enumerate() {
        key_entries[idx] = (
            entry.binding,
            entry.buffer as usize,
            entry.offset,
            entry.size,
            entry.sampler as usize,
            entry.textureView as usize,
        );
    }
    let key = (layout as usize, entries.len() as u8, key_entries);
    {
        let cache = context.m_cachedFlushBindGroups.borrow();
        if let Some((_, existing)) = cache.iter().find(|(k, _)| *k == key) {
            return MaybeCachedBindGroup::Cached(existing.Get());
        }
    }
    let mut descriptor = WGPUBindGroupDescriptor::default();
    descriptor.layout = layout;
    descriptor.entryCount = entries.len();
    descriptor.entries = entries.as_ptr();
    let created = unsafe { context.m_device.CreateBindGroup(&descriptor) };
    let mut cache = context.m_cachedFlushBindGroups.borrow_mut();
    // Never evict mid-flush while earlier cached handles may still be live.
    if cache.len() < MAX_CACHED_FLUSH_BIND_GROUPS + 8 {
        let raw = created.Get();
        cache.push((key, created));
        MaybeCachedBindGroup::Cached(raw)
    } else {
        MaybeCachedBindGroup::Owned(created)
    }
}

fn next_atomic_backing_allocation(
    current_allocated: u64,
    required: u64,
    max_allocation: u64,
) -> Option<u64> {
    if required == 0 {
        return (current_allocated != 0).then_some(0);
    }
    // Retain the high-water allocation across mixed-size render targets (for
    // example, an offscreen canvas rendered alongside a HiDPI swapchain in the
    // same frame) instead of shrinking and reallocating tens of megabytes of
    // storage buffers every frame. Zero-size teardown above still frees VRAM.
    if required <= current_allocated {
        return None;
    }
    let aligned_limit = max_allocation & !4095;
    let with_headroom = required
        .saturating_add(required / 4)
        .next_multiple_of(4096);
    let target = if aligned_limit >= required {
        with_headroom.min(aligned_limit)
    } else {
        required
    };
    Some(target.max(required))
}

pub(crate) fn resizeGradientTexture(
    context: &mut RenderContextWebGPUImpl,
    width: u32,
    height: u32,
) {
    invalidate_cached_flush_bind_groups(context);
    resizeSampledRenderTexture(
        &context.m_device,
        &mut context.m_gradientTexture,
        &mut context.m_gradientTextureView,
        width,
        height,
        TextureFormat::RGBA8Unorm,
    );
}

pub(crate) fn resizeTessellationTexture(
    context: &mut RenderContextWebGPUImpl,
    width: u32,
    height: u32,
) {
    invalidate_cached_flush_bind_groups(context);
    resizeSampledRenderTexture(
        &context.m_device,
        &mut context.m_tessVertexTexture,
        &mut context.m_tessVertexTextureView,
        width,
        height,
        TextureFormat::RGBA32Uint,
    );
}

pub(crate) fn resizeFeatherAtlasTexture(
    context: &mut RenderContextWebGPUImpl,
    width: u32,
    height: u32,
) {
    invalidate_cached_flush_bind_groups(context);
    resizeSampledRenderTexture(
        &context.m_device,
        &mut context.m_featherAtlasTexture,
        &mut context.m_featherAtlasTextureView,
        width,
        height,
        TextureFormat::R16Float,
    );
}

pub(crate) fn resizeAtomicCoverageBacking(
    context: &mut RenderContextWebGPUImpl,
    width: u32,
    height: u32,
) {
    const BUFFER_IMAGE_TILE_SIZE: u64 = 32;
    let required = u64::from(height)
        .next_multiple_of(BUFFER_IMAGE_TILE_SIZE)
        * u64::from(width).next_multiple_of(BUFFER_IMAGE_TILE_SIZE)
        * std::mem::size_of::<u32>() as u64;
    context.m_atomicPLSBackingBufferSize = required;
    if let Some(next_allocated) = next_atomic_backing_allocation(
        context.m_atomicPLSAllocatedBufferSize,
        required,
        context.m_maxAtomicBackingBufferSize,
    ) {
        invalidate_cached_flush_bind_groups(context);
        context.m_atomicPLSAllocatedBufferSize = next_allocated;
        *context.m_atomicPLSColorBuffer = Buffer::default();
        *context.m_atomicPLSClipBuffer = Buffer::default();
        *context.m_atomicPLSCoverageBuffer = Buffer::default();
    }
}

fn atomicPLSBuffer(device: &Device, slot: &mut Buffer, size: u64) -> Buffer {
    if slot.Get().is_null() {
        let mut desc = super::webgpu_decl::WGPUBufferDescriptor::default();
        desc.usage = super::webgpu_cpp_decl::BufferUsage::Storage.into();
        desc.size = size;
        *slot = unsafe { device.CreateBuffer(&desc) };
    }
    slot.clone()
}

pub(crate) fn atomicPLSColorBuffer(context: &mut RenderContextWebGPUImpl) -> Buffer {
    let size = context
        .m_atomicPLSAllocatedBufferSize
        .max(context.m_atomicPLSBackingBufferSize);
    atomicPLSBuffer(
        &context.m_device,
        &mut context.m_atomicPLSColorBuffer,
        size,
    )
}

pub(crate) fn atomicPLSClipBuffer(context: &mut RenderContextWebGPUImpl) -> Buffer {
    let size = context
        .m_atomicPLSAllocatedBufferSize
        .max(context.m_atomicPLSBackingBufferSize);
    atomicPLSBuffer(
        &context.m_device,
        &mut context.m_atomicPLSClipBuffer,
        size,
    )
}

pub(crate) fn atomicPLSCoverageBuffer(context: &mut RenderContextWebGPUImpl) -> Buffer {
    let size = context
        .m_atomicPLSAllocatedBufferSize
        .max(context.m_atomicPLSBackingBufferSize);
    atomicPLSBuffer(
        &context.m_device,
        &mut context.m_atomicPLSCoverageBuffer,
        size,
    )
}

pub(crate) fn newContext(
    adapter: Adapter,
    device: Device,
    queue: Queue,
    contextOptions: ContextOptions,
) -> RenderContextWebGPUImpl {
    let mut context = RenderContextWebGPUImpl {
        base: std::mem::ManuallyDrop::new(RenderContextHelperImpl::new(
            RenderContextImpl::default(),
        )),
        m_device: std::mem::ManuallyDrop::new(device),
        m_queue: std::mem::ManuallyDrop::new(queue),
        m_contextOptions: contextOptions,
        m_capabilities: Capabilities::default(),
        m_drawPipelineLayouts: std::mem::ManuallyDrop::new(std::array::from_fn(|_| None)),
        m_loadStoreEXTPipelines: std::mem::ManuallyDrop::new(Default::default()),
        m_loadStoreEXTVertexShader: std::mem::ManuallyDrop::new(ShaderModule::default()),
        m_loadStoreEXTUniforms: std::mem::ManuallyDrop::new(None),
        m_blitTextureAsDrawPipeline: std::mem::ManuallyDrop::new(None),
        m_colorRampPipeline: std::mem::ManuallyDrop::new(None),
        m_gradientTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_gradientTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_tessellatePipeline: std::mem::ManuallyDrop::new(None),
        m_tessSpanIndexBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_tessVertexTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_tessVertexTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_featherAtlasPipeline: std::mem::ManuallyDrop::new(None),
        m_featherAtlasTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_featherAtlasTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_drawPipelines: std::mem::ManuallyDrop::new(Default::default()),
        m_wgslShaderModules: std::mem::ManuallyDrop::new(Default::default()),
        m_imageSamplers: std::mem::ManuallyDrop::new(std::array::from_fn(|_| Sampler::default())),
        m_samplerBindings: std::mem::ManuallyDrop::new(BindGroup::default()),
        m_emptyBindingsLayout: std::mem::ManuallyDrop::new(BindGroupLayout::default()),
        m_pathPatchVertexBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_pathPatchIndexBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_imageRectVertexBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_imageRectIndexBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_gaussianIntegralTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_gaussianIntegralTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_atomicPLSBackingBufferSize: 0,
        m_atomicPLSAllocatedBufferSize: 0,
        m_maxAtomicBackingBufferSize: 128 * 1024 * 1024,
        m_atomicPLSColorBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_atomicPLSClipBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_atomicPLSCoverageBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_nullTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_nullTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_nullStorageBuffer: std::mem::ManuallyDrop::new(Buffer::default()),
        m_nullImageBindGroups: std::mem::ManuallyDrop::new(std::cell::RefCell::new(Vec::new())),
        m_cachedFlushBindGroups: std::mem::ManuallyDrop::new(std::cell::RefCell::new(Vec::new())),
        m_lastFlushRingPtrs: std::cell::Cell::new([0; 4]),
    };

    let mut limits = WGPULimits::default();
    let mut compatibilityLimits = WGPUCompatibilityModeLimits::default();
    if contextOptions.compatibilityMode {
        limits.nextInChain = &mut compatibilityLimits.chain;
    }
    let limitsValid = unsafe { context.m_device.GetLimits(&mut limits).asBool() };
    let mut adapterInfo = AdapterInfo::default();
    if unsafe { adapter.GetInfo(&mut adapterInfo) }.asBool() {
        context.m_capabilities.backendType = BackendType::from(adapterInfo.asRaw().backendType);
    }

    let mut maxStorageBuffersInVertexStage = WGPU_LIMIT_U32_UNDEFINED;
    if limitsValid {
        maxStorageBuffersInVertexStage = if contextOptions.compatibilityMode {
            compatibilityLimits.maxStorageBuffersInVertexStage
        } else {
            limits.maxStorageBuffersPerShaderStage
        };
        const DEFAULT_MAX_STORAGE_BINDING_SIZE: u64 = 128 * 1024 * 1024;
        let max_storage_binding = if limits.maxStorageBufferBindingSize != 0
            && limits.maxStorageBufferBindingSize != super::webgpu_decl::WGPU_LIMIT_U64_UNDEFINED
        {
            limits.maxStorageBufferBindingSize
        } else {
            DEFAULT_MAX_STORAGE_BINDING_SIZE
        };
        let max_buffer_size = if limits.maxBufferSize != 0
            && limits.maxBufferSize != super::webgpu_decl::WGPU_LIMIT_U64_UNDEFINED
        {
            limits.maxBufferSize
        } else {
            u64::MAX
        };
        context.m_maxAtomicBackingBufferSize = max_storage_binding.min(max_buffer_size);
    }
    if maxStorageBuffersInVertexStage == WGPU_LIMIT_U32_UNDEFINED {
        maxStorageBuffersInVertexStage = if contextOptions.compatibilityMode {
            0
        } else {
            8
        };
    }
    if maxStorageBuffersInVertexStage
        < crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::kMaxStorageBuffers
            as u32
    {
        debug_assert!(contextOptions.compatibilityMode);
        context.m_capabilities.polyfillVertexStorageBuffers = true;
    }

    let has_hardware_pls = context.m_capabilities.plsType != PixelLocalStorageType::none;
    let features = &mut context.base.base.m_platformFeatures;
    features.supportsAtomicMode = limitsValid && limits.maxStorageBuffersPerShaderStage >= 3;
    if !features.supportsAtomicMode {
        eprint!(
            "WARNING: atomic mode disabled because deviceLimits.maxStorageBuffersPerShaderStage is not at least 3."
        );
    }
    features.atomicPLSInitNeedsDraw = true;
    // Standard WebGPU lacks mid-pass storage barriers, so each atomic sort
    // group ends and re-opens the render pass. Using coalesced storage color
    // output keeps intermediate passes on a discarded attachment (zero
    // full-target DRAM load/store) and writes the swapchain once at resolve.
    features.avoidFixedFunctionAtomicColorOutput = !has_hardware_pls;
    features.supportsBlendAdvancedKHR = false;
    features.supportsBlendAdvancedCoherentKHR = false;
    features.supportsClipPlanes = unsafe {
        context
            .m_device
            .HasFeature(FeatureName::ClipDistances.into())
            .asBool()
    };
    features.clipSpaceBottomUp = true;
    features.framebufferBottomUp = false;
    features.msaaColorPreserveNeedsDraw = true;
    // WebGPU emulates dynamic state using multiple pipelines per draw pipeline.
    features.supportsPipelineDynamicState = true;
    features.supportsTextureCompressionBC = unsafe {
        context
            .m_device
            .HasFeature(FeatureName::TextureCompressionBC.into())
            .asBool()
    };
    features.supportsTextureCompressionASTC = unsafe {
        context
            .m_device
            .HasFeature(FeatureName::TextureCompressionASTC.into())
            .asBool()
    };
    features.supportsTextureCompressionETC2 = unsafe {
        context
            .m_device
            .HasFeature(FeatureName::TextureCompressionETC2.into())
            .asBool()
    };
    context
}

fn bufferLayoutEntry(binding: u32, visibility: u64, ty: i32) -> WGPUBindGroupLayoutEntry {
    let mut entry = WGPUBindGroupLayoutEntry::default();
    entry.binding = binding;
    entry.visibility = visibility;
    entry.buffer.r#type = ty;
    entry
}

fn textureLayoutEntry(binding: u32, visibility: u64, sampleType: i32) -> WGPUBindGroupLayoutEntry {
    let mut entry = WGPUBindGroupLayoutEntry::default();
    entry.binding = binding;
    entry.visibility = visibility;
    entry.texture.sampleType = sampleType;
    entry.texture.viewDimension = WGPUTextureViewDimension_2D;
    entry
}

fn samplerLayoutEntry(binding: u32, visibility: u64) -> WGPUBindGroupLayoutEntry {
    let mut entry = WGPUBindGroupLayoutEntry::default();
    entry.binding = binding;
    entry.visibility = visibility;
    entry.sampler.r#type = WGPUSamplerBindingType_Filtering;
    entry
}

fn createLayout(device: &Device, entries: &[WGPUBindGroupLayoutEntry]) -> BindGroupLayout {
    let descriptor = WGPUBindGroupLayoutDescriptor {
        nextInChain: std::ptr::null_mut(),
        label: WGPUStringView::default(),
        entryCount: entries.len(),
        entries: entries.as_ptr(),
    };
    unsafe { device.CreateBindGroupLayout(&descriptor) }
}

fn newDrawPipelineLayout(
    context: &RenderContextWebGPUImpl,
    interlockMode: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode,
) -> DrawPipelineLayout {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode;

    let vertex = WGPUShaderStage_Vertex;
    let fragment = WGPUShaderStage_Fragment;
    let vertexFragment = vertex | fragment;
    let (pathVisibility, paintVisibility) = if interlockMode == InterlockMode::atomics {
        (vertexFragment, fragment)
    } else {
        (vertex, vertex)
    };
    let polyfill = context.m_capabilities.polyfillVertexStorageBuffers;
    let storageOrTexture = |binding, visibility, sampleType| {
        if polyfill {
            textureLayoutEntry(binding, visibility, sampleType)
        } else {
            bufferLayoutEntry(binding, visibility, WGPUBufferBindingType_ReadOnlyStorage)
        }
    };
    let perFlushEntries = [
        bufferLayoutEntry(
            FLUSH_UNIFORM_BUFFER_IDX,
            vertexFragment,
            WGPUBufferBindingType_Uniform,
        ),
        storageOrTexture(PATH_BUFFER_IDX, pathVisibility, WGPUTextureSampleType_Uint),
        storageOrTexture(
            PAINT_AUX_BUFFER_IDX,
            paintVisibility,
            WGPUTextureSampleType_UnfilterableFloat,
        ),
        storageOrTexture(CONTOUR_BUFFER_IDX, vertex, WGPUTextureSampleType_Uint),
        textureLayoutEntry(
            GAUSSIAN_INTEGRAL_TEXTURE_IDX,
            vertexFragment,
            WGPUTextureSampleType_Float,
        ),
        textureLayoutEntry(TESS_VERTEX_TEXTURE_IDX, vertex, WGPUTextureSampleType_Uint),
        textureLayoutEntry(
            FEATHER_ATLAS_TEXTURE_IDX,
            fragment,
            WGPUTextureSampleType_Float,
        ),
        textureLayoutEntry(GRAD_TEXTURE_IDX, fragment, WGPUTextureSampleType_Float),
        textureLayoutEntry(DST_COLOR_TEXTURE_IDX, fragment, WGPUTextureSampleType_Float),
    ];
    let mut layouts: [BindGroupLayout; WEBGPU_BINDINGS_SET_COUNT] =
        std::array::from_fn(|_| BindGroupLayout::default());
    layouts[PER_FLUSH_BINDINGS_SET] = createLayout(&context.m_device, &perFlushEntries);

    let perDrawEntries = [
        textureLayoutEntry(IMAGE_TEXTURE_IDX, fragment, WGPUTextureSampleType_Float),
        samplerLayoutEntry(WEBGPU_IMAGE_SAMPLER_IDX, fragment),
    ];
    layouts[PER_DRAW_BINDINGS_SET] = createLayout(&context.m_device, &perDrawEntries);

    if interlockMode == InterlockMode::atomics {
        let atomicEntries = [
            bufferLayoutEntry(COLOR_PLANE_IDX, fragment, WGPUBufferBindingType_Storage),
            bufferLayoutEntry(CLIP_PLANE_IDX, fragment, WGPUBufferBindingType_Storage),
            bufferLayoutEntry(COVERAGE_PLANE_IDX, fragment, WGPUBufferBindingType_Storage),
        ];
        layouts[PLS_TEXTURE_BINDINGS_SET] = createLayout(&context.m_device, &atomicEntries);
    } else if interlockMode == InterlockMode::rasterOrdering
        && context.m_capabilities.plsType
            == PixelLocalStorageType::VK_EXT_rasterization_order_attachment_access
    {
        let mut inputLayout = WGPUWagyuInputTextureBindingLayout {
            chain: super::webgpu_decl::WGPUChainedStruct {
                next: std::ptr::null_mut(),
                sType: WGPUSType_WagyuInputTextureBindingLayout,
            },
            viewDimension: WGPUTextureViewDimension_2D,
        };
        let entries: [WGPUBindGroupLayoutEntry; 4] = std::array::from_fn(|index| {
            let mut entry = WGPUBindGroupLayoutEntry::default();
            entry.nextInChain = &mut inputLayout.chain;
            entry.binding = index as u32;
            entry.visibility = fragment;
            entry
        });
        layouts[PLS_TEXTURE_BINDINGS_SET] = createLayout(&context.m_device, &entries);
    } else {
        layouts[PLS_TEXTURE_BINDINGS_SET] = (&*context.m_emptyBindingsLayout).clone();
    }

    let samplerEntries = [
        samplerLayoutEntry(GRAD_TEXTURE_IDX, fragment),
        samplerLayoutEntry(GAUSSIAN_INTEGRAL_TEXTURE_IDX, vertexFragment),
        samplerLayoutEntry(FEATHER_ATLAS_TEXTURE_IDX, fragment),
    ];
    layouts[WEBGPU_SAMPLER_BINDINGS_SET] = createLayout(&context.m_device, &samplerEntries);

    let rawLayouts: [WGPUBindGroupLayout; WEBGPU_BINDINGS_SET_COUNT] =
        std::array::from_fn(|index| layouts[index].Get());
    let mut descriptor = WGPUPipelineLayoutDescriptor::default();
    descriptor.bindGroupLayoutCount = rawLayouts.len();
    descriptor.bindGroupLayouts = rawLayouts.as_ptr();
    let pipelineLayout = unsafe { context.m_device.CreatePipelineLayout(&descriptor) };
    DrawPipelineLayout {
        m_perFlushBindingLayoutEntries: perFlushEntries,
        m_bindGroupLayouts: std::mem::ManuallyDrop::new(layouts),
        m_pipelineLayout: std::mem::ManuallyDrop::new(pipelineLayout),
    }
}

pub(crate) fn drawPipelineLayout(
    context: &mut RenderContextWebGPUImpl,
    mode: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode,
) -> &DrawPipelineLayout {
    let index = mode as usize;
    assert!(index < INTERLOCK_MODE_COUNT);
    if context.m_drawPipelineLayouts[index].is_none() {
        let layout = newDrawPipelineLayout(context, mode);
        context.m_drawPipelineLayouts[index] = Some(Box::new(layout));
    }
    context.m_drawPipelineLayouts[index]
        .as_deref()
        .expect("draw pipeline layout")
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn makeDrawPipeline(
    context: &mut RenderContextWebGPUImpl,
    drawType: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType,
    shaderFeatures: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderFeatures,
    interlockMode: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode,
    shaderMiscFlags: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderMiscFlags,
    framebufferFormat: TextureFormat,
    vertexShaderModule: super::webgpu_decl::WGPUShaderModule,
    fragmentShaderModule: super::webgpu_decl::WGPUShaderModule,
    vertexShaderSource: Option<&str>,
    fragmentShaderSource: Option<&str>,
    pipelineState: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::PipelineState,
    msaa: bool,
) -> super::webgpu_cpp_decl::RenderPipeline {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        BlendEquation, DrawType, ImageMeshInstance, ImageRectInstance, ImageRectVertex,
        InterlockMode, PatchVertex, ShaderFeatures, ShaderMiscFlags, TriangleVertex,
    };

    assert!(!msaa || interlockMode == InterlockMode::depthStencil);
    let mut attributes = Vec::<WGPUVertexAttribute>::new();
    let mut vertexBufferLayouts = Vec::<WGPUVertexBufferLayout>::new();
    let topology;
    match drawType {
        DrawType::midpointFanPatches
        | DrawType::midpointFanCenterAAPatches
        | DrawType::outerCurvePatches => {
            for index in 0..2 {
                let mut attribute = WGPUVertexAttribute::default();
                attribute.format = super::webgpu_cpp_decl::VertexFormat::Float32x4.into();
                attribute.offset = (index * 4 * std::mem::size_of::<f32>()) as u64;
                attribute.shaderLocation = index as u32;
                attributes.push(attribute);
            }
            let mut layout = WGPUVertexBufferLayout::default();
            layout.attributeCount = attributes.len();
            layout.attributes = attributes.as_ptr();
            layout.arrayStride = std::mem::size_of::<PatchVertex>() as u64;
            layout.stepMode = super::webgpu_cpp_decl::VertexStepMode::Vertex.into();
            vertexBufferLayouts.push(layout);
            topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleList;
        }
        DrawType::stencilOuterCubicBorrowedCoverage
        | DrawType::stencilOuterCubicReset
        | DrawType::stencilOuterCubicWinding
        | DrawType::stencilOuterCubicCover
        | DrawType::stencilOuterCubics
        | DrawType::stencilMidpointFanBorrowedCoverage
        | DrawType::stencilDynamicMidpointFans
        | DrawType::stencilDynamicOuterCubics
        | DrawType::stencilMidpointFans
        | DrawType::stencilMidpointFanReset
        | DrawType::stencilMidpointFanWinding
        | DrawType::stencilMidpointFanCover
        | DrawType::depthStrokes
        | DrawType::depthAAStrokes
        | DrawType::depthAAOuterHairline => {
            // Depth/stencil paths derive all attributes from the vertex index.
            assert!(attributes.is_empty());
            assert!(vertexBufferLayouts.is_empty());
            topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleList;
        }
        DrawType::clipReset | DrawType::interiorTriangulation | DrawType::featherAtlasBlit => {
            let mut attribute = WGPUVertexAttribute::default();
            attribute.format = super::webgpu_cpp_decl::VertexFormat::Float32x3.into();
            attributes.push(attribute);
            let mut layout = WGPUVertexBufferLayout::default();
            layout.attributeCount = 1;
            layout.attributes = attributes.as_ptr();
            layout.arrayStride = std::mem::size_of::<TriangleVertex>() as u64;
            layout.stepMode = super::webgpu_cpp_decl::VertexStepMode::Vertex.into();
            vertexBufferLayouts.push(layout);
            topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleList;
        }
        DrawType::imageRect => {
            let mut position = WGPUVertexAttribute::default();
            position.format = super::webgpu_cpp_decl::VertexFormat::Float32x4.into();
            attributes.push(position);
            appendImageDrawInstanceAttribs(&mut attributes, ImageRectInstance::getAttributes());
            assert_eq!(attributes.len(), 1 + IMAGE_RECT_ATTRIB_COUNT);
            let mut vertices = WGPUVertexBufferLayout::default();
            vertices.attributeCount = 1;
            vertices.attributes = attributes.as_ptr();
            vertices.arrayStride = std::mem::size_of::<ImageRectVertex>() as u64;
            vertices.stepMode = super::webgpu_cpp_decl::VertexStepMode::Vertex.into();
            let mut instances = WGPUVertexBufferLayout::default();
            instances.attributeCount = IMAGE_RECT_ATTRIB_COUNT;
            instances.attributes = unsafe { attributes.as_ptr().add(1) };
            instances.arrayStride = std::mem::size_of::<ImageRectInstance>() as u64;
            instances.stepMode = super::webgpu_cpp_decl::VertexStepMode::Instance.into();
            vertexBufferLayouts.extend([vertices, instances]);
            topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleList;
        }
        DrawType::imageMesh => {
            for location in 0..2 {
                let mut attribute = WGPUVertexAttribute::default();
                attribute.format = super::webgpu_cpp_decl::VertexFormat::Float32x2.into();
                attribute.shaderLocation = location;
                attributes.push(attribute);
            }
            appendImageDrawInstanceAttribs(&mut attributes, ImageMeshInstance::getAttributes());
            assert_eq!(attributes.len(), 2 + IMAGE_MESH_ATTRIB_COUNT);
            for index in 0..2 {
                let mut layout = WGPUVertexBufferLayout::default();
                layout.attributeCount = 1;
                layout.attributes = unsafe { attributes.as_ptr().add(index) };
                layout.arrayStride = (2 * std::mem::size_of::<f32>()) as u64;
                layout.stepMode = super::webgpu_cpp_decl::VertexStepMode::Vertex.into();
                vertexBufferLayouts.push(layout);
            }
            let mut instances = WGPUVertexBufferLayout::default();
            instances.attributeCount = IMAGE_MESH_ATTRIB_COUNT;
            instances.attributes = unsafe { attributes.as_ptr().add(2) };
            instances.arrayStride = std::mem::size_of::<ImageMeshInstance>() as u64;
            instances.stepMode = super::webgpu_cpp_decl::VertexStepMode::Instance.into();
            vertexBufferLayouts.push(instances);
            topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleList;
        }
        DrawType::renderPassInitialize | DrawType::renderPassResolve => {
            topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleStrip;
        }
    }

    let usingPLSInputAttachments = matches!(
        interlockMode,
        InterlockMode::rasterOrdering | InterlockMode::clockwise
    ) && context.m_capabilities.plsType
        == PixelLocalStorageType::VK_EXT_rasterization_order_attachment_access;
    let mut wagyuColorTargetState = super::webgpu_wagyu_decl::WGPUWagyuColorTargetState {
        chain: super::webgpu_decl::WGPUChainedStruct {
            next: std::ptr::null_mut(),
            sType: super::webgpu_wagyu_decl::WGPUSType_WagyuColorTargetState,
        },
        usedAsInput: super::webgpu_decl::WGPUOptionalBool_True,
    };
    let extraColorTargetState = if usingPLSInputAttachments {
        &mut wagyuColorTargetState.chain as *mut _
    } else {
        std::ptr::null_mut()
    };

    let makeBlendComponent = || {
        let mut component = super::webgpu_decl::WGPUBlendComponent::default();
        component.operation = wgpuBlendOperation(pipelineState.blendEquation);
        component.srcFactor = super::webgpu_cpp_decl::BlendFactor::One.into();
        component.dstFactor = wgpuDstBlendFactor(pipelineState.blendEquation);
        component
    };
    let blendState = WGPUBlendState {
        color: makeBlendComponent(),
        alpha: makeBlendComponent(),
    };
    let mut colorAttachments = Vec::<WGPUColorTargetState>::with_capacity(PLS_PLANE_COUNT);
    let mut color = WGPUColorTargetState::default();
    color.nextInChain = extraColorTargetState;
    color.format = framebufferFormat.into();
    color.blend = if pipelineState.blendEquation == BlendEquation::none {
        std::ptr::null()
    } else {
        &blendState
    };
    color.writeMask = if pipelineState.colorWriteEnabled {
        super::webgpu_decl::WGPUColorWriteMask_All
    } else {
        super::webgpu_decl::WGPUColorWriteMask_None
    };
    colorAttachments.push(color);
    if usingPLSInputAttachments {
        for format in [
            TextureFormat::R32Uint,
            framebufferFormat,
            TextureFormat::R32Uint,
        ] {
            let mut attachment = WGPUColorTargetState::default();
            attachment.nextInChain = extraColorTargetState;
            attachment.format = format.into();
            attachment.writeMask = super::webgpu_decl::WGPUColorWriteMask_All;
            colorAttachments.push(attachment);
        }
        assert_eq!(SCRATCH_COLOR_PLANE_IDX, 2);
        assert_eq!(colorAttachments.len(), PLS_PLANE_COUNT);
    }

    let permutationFlags = shaderPermutationFlags(drawType, shaderFeatures, shaderMiscFlags);
    let vertexConstants = buildConstantEntries(vertexShaderSource, &permutationFlags);
    let fragmentConstants = buildConstantEntries(fragmentShaderSource, &permutationFlags);

    let mut fragmentState = WGPUFragmentState::default();
    fragmentState.module = fragmentShaderModule;
    fragmentState.entryPoint = stringView("main");
    fragmentState.constantCount = fragmentConstants.len();
    fragmentState.constants = fragmentConstants.as_ptr();
    fragmentState.targetCount = colorAttachments.len();
    fragmentState.targets = colorAttachments.as_ptr();
    #[cfg(feature = "native-wagyu-experimental")]
    let mut inputAttachments: [super::webgpu_wagyu_decl::WGPUWagyuInputAttachmentState;
        PLS_PLANE_COUNT] =
        std::array::from_fn(
            |index| super::webgpu_wagyu_decl::WGPUWagyuInputAttachmentState {
                format: colorAttachments[index].format,
                usedAsColor: super::webgpu_decl::WGPUOptionalBool_True,
            },
        );
    #[cfg(feature = "native-wagyu-experimental")]
    let mut wagyuFragmentState = super::webgpu_wagyu_decl::WGPUWagyuFragmentState {
        chain: super::webgpu_decl::WGPUChainedStruct {
            next: std::ptr::null_mut(),
            sType: super::webgpu_wagyu_decl::WGPUSType_WagyuFragmentState,
        },
        inputCount: PLS_PLANE_COUNT,
        inputs: inputAttachments.as_mut_ptr(),
        featureFlags: super::webgpu_wagyu_decl::WGPUWagyuFragmentStateFeaturesFlags_RasterizationOrderAttachmentAccess,
    };
    #[cfg(feature = "native-wagyu-experimental")]
    if usingPLSInputAttachments {
        fragmentState.nextInChain = &mut wagyuFragmentState.chain;
    }

    let label = format!(
        "RIVE_Draw{{drawType={},interlockMode={}}}",
        drawType as u8, interlockMode as u8
    );
    let pipelineLayout = drawPipelineLayout(context, interlockMode)
        .m_pipelineLayout
        .Get();
    let mut descriptor = WGPURenderPipelineDescriptor::default();
    descriptor.label = stringView(&label);
    descriptor.layout = pipelineLayout;
    descriptor.vertex.module = vertexShaderModule;
    descriptor.vertex.entryPoint = stringView("main");
    descriptor.vertex.constantCount = vertexConstants.len();
    descriptor.vertex.constants = vertexConstants.as_ptr();
    descriptor.vertex.bufferCount = vertexBufferLayouts.len();
    descriptor.vertex.buffers = if vertexBufferLayouts.is_empty() {
        std::ptr::null()
    } else {
        vertexBufferLayouts.as_ptr()
    };
    descriptor.primitive.topology = topology.into();
    descriptor.primitive.frontFace = RIVE_FRONT_FACE.into();
    descriptor.primitive.cullMode = wgpuCullMode(pipelineState.cullFace);
    descriptor.multisample.count = if msaa { MSAASampleCount } else { 1 };
    descriptor.multisample.mask = u32::MAX;
    descriptor.fragment = &fragmentState;

    let mut depthStencilState = super::webgpu_decl::WGPUDepthStencilState::default();
    if interlockMode == InterlockMode::depthStencil {
        depthStencilState.format = TextureFormat::Depth24PlusStencil8.into();
        depthStencilState.depthWriteEnabled = if pipelineState.depthWriteEnabled {
            super::webgpu_decl::WGPUOptionalBool_True
        } else {
            super::webgpu_decl::WGPUOptionalBool_False
        };
        depthStencilState.depthCompare = if pipelineState.depthTestEnabled {
            super::webgpu_cpp_decl::CompareFunction::Greater.into()
        } else {
            super::webgpu_cpp_decl::CompareFunction::Always.into()
        };
        depthStencilState.stencilFront = if pipelineState.stencilTestEnabled {
            wgpuStencilFaceState(pipelineState.stencilFrontOps)
        } else {
            disabledStencilFaceState()
        };
        depthStencilState.stencilBack = if pipelineState.stencilTestEnabled {
            wgpuStencilFaceState(if pipelineState.stencilDoubleSided {
                pipelineState.stencilBackOps
            } else {
                pipelineState.stencilFrontOps
            })
        } else {
            disabledStencilFaceState()
        };
        depthStencilState.stencilReadMask = u32::from(pipelineState.stencilCompareMask);
        depthStencilState.stencilWriteMask = u32::from(pipelineState.stencilWriteMask);
        descriptor.depthStencil = &depthStencilState;
    }
    unsafe { context.m_device.CreateRenderPipeline(&descriptor) }
}

#[cfg(any(test, feature = "native-wagyu-experimental"))]
fn addGlslDefine(output: &mut String, name: &str) {
    output.push_str("#define ");
    output.push_str(name);
    output.push_str(" true\n");
}

#[cfg(feature = "native-wagyu-experimental")]
#[allow(clippy::too_many_arguments)]
fn compilePLSDrawShaders(
    context: &RenderContextWebGPUImpl,
    drawType: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType,
    shaderFeatures: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderFeatures,
    interlockMode: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode,
    shaderMiscFlags: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderMiscFlags,
    targetIsGLFBO0: bool,
) -> (ShaderModule, ShaderModule) {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        DrawType, InterlockMode, ShaderFeatures, ShaderMiscFlags,
    };

    assert!(matches!(
        interlockMode,
        InterlockMode::rasterOrdering | InterlockMode::clockwise
    ));
    let (language, version) = if context.m_capabilities.backendType == BackendType::OpenGLES {
        (
            super::webgpu_wagyu_decl::WGPUWagyuShaderLanguage_GLSLRAW,
            "#version 310 es",
        )
    } else {
        (
            super::webgpu_wagyu_decl::WGPUWagyuShaderLanguage_GLSL,
            "#version 460",
        )
    };
    let mut common = String::new();
    if context.m_capabilities.backendType == BackendType::OpenGLES {
        if !targetIsGLFBO0 {
            addGlslDefine(&mut common, GLSL_POST_INVERT_Y);
        }
        common.push_str(&format!(
            "#define {GLSL_BASE_INSTANCE_UNIFORM_NAME} {BASE_INSTANCE_UNIFORM_NAME}\n"
        ));
    } else {
        addGlslDefine(&mut common, GLSL_TARGET_SPIRV);
        addGlslDefine(&mut common, GLSL_USE_WEBGPU_SAMPLERS);
    }
    match context.m_capabilities.plsType {
        PixelLocalStorageType::GL_EXT_shader_pixel_local_storage => {
            common.push_str("#ifdef GL_EXT_shader_pixel_local_storage\n");
            addGlslDefine(&mut common, GLSL_PLS_IMPL_EXT_NATIVE);
            common.push_str("#else\n#extension GL_EXT_samplerless_texture_functions : enable\n");
            addGlslDefine(&mut common, GLSL_PLS_IMPL_NONE);
            common.push_str("#endif\n");
        }
        PixelLocalStorageType::VK_EXT_rasterization_order_attachment_access => {
            common.push_str("#extension GL_EXT_samplerless_texture_functions : enable\n");
            addGlslDefine(&mut common, GLSL_PLS_IMPL_SUBPASS_LOAD);
        }
        PixelLocalStorageType::none => {
            common.push_str("#extension GL_EXT_samplerless_texture_functions : enable\n");
            addGlslDefine(&mut common, GLSL_PLS_IMPL_NONE);
        }
    }
    if context.m_capabilities.polyfillVertexStorageBuffers {
        addGlslDefine(&mut common, GLSL_DISABLE_SHADER_STORAGE_BUFFERS);
    }
    match drawType {
        DrawType::midpointFanPatches
        | DrawType::midpointFanCenterAAPatches
        | DrawType::outerCurvePatches => {
            addGlslDefine(&mut common, GLSL_DRAW_PATH);
            addGlslDefine(&mut common, GLSL_ENABLE_INSTANCE_INDEX);
        }
        DrawType::interiorTriangulation => addGlslDefine(&mut common, GLSL_DRAW_INTERIOR_TRIANGLES),
        DrawType::featherAtlasBlit => addGlslDefine(&mut common, GLSL_FEATHER_ATLAS_BLIT),
        DrawType::imageMesh => {
            addGlslDefine(&mut common, GLSL_DRAW_IMAGE);
            addGlslDefine(&mut common, GLSL_DRAW_IMAGE_MESH);
        }
        DrawType::imageRect => {
            addGlslDefine(&mut common, GLSL_DRAW_IMAGE);
            addGlslDefine(&mut common, GLSL_DRAW_IMAGE_RECT);
            unreachable!("imageRect is not a PLS draw type in the pinned Wagyu source")
        }
        _ => unreachable!("MSAA/control draw type in a PLS shader family"),
    }
    let shaderFeatureDefines = [
        (ShaderFeatures::ENABLE_CLIPPING, GLSL_ENABLE_CLIPPING),
        (ShaderFeatures::ENABLE_CLIP_RECT, GLSL_ENABLE_CLIP_RECT),
        (
            ShaderFeatures::ENABLE_ADVANCED_BLEND,
            GLSL_ENABLE_ADVANCED_BLEND,
        ),
        (ShaderFeatures::ENABLE_FEATHER, GLSL_ENABLE_FEATHER),
        (
            ShaderFeatures::ENABLE_MODULATED_IMAGE,
            GLSL_ENABLE_MODULATED_IMAGE,
        ),
        (ShaderFeatures::ENABLE_EVEN_ODD, GLSL_ENABLE_EVEN_ODD),
        (
            ShaderFeatures::ENABLE_NESTED_CLIPPING,
            GLSL_ENABLE_NESTED_CLIPPING,
        ),
        (
            ShaderFeatures::ENABLE_HSL_BLEND_MODES,
            GLSL_ENABLE_HSL_BLEND_MODES,
        ),
        (ShaderFeatures::ENABLE_DITHER, GLSL_ENABLE_DITHER),
        (
            ShaderFeatures::ENABLE_ANGULAR_GRADIENT,
            GLSL_ENABLE_ANGULAR_GRADIENT,
        ),
    ];
    assert_eq!(
        shaderFeatureDefines.len(),
        crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderFeatureCount
    );
    for (feature, name) in shaderFeatureDefines {
        if shaderFeatures.0 & feature.0 != 0 {
            addGlslDefine(&mut common, name);
        }
    }
    if shaderMiscFlags.has(ShaderMiscFlags::fixedFunctionColorOutput) {
        addGlslDefine(&mut common, GLSL_FIXED_FUNCTION_COLOR_OUTPUT);
    }
    if shaderMiscFlags.has(ShaderMiscFlags::clockwiseFill) {
        addGlslDefine(&mut common, GLSL_CLOCKWISE_FILL);
    }
    if shaderMiscFlags.has(ShaderMiscFlags::borrowedCoveragePass) {
        addGlslDefine(&mut common, GLSL_BORROWED_COVERAGE_PASS);
    }
    appendGlslParts(
        &mut common,
        &[GLSL_GLSL, GLSL_CONSTANTS, GLSL_FLUSH_UNIFORMS, GLSL_COMMON],
    );
    if shaderFeatures.0 & ShaderFeatures::ENABLE_ADVANCED_BLEND.0 != 0 {
        common.push_str(GLSL_ADVANCED_BLEND);
        common.push('\n');
    }
    common.push_str("#define ");
    common.push_str(GLSL_OPTIONALLY_FLAT);
    if !context.platformFeatures().avoidFlatVaryings {
        common.push_str(" flat");
    }
    common.push('\n');
    match drawType {
        DrawType::midpointFanPatches
        | DrawType::midpointFanCenterAAPatches
        | DrawType::outerCurvePatches
        | DrawType::interiorTriangulation => {
            appendGlslParts(
                &mut common,
                &[
                    GLSL_DRAW_PATH_COMMON,
                    GLSL_GRADIENT_PACKING_COMMON,
                    GLSL_DRAW_PATH_VERT,
                ],
            );
            common.push_str(if interlockMode == InterlockMode::rasterOrdering {
                GLSL_DRAW_RASTER_ORDER_PATH_FRAG
            } else if shaderMiscFlags.has(ShaderMiscFlags::clipUpdateOnly) {
                GLSL_DRAW_CLOCKWISE_CLIP_FRAG
            } else {
                GLSL_DRAW_CLOCKWISE_PATH_FRAG
            });
        }
        DrawType::featherAtlasBlit => {
            appendGlslParts(
                &mut common,
                &[
                    GLSL_DRAW_PATH_COMMON,
                    GLSL_GRADIENT_PACKING_COMMON,
                    GLSL_DRAW_PATH_VERT,
                    GLSL_DRAW_MESH_FRAG,
                ],
            );
        }
        DrawType::imageMesh => {
            appendGlslParts(
                &mut common,
                &[GLSL_DRAW_IMAGE_MESH_VERT, GLSL_DRAW_MESH_FRAG],
            );
        }
        _ => unreachable!("non-PLS draw type reached PLS shader composition"),
    }
    let vertex =
        format!("{version}\n#pragma shader_stage(vertex)\n#define {GLSL_VERTEX} true\n{common}");
    let fragment = format!(
        "{version}\n#pragma shader_stage(fragment)\n#define {GLSL_FRAGMENT} true\n{common}"
    );
    (
        compileShaderModuleWagyu(&context.m_device, &vertex, language),
        compileShaderModuleWagyu(&context.m_device, &fragment, language),
    )
}

fn cachedWGSLDrawShader(
    context: &mut RenderContextWebGPUImpl,
    source: &'static str,
    label: &str,
) -> super::webgpu_decl::WGPUShaderModule {
    let key = source.as_ptr() as usize;
    if let Some(existing) = context.m_wgslShaderModules.get(&key) {
        return existing.Get();
    }
    let module = compileShaderModuleWGSL(&context.m_device, source, label);
    let raw = module.Get();
    context.m_wgslShaderModules.insert(key, module);
    raw
}

fn atomicUbershaderFeatures(
    combinedShaderFeatures: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderFeatures,
    drawType: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType,
    shaderMiscFlags: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderMiscFlags,
    fixedFunctionColorOutput: bool,
    platformFeatures: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::PlatformFeatures,
) -> crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderFeatures {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        InterlockMode, ShaderFeatures, ShaderFeaturesMaskForDraw, UbershaderFeaturesMaskFor,
    };
    let drawMask = ShaderFeaturesMaskForDraw(drawType, InterlockMode::atomics);
    let mut requested = ShaderFeatures(combinedShaderFeatures.0 & drawMask.0);
    // In WebGPU coalesced atomic mode (!fixedFunctionColorOutput), the storage
    // color buffer is always bound and the non-fixedcolor WGSL fragment shaders
    // branch dynamically on per-path blendMode != 0. Unifying
    // ENABLE_ADVANCED_BLEND into the single ubershader prevents mid-gesture
    // pipeline compilation whenever an advanced-blend shape enters or leaves
    // the viewport.
    if !fixedFunctionColorOutput {
        requested = ShaderFeatures(
            (requested.0 | ShaderFeatures::ENABLE_ADVANCED_BLEND.0) & drawMask.0,
        );
    }
    UbershaderFeaturesMaskFor(
        requested,
        drawType,
        InterlockMode::atomics,
        shaderMiscFlags,
        platformFeatures,
    )
}

#[allow(clippy::too_many_arguments)]
fn drawPipelineKey(
    drawType: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType,
    shaderFeatures: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderFeatures,
    interlockMode: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode,
    shaderMiscFlags: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderMiscFlags,
    drawContents: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawContents,
    fixedFunctionColorOutput: bool,
    blendMode: nux_render_api::BlendMode,
    framebufferFormat: TextureFormat,
    msaa: bool,
    targetIsGLFBO0: bool,
    platformFeatures: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::PlatformFeatures,
) -> u64 {
    let mut pipelineKey =
        crate::mechanical_port::source::renderer::src::gpu_cpp::getPipelineUniqueKey(
            drawType,
            shaderFeatures,
            interlockMode,
            shaderMiscFlags,
            drawContents,
            fixedFunctionColorOutput,
            blendMode,
            platformFeatures,
        );
    pipelineKey = pipelineKey << 1 | u64::from(msaa);
    pipelineKey = pipelineKey << 1 | u64::from(targetIsGLFBO0);
    assert!(matches!(
        framebufferFormat,
        TextureFormat::BGRA8Unorm | TextureFormat::RGBA8Unorm
    ));
    pipelineKey = pipelineKey << 1 | u64::from(framebufferFormat == TextureFormat::BGRA8Unorm);
    pipelineKey = pipelineKey << 1
        | u64::from(
            crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::drawTypeHasPipelineDynamicState(drawType),
        );
    pipelineKey
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn newDrawPipeline(
    context: &mut RenderContextWebGPUImpl,
    drawType: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType,
    shaderFeatures: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderFeatures,
    interlockMode: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode,
    shaderMiscFlags: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderMiscFlags,
    drawContents: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawContents,
    blendMode: nux_render_api::BlendMode,
    flushFixedFunctionColorOutput: bool,
    framebufferFormat: TextureFormat,
    msaa: bool,
    targetIsGLFBO0: bool,
) -> super::render_context_webgpu_decl::DrawPipeline {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        DrawType, InterlockMode, ShaderFeatures, ShaderMiscFlags,
    };

    let passTypes = if crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::drawTypeHasPipelineDynamicState(drawType) {
        assert_eq!(interlockMode, InterlockMode::depthStencil);
        vec![DrawType::stencilMidpointFanBorrowedCoverage, DrawType::stencilMidpointFans, DrawType::stencilMidpointFanReset]
    } else {
        vec![drawType]
    };
    let mut passes: Vec<_> = passTypes
        .into_iter()
        .map(
            |passDrawType| super::render_context_webgpu_decl::DrawPipelinePass {
                pipelineState: makeDrawPipelineState(
                    context,
                    passDrawType,
                    interlockMode,
                    shaderMiscFlags,
                    drawContents,
                    flushFixedFunctionColorOutput,
                    blendMode,
                ),
                renderPipeline: super::webgpu_cpp_decl::RenderPipeline::default(),
            },
        )
        .collect();

    let fixedColor = shaderMiscFlags.has(ShaderMiscFlags::fixedFunctionColorOutput);
    let (_ownedPlsModules, vertexModule, fragmentModule, vertexSource, fragmentSource): (
        Option<(ShaderModule, ShaderModule)>,
        super::webgpu_decl::WGPUShaderModule,
        super::webgpu_decl::WGPUShaderModule,
        Option<&'static str>,
        Option<&'static str>,
    ) = match interlockMode {
            InterlockMode::rasterOrdering | InterlockMode::clockwise => {
                #[cfg(feature = "native-wagyu-experimental")]
                {
                    let (vertex, fragment) = compilePLSDrawShaders(
                        context,
                        drawType,
                        shaderFeatures,
                        interlockMode,
                        shaderMiscFlags,
                        targetIsGLFBO0,
                    );
                    let vertexRaw = vertex.Get();
                    let fragmentRaw = fragment.Get();
                    (Some((vertex, fragment)), vertexRaw, fragmentRaw, None, None)
                }
                #[cfg(not(feature = "native-wagyu-experimental"))]
                {
                    unreachable!("PLS interlock modes require RIVE_WAGYU")
                }
            }
        InterlockMode::atomics => {
            let (vertex, fragment, vertexLabel, fragmentLabel) = match drawType {
                DrawType::midpointFanPatches
                | DrawType::midpointFanCenterAAPatches
                | DrawType::outerCurvePatches => (
                    WGSL_ATOMIC_DRAW_PATH_WEBGPU_VERT,
                    if fixedColor {
                        WGSL_ATOMIC_DRAW_PATH_WEBGPU_FIXEDCOLOR_FRAG
                    } else {
                        WGSL_ATOMIC_DRAW_PATH_WEBGPU_FRAG
                    },
                    "atomic_draw_path.webgpu.vert",
                    "atomic_draw_path.webgpu.frag",
                ),
                DrawType::interiorTriangulation => (
                    WGSL_ATOMIC_DRAW_INTERIOR_TRIANGLES_WEBGPU_VERT,
                    if fixedColor {
                        WGSL_ATOMIC_DRAW_INTERIOR_TRIANGLES_WEBGPU_FIXEDCOLOR_FRAG
                    } else {
                        WGSL_ATOMIC_DRAW_INTERIOR_TRIANGLES_WEBGPU_FRAG
                    },
                    "atomic_draw_interior_triangles.webgpu.vert",
                    "atomic_draw_interior_triangles.webgpu.frag",
                ),
                DrawType::featherAtlasBlit => (
                    WGSL_ATOMIC_DRAW_ATLAS_BLIT_WEBGPU_VERT,
                    if fixedColor {
                        WGSL_ATOMIC_DRAW_ATLAS_BLIT_WEBGPU_FIXEDCOLOR_FRAG
                    } else {
                        WGSL_ATOMIC_DRAW_ATLAS_BLIT_WEBGPU_FRAG
                    },
                    "atomic_draw_atlas_blit.webgpu.vert",
                    "atomic_draw_atlas_blit.webgpu.frag",
                ),
                DrawType::imageRect => (
                    WGSL_ATOMIC_DRAW_IMAGE_RECT_WEBGPU_VERT,
                    if fixedColor {
                        WGSL_ATOMIC_DRAW_IMAGE_RECT_WEBGPU_FIXEDCOLOR_FRAG
                    } else {
                        WGSL_ATOMIC_DRAW_IMAGE_RECT_WEBGPU_FRAG
                    },
                    "atomic_draw_image_rect.webgpu.vert",
                    "atomic_draw_image_rect.webgpu.frag",
                ),
                DrawType::imageMesh => (
                    WGSL_ATOMIC_DRAW_IMAGE_MESH_WEBGPU_VERT,
                    if fixedColor {
                        WGSL_ATOMIC_DRAW_IMAGE_MESH_WEBGPU_FIXEDCOLOR_FRAG
                    } else {
                        WGSL_ATOMIC_DRAW_IMAGE_MESH_WEBGPU_FRAG
                    },
                    "atomic_draw_image_mesh.webgpu.vert",
                    "atomic_draw_image_mesh.webgpu.frag",
                ),
                DrawType::renderPassResolve if fixedColor => (
                    WGSL_ATOMIC_RESOLVE_WEBGPU_VERT,
                    WGSL_ATOMIC_RESOLVE_WEBGPU_FIXEDCOLOR_FRAG,
                    "atomic_resolve.webgpu.vert",
                    "atomic_resolve.webgpu.frag",
                ),
                DrawType::renderPassResolve => {
                    assert!(shaderMiscFlags.has(ShaderMiscFlags::coalescedResolveAndTransfer));
                    (
                        WGSL_ATOMIC_RESOLVE_COALESCED_WEBGPU_VERT,
                        WGSL_ATOMIC_RESOLVE_COALESCED_WEBGPU_FRAG,
                        "atomic_resolve_coalesced.webgpu.vert",
                        "atomic_resolve_coalesced.webgpu.frag",
                    )
                }
                DrawType::renderPassInitialize => (
                    WGSL_ATOMIC_INIT_WEBGPU_VERT,
                    if fixedColor {
                        WGSL_ATOMIC_INIT_WEBGPU_FIXEDCOLOR_FRAG
                    } else {
                        WGSL_ATOMIC_INIT_WEBGPU_FRAG
                    },
                    "atomic_init.webgpu.vert",
                    "atomic_init.webgpu.frag",
                ),
                _ => unreachable!("non-atomic draw type in atomic shader selection"),
            };
            (
                None,
                cachedWGSLDrawShader(context, vertex, vertexLabel),
                cachedWGSLDrawShader(context, fragment, fragmentLabel),
                Some(vertex),
                Some(fragment),
            )
        }
        InterlockMode::depthStencil => {
            let clipRect = shaderFeatures.0 & ShaderFeatures::ENABLE_CLIP_RECT.0 != 0;
            let (vertex, fragment, vertexLabel, fragmentLabel) = match drawType {
                DrawType::stencilOuterCubicBorrowedCoverage
                | DrawType::stencilOuterCubicReset
                | DrawType::stencilOuterCubicWinding
                | DrawType::stencilOuterCubicCover
                | DrawType::stencilOuterCubics
                | DrawType::stencilMidpointFanBorrowedCoverage
                | DrawType::stencilDynamicMidpointFans
                | DrawType::stencilDynamicOuterCubics
                | DrawType::stencilMidpointFans
                | DrawType::stencilMidpointFanReset
                | DrawType::stencilMidpointFanWinding
                | DrawType::stencilMidpointFanCover
                | DrawType::depthStrokes
                | DrawType::depthAAStrokes
                | DrawType::depthAAOuterHairline => {
                    let vertex = match (
                        context.m_capabilities.polyfillVertexStorageBuffers,
                        clipRect,
                    ) {
                        (true, true) => {
                            WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_NOSSBO_VERT
                        }
                        (true, false) => WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_NOSSBO_NOCLIPDISTANCE_VERT,
                        (false, true) => {
                            WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_VERT
                        }
                        (false, false) => WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_NOCLIPDISTANCE_VERT,
                    };
                    (
                        vertex,
                        if fixedColor {
                            WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_FIXEDCOLOR_FRAG
                        } else {
                            WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_FRAG
                        },
                        "draw_depthstencil_path.webgpu.vert",
                        "draw_depthstencil_path.webgpu.frag",
                    )
                }
                DrawType::clipReset => (
                    WGSL_DRAW_DEPTHSTENCIL_TRIANGLES_NOCOLOR_VERT,
                    WGSL_DRAW_DEPTHSTENCIL_TRIANGLES_NOCOLOR_FRAG,
                    "draw_depthstencil_triangles_nocolor.vert",
                    "draw_depthstencil_triangles_nocolor.frag",
                ),
                DrawType::featherAtlasBlit => {
                    let vertex = match (
                        context.m_capabilities.polyfillVertexStorageBuffers,
                        clipRect,
                    ) {
                        (true, true) => WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_NOSSBO_VERT,
                        (true, false) => WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_NOSSBO_NOCLIPDISTANCE_VERT,
                        (false, true) => {
                            WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_VERT
                        }
                        (false, false) => WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_NOCLIPDISTANCE_VERT,
                    };
                    (
                        vertex,
                        if fixedColor {
                            WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_FIXEDCOLOR_FRAG
                        } else {
                            WGSL_DRAW_DEPTHSTENCIL_ATLAS_BLIT_WEBGPU_FRAG
                        },
                        "draw_depthstencil_atlas_blit.webgpu.vert",
                        "draw_depthstencil_atlas_blit.webgpu.frag",
                    )
                }
                DrawType::imageMesh => (
                    if clipRect {
                        WGSL_DRAW_DEPTHSTENCIL_IMAGE_MESH_WEBGPU_VERT
                    } else {
                        WGSL_DRAW_DEPTHSTENCIL_IMAGE_MESH_WEBGPU_NOCLIPDISTANCE_VERT
                    },
                    if fixedColor {
                        WGSL_DRAW_DEPTHSTENCIL_IMAGE_MESH_WEBGPU_FIXEDCOLOR_FRAG
                    } else {
                        WGSL_DRAW_DEPTHSTENCIL_IMAGE_MESH_WEBGPU_FRAG
                    },
                    "draw_depthstencil_image_mesh.webgpu.vert",
                    "draw_depthstencil_image_mesh.webgpu.frag",
                ),
                DrawType::renderPassInitialize => (
                    WGSL_BLIT_TEXTURE_AS_DRAW_FILTERED_WEBGPU_VERT,
                    WGSL_BLIT_TEXTURE_AS_DRAW_FILTERED_WEBGPU_FRAG,
                    "blit_texture_as_draw_filtered.webgpu.vert",
                    "blit_texture_as_draw_filtered.webgpu.frag",
                ),
                _ => unreachable!("unsupported draw type in depthStencil shader selection"),
            };
            (
                None,
                cachedWGSLDrawShader(context, vertex, vertexLabel),
                cachedWGSLDrawShader(context, fragment, fragmentLabel),
                Some(vertex),
                Some(fragment),
            )
        }
        InterlockMode::clockwiseAtomic => {
            unreachable!("clockwiseAtomic is not a WebGPU interlock mode")
        }
    };

    for pass in &mut passes {
        pass.renderPipeline = makeDrawPipeline(
            context,
            drawType,
            shaderFeatures,
            interlockMode,
            shaderMiscFlags,
            framebufferFormat,
            vertexModule,
            fragmentModule,
            vertexSource,
            fragmentSource,
            &pass.pipelineState,
            msaa,
        );
    }
    super::render_context_webgpu_decl::DrawPipeline { m_passes: passes }
}

impl super::render_context_webgpu_decl::DrawPipeline {
    pub(crate) fn passCount(&self) -> u32 {
        self.m_passes.len() as u32
    }

    pub(crate) fn pipelineState(
        &self,
        passIdx: u32,
    ) -> &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::PipelineState
    {
        &self.m_passes[passIdx as usize].pipelineState
    }

    pub(crate) fn bind(&self, encoder: &super::webgpu_cpp_decl::RenderPassEncoder, passIdx: u32) {
        let pass = &self.m_passes[passIdx as usize];
        unsafe {
            encoder.SetPipeline(pass.renderPipeline.Get());
            if pass.pipelineState.stencilTestEnabled {
                encoder.SetStencilReference(u32::from(pass.pipelineState.stencilReference));
            }
        }
    }
}

fn makeDrawPipelineState(
    context: &RenderContextWebGPUImpl,
    drawType: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType,
    interlockMode: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode,
    shaderMiscFlags: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderMiscFlags,
    drawContents: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawContents,
    flushFixedFunctionColorOutput: bool,
    blendMode: nux_render_api::BlendMode,
) -> crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::PipelineState {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        DrawType, InterlockMode, ShaderMiscFlags,
    };
    let mut pipelineState =
        crate::mechanical_port::source::renderer::src::gpu_cpp::get_pipeline_state(
            drawType,
            interlockMode,
            shaderMiscFlags,
            drawContents,
            flushFixedFunctionColorOutput,
            blendMode,
            context.platformFeatures(),
        );
    if interlockMode == InterlockMode::atomics && !flushFixedFunctionColorOutput {
        if drawType == DrawType::renderPassResolve {
            assert!(shaderMiscFlags.has(ShaderMiscFlags::coalescedResolveAndTransfer));
            pipelineState.colorWriteEnabled = true;
        } else {
            assert!(!pipelineState.colorWriteEnabled);
        }
    }
    #[cfg(feature = "native-wagyu-experimental")]
    if matches!(
        interlockMode,
        InterlockMode::rasterOrdering | InterlockMode::clockwise
    ) && !flushFixedFunctionColorOutput
    {
        assert!(!pipelineState.colorWriteEnabled);
        pipelineState.colorWriteEnabled = true;
    }
    pipelineState
}

fn wgpuColorPremul(color: nux_render_api::ColorInt) -> super::webgpu_decl::WGPUColor {
    let alpha = ((color >> 24) & 0xff) as f64 / 255.0;
    super::webgpu_decl::WGPUColor {
        r: ((color >> 16) & 0xff) as f64 / 255.0 * alpha,
        g: ((color >> 8) & 0xff) as f64 / 255.0 * alpha,
        b: (color & 0xff) as f64 / 255.0 * alpha,
        a: alpha,
    }
}

trait DrawRenderPassApi {
    fn msaa(&self) -> bool;
    fn encoder(&self) -> &super::webgpu_cpp_decl::RenderPassEncoder;
    fn barrier(
        &mut self,
        batch: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawBatch,
    );
    fn end(&mut self);
}

struct DrawRenderPassBase {
    m_msaa: bool,
    m_impl: *mut RenderContextWebGPUImpl,
    m_desc: *const crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
    m_renderTarget: *mut RenderTargetWebGPU,
    m_commandEncoder: std::mem::ManuallyDrop<CommandEncoder>,
    m_encoder: std::mem::ManuallyDrop<super::webgpu_cpp_decl::RenderPassEncoder>,
}

impl DrawRenderPassBase {
    unsafe fn new(
        implementation: *mut RenderContextWebGPUImpl,
        descriptor: *const crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
        commandEncoder: CommandEncoder,
    ) -> Self {
        let renderTarget = unsafe {
            (*descriptor)
                .renderTarget
                .expect("flush renderTarget")
                .as_ptr()
                .cast::<RenderTargetWebGPU>()
        };
        Self {
            m_impl: implementation,
            m_desc: descriptor,
            m_msaa: unsafe { (*descriptor).msaaSampleCount > 1 },
            m_renderTarget: renderTarget,
            m_commandEncoder: std::mem::ManuallyDrop::new(commandEncoder),
            m_encoder: std::mem::ManuallyDrop::new(
                super::webgpu_cpp_decl::RenderPassEncoder::default(),
            ),
        }
    }

    fn end(&mut self) {
        if !self.m_encoder.Get().is_null() {
            unsafe { self.m_encoder.End() };
            *self.m_encoder = super::webgpu_cpp_decl::RenderPassEncoder::default();
        }
    }

    unsafe fn initDrawRenderPass(&self) {
        use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode;

        let target = unsafe { &*self.m_renderTarget };
        let implementation = unsafe { &*self.m_impl };
        unsafe {
            self.m_encoder.SetViewport(
                0.0,
                0.0,
                target.width() as f32,
                target.height() as f32,
                0.0,
                1.0,
            );
            self.m_encoder.SetBindGroup(
                WEBGPU_SAMPLER_BINDINGS_SET as u32,
                implementation.m_samplerBindings.Get(),
                0,
                std::ptr::null(),
            );
            let desc = &*self.m_desc;
            if desc.interlockMode == InterlockMode::atomics {
                // Work around an issue in atomic mode where some gms render just a
                // little outside of the draw bounds (causing the texture preserve
                // to fail). Don't do this in depthStencil mode because it fails to restore
                // properly
                // TODO: Figure out why this fails in depthStencil and also implement the
                // clipScissor functionality to get scissor working more completely
                let [left, top, width, height] = checkedScissorRect(&desc.renderTargetUpdateBounds);
                self.m_encoder.SetScissorRect(left, top, width, height);
            }
        }
    }
}

impl Drop for DrawRenderPassBase {
    fn drop(&mut self) {
        self.end();
        unsafe {
            std::mem::ManuallyDrop::drop(&mut self.m_encoder);
            std::mem::ManuallyDrop::drop(&mut self.m_commandEncoder);
        }
    }
}

struct PLSDrawRenderPass {
    base: DrawRenderPassBase,
}

impl PLSDrawRenderPass {
    unsafe fn new(
        implementation: *mut RenderContextWebGPUImpl,
        descriptor: *const crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
        commandEncoder: CommandEncoder,
    ) -> Self {
        use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::LoadAction;
        let mut pass = Self {
            base: unsafe { DrawRenderPassBase::new(implementation, descriptor, commandEncoder) },
        };
        let desc = unsafe { &*descriptor };
        let target = unsafe { &mut *pass.base.m_renderTarget };
        let colorLoadOp = if desc.colorLoadAction == LoadAction::preserveRenderTarget {
            super::webgpu_cpp_decl::LoadOp::Load
        } else {
            super::webgpu_cpp_decl::LoadOp::Clear
        };
        let mut targetClear = wgpuColorPremul(desc.colorClearValue);
        let mut zeroClear = super::webgpu_decl::WGPUColor::default();
        let mut plsAttachments = Vec::with_capacity(PLS_PLANE_COUNT);
        let mut framebuffer = super::webgpu_decl::WGPURenderPassColorAttachment::default();
        framebuffer.view = target.targetTextureView().Get();
        framebuffer.depthSlice = super::webgpu_decl::WGPU_DEPTH_SLICE_UNDEFINED;
        framebuffer.loadOp = colorLoadOp.into();
        framebuffer.storeOp = super::webgpu_cpp_decl::StoreOp::Store.into();
        framebuffer.clearValue = wgpuColorPremul(desc.colorClearValue);
        plsAttachments.push(framebuffer);

        let implementation = unsafe { &*implementation };
        let mut inputAttachments = Vec::with_capacity(PLS_PLANE_COUNT);
        let mut wagyuDescriptor = super::webgpu_wagyu_decl::WGPUWagyuRenderPassDescriptor {
            chain: super::webgpu_decl::WGPUChainedStruct {
                next: std::ptr::null_mut(),
                sType: super::webgpu_wagyu_decl::WGPUSType_WagyuRenderPassDescriptor,
            },
            inputAttachmentCount: 0,
            inputAttachments: std::ptr::null_mut(),
            pixelLocalStorageEnabled: super::webgpu_decl::WGPUOptionalBool_Undefined,
            pixelLocalStorageSize:
                super::webgpu_wagyu_decl::WGPU_WAGYU_PIXEL_LOCAL_STORAGE_SIZE_UNDEFINED,
        };
        if implementation.m_capabilities.plsType
            == PixelLocalStorageType::VK_EXT_rasterization_order_attachment_access
        {
            inputAttachments.push(
                super::webgpu_wagyu_decl::WGPUWagyuRenderPassInputAttachment {
                    view: target.targetTextureView().Get(),
                    clearValue: &mut targetClear,
                    loadOp: colorLoadOp.into(),
                    storeOp: super::webgpu_cpp_decl::StoreOp::Store.into(),
                },
            );
            for view in [
                clipTextureView(target),
                scratchColorTextureView(target),
                coverageTextureView(target),
            ] {
                let mut attachment = super::webgpu_decl::WGPURenderPassColorAttachment::default();
                attachment.view = view.Get();
                attachment.depthSlice = super::webgpu_decl::WGPU_DEPTH_SLICE_UNDEFINED;
                attachment.loadOp = super::webgpu_cpp_decl::LoadOp::Clear.into();
                attachment.storeOp = super::webgpu_cpp_decl::StoreOp::Discard.into();
                plsAttachments.push(attachment);
                inputAttachments.push(
                    super::webgpu_wagyu_decl::WGPUWagyuRenderPassInputAttachment {
                        view: view.Get(),
                        clearValue: &mut zeroClear,
                        loadOp: super::webgpu_cpp_decl::LoadOp::Clear.into(),
                        storeOp: super::webgpu_cpp_decl::StoreOp::Discard.into(),
                    },
                );
            }
            assert_eq!(plsAttachments.len(), PLS_PLANE_COUNT);
            assert_eq!(inputAttachments.len(), PLS_PLANE_COUNT);
            wagyuDescriptor.inputAttachmentCount = inputAttachments.len();
            wagyuDescriptor.inputAttachments = inputAttachments.as_mut_ptr();
        } else if implementation.m_capabilities.plsType
            == PixelLocalStorageType::GL_EXT_shader_pixel_local_storage
        {
            wagyuDescriptor.pixelLocalStorageEnabled = super::webgpu_decl::WGPUOptionalBool_True;
            if desc.fixedFunctionColorOutput {
                assert!(
                    implementation
                        .m_capabilities
                        .GL_EXT_shader_pixel_local_storage2
                );
                wagyuDescriptor.pixelLocalStorageSize = 2 * std::mem::size_of::<u32>() as u32;
            }
        }
        let mut passDescriptor = super::webgpu_decl::WGPURenderPassDescriptor::default();
        passDescriptor.label = stringView("RIVE_PLS_RenderPass");
        passDescriptor.nextInChain = &mut wagyuDescriptor.chain;
        passDescriptor.colorAttachmentCount = plsAttachments.len();
        passDescriptor.colorAttachments = plsAttachments.as_ptr();
        *pass.base.m_encoder =
            unsafe { pass.base.m_commandEncoder.BeginRenderPass(&passDescriptor) };
        unsafe { pass.base.initDrawRenderPass() };
        pass
    }
}

impl DrawRenderPassApi for PLSDrawRenderPass {
    fn msaa(&self) -> bool {
        self.base.m_msaa
    }
    fn encoder(&self) -> &super::webgpu_cpp_decl::RenderPassEncoder {
        &self.base.m_encoder
    }
    fn barrier(
        &mut self,
        _batch: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawBatch,
    ) {
        unreachable!("PLS dependencies resolve in hardware")
    }
    fn end(&mut self) {
        self.base.end()
    }
}

struct AtomicDrawRenderPass {
    base: std::mem::ManuallyDrop<DrawRenderPassBase>,
    m_plsBindings: std::mem::ManuallyDrop<MaybeCachedBindGroup>,
}

impl AtomicDrawRenderPass {
    unsafe fn new(
        implementation: *mut RenderContextWebGPUImpl,
        descriptor: *const crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
        commandEncoder: CommandEncoder,
    ) -> Self {
        use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType;
        let mut pass = Self {
            base: std::mem::ManuallyDrop::new(unsafe {
                DrawRenderPassBase::new(implementation, descriptor, commandEncoder)
            }),
            m_plsBindings: std::mem::ManuallyDrop::new(MaybeCachedBindGroup::Owned(
                BindGroup::default(),
            )),
        };
        let desc = unsafe { &*descriptor };
        let implementation = unsafe { &mut *implementation };
        let color = if desc.fixedFunctionColorOutput {
            (&*implementation.m_nullStorageBuffer).clone()
        } else {
            atomicPLSColorBuffer(implementation)
        };
        let buffers = [
            color,
            atomicPLSClipBuffer(implementation),
            atomicPLSCoverageBuffer(implementation),
        ];
        let entries: [WGPUBindGroupEntry; 3] = std::array::from_fn(|index| {
            let mut entry = WGPUBindGroupEntry::default();
            entry.binding = [COLOR_PLANE_IDX, CLIP_PLANE_IDX, COVERAGE_PLANE_IDX][index];
            entry.buffer = buffers[index].Get();
            entry
        });
        let layout = drawPipelineLayout(implementation, desc.interlockMode).m_bindGroupLayouts
            [PLS_TEXTURE_BINDINGS_SET]
            .Get();
        *pass.m_plsBindings = cached_flush_bind_group(implementation, layout, &entries);
        unsafe { pass.begin(DrawType::renderPassInitialize) };
        pass
    }

    unsafe fn begin(
        &mut self,
        drawType: crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType,
    ) {
        use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
            DrawType, LoadAction,
        };
        let desc = unsafe { &*self.base.m_desc };
        let target = unsafe { &mut *self.base.m_renderTarget };
        let mut attachment = super::webgpu_decl::WGPURenderPassColorAttachment::default();
        attachment.depthSlice = super::webgpu_decl::WGPU_DEPTH_SLICE_UNDEFINED;
        if desc.fixedFunctionColorOutput || drawType == DrawType::renderPassResolve {
            attachment.view = target.targetTextureView().Get();
            attachment.storeOp = super::webgpu_cpp_decl::StoreOp::Store.into();
            if desc.fixedFunctionColorOutput {
                attachment.loadOp = if desc.colorLoadAction == LoadAction::preserveRenderTarget
                    || drawType != DrawType::renderPassInitialize
                {
                    super::webgpu_cpp_decl::LoadOp::Load.into()
                } else {
                    super::webgpu_cpp_decl::LoadOp::Clear.into()
                };
                if desc.colorLoadAction == LoadAction::clear
                    && drawType == DrawType::renderPassInitialize
                {
                    attachment.clearValue = wgpuColorPremul(desc.colorClearValue);
                }
            } else {
                assert_eq!(drawType, DrawType::renderPassResolve);
                let fullBounds = crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::IAABB {
                    left: 0,
                    top: 0,
                    right: target.width() as i32,
                    bottom: target.height() as i32,
                };
                attachment.loadOp = if desc.colorLoadAction == LoadAction::preserveRenderTarget
                    && desc.renderTargetUpdateBounds != fullBounds
                {
                    super::webgpu_cpp_decl::LoadOp::Load.into()
                } else {
                    super::webgpu_cpp_decl::LoadOp::Clear.into()
                };
            }
        } else {
            attachment.view = dstColorTextureView(target).Get();
            attachment.loadOp = super::webgpu_cpp_decl::LoadOp::Clear.into();
            attachment.storeOp = super::webgpu_cpp_decl::StoreOp::Discard.into();
        }
        let mut passDescriptor = super::webgpu_decl::WGPURenderPassDescriptor::default();
        passDescriptor.label = stringView("RIVE_Atomic_RenderPass");
        passDescriptor.colorAttachmentCount = 1;
        passDescriptor.colorAttachments = &attachment;
        *self.base.m_encoder =
            unsafe { self.base.m_commandEncoder.BeginRenderPass(&passDescriptor) };
        unsafe { self.base.initDrawRenderPass() };
        unsafe {
            self.base.m_encoder.SetBindGroup(
                PLS_TEXTURE_BINDINGS_SET as u32,
                self.m_plsBindings.get(),
                0,
                std::ptr::null(),
            )
        };
    }
}

impl Drop for AtomicDrawRenderPass {
    fn drop(&mut self) {
        unsafe {
            std::mem::ManuallyDrop::drop(&mut self.m_plsBindings);
            std::mem::ManuallyDrop::drop(&mut self.base);
        }
    }
}

impl DrawRenderPassApi for AtomicDrawRenderPass {
    fn msaa(&self) -> bool {
        self.base.m_msaa
    }
    fn encoder(&self) -> &super::webgpu_cpp_decl::RenderPassEncoder {
        &self.base.m_encoder
    }
    fn barrier(
        &mut self,
        batch: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawBatch,
    ) {
        use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
            BarrierFlags, DrawType,
        };
        if batch.barriers.0 & (BarrierFlags::plsAtomic.0 | BarrierFlags::plsAtomicPreResolve.0) != 0
        {
            assert_ne!(batch.drawType, DrawType::renderPassInitialize);
            self.base.end();
            unsafe { self.begin(batch.drawType) };
        }
    }
    fn end(&mut self) {
        self.base.end()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DepthStencilBeginType {
    primary,
    restartAfterDstCopy,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DepthStencilEndType {
    finish,
    breakForDstCopy,
}

struct DepthStencilDrawRenderPass {
    base: std::mem::ManuallyDrop<DrawRenderPassBase>,
    m_msaaColorTextureView: std::mem::ManuallyDrop<TextureView>,
    m_targetTextureView: std::mem::ManuallyDrop<TextureView>,
    m_depthStencilTextureView: std::mem::ManuallyDrop<TextureView>,
}

impl DepthStencilDrawRenderPass {
    unsafe fn new(
        implementation: *mut RenderContextWebGPUImpl,
        descriptor: *const crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
        commandEncoder: CommandEncoder,
    ) -> Self {
        use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawType;
        let base = unsafe { DrawRenderPassBase::new(implementation, descriptor, commandEncoder) };
        let target = unsafe { &mut *base.m_renderTarget };
        let msaa = base.m_msaa;
        let mut pass = Self {
            base: std::mem::ManuallyDrop::new(base),
            m_msaaColorTextureView: std::mem::ManuallyDrop::new(if msaa {
                msaaColorTextureView(target)
            } else {
                TextureView::default()
            }),
            m_targetTextureView: std::mem::ManuallyDrop::new(target.targetTextureView()),
            m_depthStencilTextureView: std::mem::ManuallyDrop::new(depthStencilTextureView(
                target, msaa,
            )),
        };
        let desc = unsafe { &*descriptor };
        let beginsWithInitialize = desc.drawList.is_some_and(|list| unsafe {
            list.as_ref()
                .iter()
                .next()
                .is_some_and(|batch| batch.drawType == DrawType::renderPassInitialize)
        });
        if !beginsWithInitialize {
            unsafe {
                pass.begin(
                    DepthStencilBeginType::primary,
                    if desc.firstDstBlendBarrier.is_some() {
                        DepthStencilEndType::breakForDstCopy
                    } else {
                        DepthStencilEndType::finish
                    },
                )
            };
        }
        pass
    }

    unsafe fn begin(&mut self, beginType: DepthStencilBeginType, endType: DepthStencilEndType) {
        let desc = unsafe { &*self.base.m_desc };
        let loadOp = if beginType == DepthStencilBeginType::restartAfterDstCopy {
            super::webgpu_cpp_decl::LoadOp::Load
        } else {
            super::webgpu_cpp_decl::LoadOp::Clear
        };
        let storeOp = if endType == DepthStencilEndType::breakForDstCopy {
            super::webgpu_cpp_decl::StoreOp::Store
        } else {
            super::webgpu_cpp_decl::StoreOp::Discard
        };
        let mut color = super::webgpu_decl::WGPURenderPassColorAttachment::default();
        color.depthSlice = super::webgpu_decl::WGPU_DEPTH_SLICE_UNDEFINED;
        assert!(desc.msaaSampleCount > 0);
        if desc.msaaSampleCount == 1 {
            color.view = self.m_targetTextureView.Get();
            color.loadOp = if beginType == DepthStencilBeginType::restartAfterDstCopy
                || desc.colorLoadAction == crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::LoadAction::preserveRenderTarget
            {
                super::webgpu_cpp_decl::LoadOp::Load
            } else {
                super::webgpu_cpp_decl::LoadOp::Clear
            }.into();
            color.storeOp = super::webgpu_cpp_decl::StoreOp::Store.into();
        } else {
            color.view = self.m_msaaColorTextureView.Get();
            color.resolveTarget = self.m_targetTextureView.Get();
            color.loadOp = loadOp.into();
            color.storeOp = storeOp.into();
        }
        color.clearValue = wgpuColorPremul(desc.colorClearValue);
        let mut depthStencil = super::webgpu_decl::WGPURenderPassDepthStencilAttachment::default();
        depthStencil.view = self.m_depthStencilTextureView.Get();
        depthStencil.depthLoadOp = loadOp.into();
        depthStencil.depthStoreOp = storeOp.into();
        depthStencil.depthClearValue = desc.depthClearValue;
        depthStencil.depthReadOnly = super::webgpu_decl::WGPU_FALSE;
        depthStencil.stencilLoadOp = loadOp.into();
        depthStencil.stencilStoreOp = storeOp.into();
        depthStencil.stencilClearValue = u32::from(desc.stencilClearValue);
        depthStencil.stencilReadOnly = super::webgpu_decl::WGPU_FALSE;
        let mut passDescriptor = super::webgpu_decl::WGPURenderPassDescriptor::default();
        passDescriptor.label = stringView("RIVE_DepthStencil_RenderPass");
        passDescriptor.colorAttachmentCount = 1;
        passDescriptor.colorAttachments = &color;
        passDescriptor.depthStencilAttachment = &depthStencil;
        *self.base.m_encoder =
            unsafe { self.base.m_commandEncoder.BeginRenderPass(&passDescriptor) };
        unsafe { self.base.initDrawRenderPass() };
    }
}

impl Drop for DepthStencilDrawRenderPass {
    fn drop(&mut self) {
        unsafe {
            std::mem::ManuallyDrop::drop(&mut self.m_depthStencilTextureView);
            std::mem::ManuallyDrop::drop(&mut self.m_targetTextureView);
            std::mem::ManuallyDrop::drop(&mut self.m_msaaColorTextureView);
            std::mem::ManuallyDrop::drop(&mut self.base);
        }
    }
}

impl DrawRenderPassApi for DepthStencilDrawRenderPass {
    fn msaa(&self) -> bool {
        self.base.m_msaa
    }
    fn encoder(&self) -> &super::webgpu_cpp_decl::RenderPassEncoder {
        &self.base.m_encoder
    }
    fn barrier(
        &mut self,
        batch: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::DrawBatch,
    ) {
        use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
            BarrierFlags, DrawType, LoadAction,
        };
        if batch.barriers.0 & BarrierFlags::dstBlend.0 == 0 {
            return;
        }
        let desc = unsafe { &*self.base.m_desc };
        assert!(!desc.fixedFunctionColorOutput || batch.drawType == DrawType::renderPassInitialize);
        let beginType;
        if batch.drawType == DrawType::renderPassInitialize {
            assert!(self.base.m_encoder.Get().is_null());
            assert_eq!(desc.colorLoadAction, LoadAction::preserveRenderTarget);
            let target = unsafe { &mut *self.base.m_renderTarget };
            let bounds = target.base.bounds();
            copyTargetToDstColorTexture(target, &self.base.m_commandEncoder, bounds);
            beginType = DepthStencilBeginType::primary;
        } else {
            self.base.end();
            let target = unsafe { &mut *self.base.m_renderTarget };
            let mut draw = batch
                .dstReadList
                .map_or(std::ptr::null(), |value| value.as_ptr());
            while !draw.is_null() {
                let drawRef = unsafe { &*draw };
                assert_ne!(drawRef.blendMode(), nux_render_api::BlendMode::SrcOver);
                copyTargetToDstColorTexture(
                    target,
                    &self.base.m_commandEncoder,
                    desc.renderTargetUpdateBounds
                        .intersect(*drawRef.pixelBounds()),
                );
                draw = drawRef.nextDstRead();
            }
            beginType = DepthStencilBeginType::restartAfterDstCopy;
        }
        unsafe {
            self.begin(
                beginType,
                if batch.nextDstBlendBarrier.is_some() {
                    DepthStencilEndType::breakForDstCopy
                } else {
                    DepthStencilEndType::finish
                },
            )
        };
    }
    fn end(&mut self) {
        self.base.end()
    }
}

unsafe fn makeDrawRenderPass(
    implementation: *mut RenderContextWebGPUImpl,
    descriptor: *const crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
    commandEncoder: CommandEncoder,
) -> Box<dyn DrawRenderPassApi> {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::InterlockMode;
    match unsafe { (*descriptor).interlockMode } {
        InterlockMode::atomics => Box::new(unsafe {
            AtomicDrawRenderPass::new(implementation, descriptor, commandEncoder)
        }),
        InterlockMode::depthStencil => Box::new(unsafe {
            DepthStencilDrawRenderPass::new(implementation, descriptor, commandEncoder)
        }),
        _ => {
            Box::new(unsafe { PLSDrawRenderPass::new(implementation, descriptor, commandEncoder) })
        }
    }
}

unsafe fn webgpuBuffer(bufferRing: *mut BufferRing) -> Buffer {
    assert!(!bufferRing.is_null());
    unsafe { (&*bufferRing.cast::<BufferWebGPU>()).submittedBuffer() }
}

unsafe fn webgpuStorageTextureView(bufferRing: *mut BufferRing) -> TextureView {
    assert!(!bufferRing.is_null());
    unsafe { (&*(&*bufferRing.cast::<StorageTextureBufferWebGPU>()).m_textureView).clone() }
}

unsafe fn updateWebGPUStorageTexture<T>(
    bufferRing: *mut BufferRing,
    count: u32,
    first: usize,
    commandEncoder: &CommandEncoder,
) {
    assert!(!bufferRing.is_null());
    unsafe {
        (&*bufferRing.cast::<StorageTextureBufferWebGPU>()).updateTextureFromBuffer(
            count as usize * std::mem::size_of::<T>(),
            first * std::mem::size_of::<T>(),
            commandEncoder,
        )
    };
}

pub(crate) fn newColorRampPipeline(
    context: &mut RenderContextWebGPUImpl,
) -> super::render_context_webgpu_decl::ColorRampPipeline {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        GradientSpan, InterlockMode,
    };

    let device = context.device();
    let perFlushEntry = {
        let layout = drawPipelineLayout(context, InterlockMode::rasterOrdering);
        &layout.m_perFlushBindingLayoutEntries[..RenderContextWebGPUImpl::COLOR_RAMP_BINDINGS_COUNT]
    };
    let bindGroupLayout = createLayout(&device, perFlushEntry);
    let rawLayout = bindGroupLayout.Get();
    let mut pipelineLayoutDescriptor = WGPUPipelineLayoutDescriptor::default();
    pipelineLayoutDescriptor.bindGroupLayoutCount = 1;
    pipelineLayoutDescriptor.bindGroupLayouts = &rawLayout;
    let pipelineLayout = unsafe { device.CreatePipelineLayout(&pipelineLayoutDescriptor) };

    let (vertexModule, fragmentModule) = {
        #[cfg(feature = "native-wagyu-experimental")]
        if context.m_capabilities.backendType == BackendType::OpenGLES {
            let mut common = format!("#define {GLSL_POST_INVERT_Y} true\n");
            appendGlslParts(
                &mut common,
                &[
                    GLSL_GLSL,
                    GLSL_CONSTANTS,
                    GLSL_FLUSH_UNIFORMS,
                    GLSL_COMMON,
                    GLSL_COLOR_RAMP,
                ],
            );
            let vertex = format!("#version 310 es\n#define {GLSL_VERTEX} true\n{common}");
            let fragment = format!("#version 310 es\n#define {GLSL_FRAGMENT} true\n{common}");
            (
                compileShaderModuleWagyuRaw(&device, &vertex),
                compileShaderModuleWagyuRaw(&device, &fragment),
            )
        } else {
            (
                compileShaderModuleWGSL(
                    &device,
                    WGSL_COLOR_RAMP_VERT,
                    "color_ramp.vert",
                ),
                compileShaderModuleWGSL(
                    &device,
                    WGSL_COLOR_RAMP_FRAG,
                    "color_ramp.frag",
                ),
            )
        }
        #[cfg(not(feature = "native-wagyu-experimental"))]
        (
            compileShaderModuleWGSL(
                &device,
                WGSL_COLOR_RAMP_VERT,
                "color_ramp.vert",
            ),
            compileShaderModuleWGSL(
                &device,
                WGSL_COLOR_RAMP_FRAG,
                "color_ramp.frag",
            ),
        )
    };
    let mut attribute = WGPUVertexAttribute::default();
    attribute.format = super::webgpu_cpp_decl::VertexFormat::Uint32x4.into();
    attribute.shaderLocation = 0;
    let mut vertexBufferLayout = WGPUVertexBufferLayout::default();
    vertexBufferLayout.arrayStride = std::mem::size_of::<GradientSpan>() as u64;
    vertexBufferLayout.stepMode = super::webgpu_cpp_decl::VertexStepMode::Instance.into();
    vertexBufferLayout.attributeCount = 1;
    vertexBufferLayout.attributes = &attribute;
    let mut colorTarget = WGPUColorTargetState::default();
    colorTarget.format = TextureFormat::RGBA8Unorm.into();
    let mut fragmentState = WGPUFragmentState::default();
    fragmentState.module = fragmentModule.Get();
    fragmentState.entryPoint = stringView("main");
    fragmentState.targetCount = 1;
    fragmentState.targets = &colorTarget;
    let mut descriptor = WGPURenderPipelineDescriptor::default();
    descriptor.label = stringView("RIVE_ColorRampPipeline");
    descriptor.layout = pipelineLayout.Get();
    descriptor.vertex.module = vertexModule.Get();
    descriptor.vertex.entryPoint = stringView("main");
    descriptor.vertex.bufferCount = 1;
    descriptor.vertex.buffers = &vertexBufferLayout;
    descriptor.primitive.topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleStrip.into();
    descriptor.primitive.frontFace = RIVE_FRONT_FACE.into();
    descriptor.primitive.cullMode = super::webgpu_cpp_decl::CullMode::None.into();
    descriptor.fragment = &fragmentState;
    let renderPipeline = unsafe { device.CreateRenderPipeline(&descriptor) };
    super::render_context_webgpu_decl::ColorRampPipeline {
        m_bindGroupLayout: std::mem::ManuallyDrop::new(bindGroupLayout),
        m_renderPipeline: std::mem::ManuallyDrop::new(renderPipeline),
    }
}

pub(crate) fn newTessellatePipeline(
    context: &mut RenderContextWebGPUImpl,
) -> super::render_context_webgpu_decl::TessellatePipeline {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        InterlockMode, TessVertexSpan,
    };

    let device = context.device();
    let emptyLayout = context.m_emptyBindingsLayout.Get();
    let (perFlushBindingsLayout, samplerLayout) = {
        let layout = drawPipelineLayout(context, InterlockMode::rasterOrdering);
        (
            createLayout(
                &device,
                &layout.m_perFlushBindingLayoutEntries
                    [..RenderContextWebGPUImpl::TESS_BINDINGS_COUNT],
            ),
            layout.m_bindGroupLayouts[WEBGPU_SAMPLER_BINDINGS_SET].Get(),
        )
    };
    let rawLayouts = [
        perFlushBindingsLayout.Get(),
        emptyLayout,
        emptyLayout,
        samplerLayout,
    ];
    let mut pipelineLayoutDescriptor = WGPUPipelineLayoutDescriptor::default();
    pipelineLayoutDescriptor.bindGroupLayoutCount = rawLayouts.len();
    pipelineLayoutDescriptor.bindGroupLayouts = rawLayouts.as_ptr();
    let pipelineLayout = unsafe { device.CreatePipelineLayout(&pipelineLayoutDescriptor) };

    let (vertexModule, fragmentModule) = {
        #[cfg(feature = "native-wagyu-experimental")]
        if context.m_capabilities.backendType == BackendType::OpenGLES {
            let mut common = String::new();
            if context.m_capabilities.polyfillVertexStorageBuffers {
                common.push_str(&format!(
                    "#define {GLSL_DISABLE_SHADER_STORAGE_BUFFERS} true\n"
                ));
            }
            common.push_str(&format!("#define {GLSL_POST_INVERT_Y} true\n"));
            appendGlslParts(
                &mut common,
                &[
                    GLSL_GLSL,
                    GLSL_CONSTANTS,
                    GLSL_FLUSH_UNIFORMS,
                    GLSL_COMMON,
                    GLSL_BEZIER_UTILS,
                    GLSL_TESSELLATE,
                ],
            );
            let vertex = format!("#version 310 es\n#define {GLSL_VERTEX} true\n{common}");
            let fragment = format!("#version 310 es\n#define {GLSL_FRAGMENT} true\n{common}");
            (
                compileShaderModuleWagyuRaw(&device, &vertex),
                compileShaderModuleWagyuRaw(&device, &fragment),
            )
        } else {
            let vertexSource = if context.m_capabilities.polyfillVertexStorageBuffers {
                WGSL_TESSELLATE_WEBGPU_NOSSBO_VERT
            } else {
                WGSL_TESSELLATE_WEBGPU_VERT
            };
            (
                compileShaderModuleWGSL(&device, vertexSource, "tessellate.vert"),
                compileShaderModuleWGSL(
                    &device,
                    WGSL_TESSELLATE_WEBGPU_FRAG,
                    "tessellate.frag",
                ),
            )
        }
        #[cfg(not(feature = "native-wagyu-experimental"))]
        {
            let vertexSource = if context.m_capabilities.polyfillVertexStorageBuffers {
                WGSL_TESSELLATE_WEBGPU_NOSSBO_VERT
            } else {
                WGSL_TESSELLATE_WEBGPU_VERT
            };
            (
                compileShaderModuleWGSL(&device, vertexSource, "tessellate.vert"),
                compileShaderModuleWGSL(
                    &device,
                    WGSL_TESSELLATE_WEBGPU_FRAG,
                    "tessellate.frag",
                ),
            )
        }
    };
    let mut attributes: [WGPUVertexAttribute; 4] =
        std::array::from_fn(|_| WGPUVertexAttribute::default());
    for (index, attribute) in attributes.iter_mut().enumerate() {
        attribute.format = if index == 3 {
            super::webgpu_cpp_decl::VertexFormat::Uint32x4.into()
        } else {
            super::webgpu_cpp_decl::VertexFormat::Float32x4.into()
        };
        attribute.offset = (index * 4 * std::mem::size_of::<f32>()) as u64;
        attribute.shaderLocation = index as u32;
    }
    let mut vertexBufferLayout = WGPUVertexBufferLayout::default();
    vertexBufferLayout.arrayStride = std::mem::size_of::<TessVertexSpan>() as u64;
    vertexBufferLayout.stepMode = super::webgpu_cpp_decl::VertexStepMode::Instance.into();
    vertexBufferLayout.attributeCount = attributes.len();
    vertexBufferLayout.attributes = attributes.as_ptr();
    let mut colorTarget = WGPUColorTargetState::default();
    colorTarget.format = TextureFormat::RGBA32Uint.into();
    let mut fragmentState = WGPUFragmentState::default();
    fragmentState.module = fragmentModule.Get();
    fragmentState.entryPoint = stringView("main");
    fragmentState.targetCount = 1;
    fragmentState.targets = &colorTarget;
    let mut descriptor = WGPURenderPipelineDescriptor::default();
    descriptor.label = stringView("RIVE_TessellatePipeline");
    descriptor.layout = pipelineLayout.Get();
    descriptor.vertex.module = vertexModule.Get();
    descriptor.vertex.entryPoint = stringView("main");
    descriptor.vertex.bufferCount = 1;
    descriptor.vertex.buffers = &vertexBufferLayout;
    descriptor.primitive.topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleList.into();
    descriptor.primitive.frontFace = RIVE_FRONT_FACE.into();
    descriptor.primitive.cullMode = super::webgpu_cpp_decl::CullMode::None.into();
    descriptor.fragment = &fragmentState;
    let renderPipeline = unsafe { device.CreateRenderPipeline(&descriptor) };
    super::render_context_webgpu_decl::TessellatePipeline {
        m_perFlushBindingsLayout: std::mem::ManuallyDrop::new(perFlushBindingsLayout),
        m_renderPipeline: std::mem::ManuallyDrop::new(renderPipeline),
    }
}

pub(crate) fn newFeatherAtlasPipeline(
    context: &mut RenderContextWebGPUImpl,
) -> super::render_context_webgpu_decl::FeatherAtlasPipeline {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        InterlockMode, PatchVertex,
    };

    let device = context.device();
    let emptyLayout = context.m_emptyBindingsLayout.Get();
    let (perFlushBindingsLayout, samplerLayout) = {
        let layout = drawPipelineLayout(context, InterlockMode::rasterOrdering);
        (
            createLayout(
                &device,
                &layout.m_perFlushBindingLayoutEntries
                    [..RenderContextWebGPUImpl::FEATHER_ATLAS_BINDINGS_COUNT],
            ),
            layout.m_bindGroupLayouts[WEBGPU_SAMPLER_BINDINGS_SET].Get(),
        )
    };
    let rawLayouts = [
        perFlushBindingsLayout.Get(),
        emptyLayout,
        emptyLayout,
        samplerLayout,
    ];
    let mut pipelineLayoutDescriptor = WGPUPipelineLayoutDescriptor::default();
    pipelineLayoutDescriptor.bindGroupLayoutCount = rawLayouts.len();
    pipelineLayoutDescriptor.bindGroupLayouts = rawLayouts.as_ptr();
    let pipelineLayout = unsafe { device.CreatePipelineLayout(&pipelineLayoutDescriptor) };

    let (vertexModule, fillFragmentModule, strokeFragmentModule) = {
        #[cfg(feature = "native-wagyu-experimental")]
        if context.m_capabilities.backendType == BackendType::OpenGLES {
            let mut common = format!(
                "#define {GLSL_DRAW_PATH} true\n#define {GLSL_ENABLE_FEATHER} true\n#define {GLSL_ENABLE_INSTANCE_INDEX} true\n#define {GLSL_BASE_INSTANCE_UNIFORM_NAME} {BASE_INSTANCE_UNIFORM_NAME}\n#define {GLSL_POST_INVERT_Y} true\n"
            );
            if context.m_capabilities.polyfillVertexStorageBuffers {
                common.push_str(&format!(
                    "#define {GLSL_DISABLE_SHADER_STORAGE_BUFFERS} true\n"
                ));
            }
            appendGlslParts(
                &mut common,
                &[
                    GLSL_GLSL,
                    GLSL_CONSTANTS,
                    GLSL_FLUSH_UNIFORMS,
                    GLSL_COMMON,
                    GLSL_DRAW_PATH_COMMON,
                    GLSL_RENDER_ATLAS,
                ],
            );
            let vertex = format!(
                "#version 310 es\n#pragma shader_stage(vertex)\n#define {GLSL_VERTEX} true\n{common}"
            );
            let fill = format!(
                "#version 310 es\n#pragma shader_stage(fragment)\n#define {GLSL_FRAGMENT} true\n#define {GLSL_ATLAS_FEATHERED_FILL} true\n{common}"
            );
            let stroke = format!(
                "#version 310 es\n#pragma shader_stage(fragment)\n#define {GLSL_FRAGMENT} true\n#define {GLSL_ATLAS_FEATHERED_STROKE} true\n{common}"
            );
            (
                compileShaderModuleWagyuRaw(&device, &vertex),
                compileShaderModuleWagyuRaw(&device, &fill),
                compileShaderModuleWagyuRaw(&device, &stroke),
            )
        } else {
            let vertexSource = if context.m_capabilities.polyfillVertexStorageBuffers {
                WGSL_RENDER_ATLAS_WEBGPU_NOSSBO_VERT
            } else {
                WGSL_RENDER_ATLAS_WEBGPU_VERT
            };
            (
                compileShaderModuleWGSL(&device, vertexSource, "render_atlas.vert"),
                compileShaderModuleWGSL(
                    &device,
                    WGSL_RENDER_ATLAS_FILL_WEBGPU_FRAG,
                    "render_atlas_fill.frag",
                ),
                compileShaderModuleWGSL(
                    &device,
                    WGSL_RENDER_ATLAS_STROKE_WEBGPU_FRAG,
                    "render_atlas_stroke.frag",
                ),
            )
        }
        #[cfg(not(feature = "native-wagyu-experimental"))]
        {
            let vertexSource = if context.m_capabilities.polyfillVertexStorageBuffers {
                WGSL_RENDER_ATLAS_WEBGPU_NOSSBO_VERT
            } else {
                WGSL_RENDER_ATLAS_WEBGPU_VERT
            };
            (
                compileShaderModuleWGSL(&device, vertexSource, "render_atlas.vert"),
                compileShaderModuleWGSL(
                    &device,
                    WGSL_RENDER_ATLAS_FILL_WEBGPU_FRAG,
                    "render_atlas_fill.frag",
                ),
                compileShaderModuleWGSL(
                    &device,
                    WGSL_RENDER_ATLAS_STROKE_WEBGPU_FRAG,
                    "render_atlas_stroke.frag",
                ),
            )
        }
    };
    let mut attributes: [WGPUVertexAttribute; 2] =
        std::array::from_fn(|_| WGPUVertexAttribute::default());
    for (index, attribute) in attributes.iter_mut().enumerate() {
        attribute.format = super::webgpu_cpp_decl::VertexFormat::Float32x4.into();
        attribute.offset = (index * 4 * std::mem::size_of::<f32>()) as u64;
        attribute.shaderLocation = index as u32;
    }
    let mut vertexBufferLayout = WGPUVertexBufferLayout::default();
    vertexBufferLayout.arrayStride = std::mem::size_of::<PatchVertex>() as u64;
    vertexBufferLayout.stepMode = super::webgpu_cpp_decl::VertexStepMode::Vertex.into();
    vertexBufferLayout.attributeCount = attributes.len();
    vertexBufferLayout.attributes = attributes.as_ptr();
    let mut blend = WGPUBlendState::default();
    blend.color.operation = super::webgpu_cpp_decl::BlendOperation::Add.into();
    blend.color.srcFactor = super::webgpu_cpp_decl::BlendFactor::One.into();
    blend.color.dstFactor = super::webgpu_cpp_decl::BlendFactor::One.into();
    let mut colorTarget = WGPUColorTargetState::default();
    colorTarget.format = TextureFormat::R16Float.into();
    colorTarget.blend = &blend;
    let mut fragmentState = WGPUFragmentState::default();
    fragmentState.module = fillFragmentModule.Get();
    fragmentState.entryPoint = stringView("main");
    fragmentState.targetCount = 1;
    fragmentState.targets = &colorTarget;
    let mut descriptor = WGPURenderPipelineDescriptor::default();
    descriptor.label = stringView("RIVE_AtlasPipeline");
    descriptor.layout = pipelineLayout.Get();
    descriptor.vertex.module = vertexModule.Get();
    descriptor.vertex.entryPoint = stringView("main");
    descriptor.vertex.bufferCount = 1;
    descriptor.vertex.buffers = &vertexBufferLayout;
    descriptor.primitive.topology = super::webgpu_cpp_decl::PrimitiveTopology::TriangleList.into();
    descriptor.primitive.frontFace = RIVE_FRONT_FACE.into();
    descriptor.primitive.cullMode = super::webgpu_cpp_decl::CullMode::None.into();
    descriptor.fragment = &fragmentState;
    let fillPipeline = unsafe { device.CreateRenderPipeline(&descriptor) };
    blend.color.operation = super::webgpu_cpp_decl::BlendOperation::Max.into();
    fragmentState.module = strokeFragmentModule.Get();
    let strokePipeline = unsafe { device.CreateRenderPipeline(&descriptor) };
    super::render_context_webgpu_decl::FeatherAtlasPipeline {
        m_perFlushBindingsLayout: std::mem::ManuallyDrop::new(perFlushBindingsLayout),
        m_fillPipeline: std::mem::ManuallyDrop::new(fillPipeline),
        m_strokePipeline: std::mem::ManuallyDrop::new(strokePipeline),
    }
}

fn addressMode(
    wrap: crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageWrap,
) -> super::webgpu_cpp_decl::AddressMode {
    match wrap.0 {
        0 => super::webgpu_cpp_decl::AddressMode::ClampToEdge,
        1 => super::webgpu_cpp_decl::AddressMode::Repeat,
        2 => super::webgpu_cpp_decl::AddressMode::MirrorRepeat,
        _ => unreachable!("ImageWrap source discriminant"),
    }
}

fn filterMode(
    filter: crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageFilter,
) -> super::webgpu_cpp_decl::FilterMode {
    match filter.0 {
        0 => super::webgpu_cpp_decl::FilterMode::Linear,
        1 => super::webgpu_cpp_decl::FilterMode::Nearest,
        _ => unreachable!("ImageFilter source discriminant"),
    }
}

unsafe fn initializeMappedBuffer<T>(buffer: &Buffer, source: &[T]) {
    let bytes = std::mem::size_of_val(source);
    unsafe {
        std::ptr::copy_nonoverlapping(
            source.as_ptr().cast::<u8>(),
            buffer
                .GetMappedRange(0, super::webgpu_decl::WGPU_WHOLE_MAP_SIZE)
                .cast::<u8>(),
            bytes,
        );
        buffer.Unmap();
    }
}

pub(crate) fn initGPUObjects(context: &mut RenderContextWebGPUImpl) {
    use crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler;
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        self as gpu, InterlockMode,
    };

    let device = context.device();
    let queue = context.queue();
    *context.m_emptyBindingsLayout = createLayout(&device, &[]);

    let mut nullBufferDesc = WGPUBufferDescriptor::default();
    nullBufferDesc.usage = super::webgpu_cpp_decl::BufferUsage::Storage.into();
    nullBufferDesc.size = std::mem::size_of::<u32>() as u64;
    *context.m_nullStorageBuffer = unsafe { device.CreateBuffer(&nullBufferDesc) };

    for index in 0..ImageSampler::MAX_SAMPLER_PERMUTATIONS {
        let filter = ImageSampler::GetFilterOptionFromKey(index as u8);
        let mut descriptor = WGPUSamplerDescriptor::default();
        descriptor.addressModeU =
            addressMode(ImageSampler::GetWrapXOptionFromKey(index as u8)).into();
        descriptor.addressModeV =
            addressMode(ImageSampler::GetWrapYOptionFromKey(index as u8)).into();
        descriptor.magFilter = filterMode(filter).into();
        descriptor.minFilter = filterMode(filter).into();
        descriptor.mipmapFilter = super::webgpu_cpp_decl::MipmapFilterMode::Nearest.into();
        context.m_imageSamplers[index] = unsafe { device.CreateSampler(&descriptor) };
    }

    let samplerLayout = drawPipelineLayout(context, InterlockMode::rasterOrdering)
        .m_bindGroupLayouts[WEBGPU_SAMPLER_BINDINGS_SET]
        .Get();
    let mut samplerEntries: [WGPUBindGroupEntry; 3] =
        std::array::from_fn(|_| WGPUBindGroupEntry::default());
    for (entry, (binding, sampler)) in samplerEntries.iter_mut().zip([
        (GRAD_TEXTURE_IDX, BilinearRepeatImageSamplerKey),
        (GAUSSIAN_INTEGRAL_TEXTURE_IDX, BilinearClampImageSamplerKey),
        (FEATHER_ATLAS_TEXTURE_IDX, BilinearClampImageSamplerKey),
    ]) {
        entry.binding = binding;
        entry.sampler = context.m_imageSamplers[sampler as usize].Get();
    }
    let mut samplerGroupDesc = WGPUBindGroupDescriptor::default();
    samplerGroupDesc.layout = samplerLayout;
    samplerGroupDesc.entryCount = samplerEntries.len();
    samplerGroupDesc.entries = samplerEntries.as_ptr();
    *context.m_samplerBindings = unsafe { device.CreateBindGroup(&samplerGroupDesc) };

    #[cfg(feature = "native-wagyu-experimental")]
    if context.m_capabilities.plsType == PixelLocalStorageType::GL_EXT_shader_pixel_local_storage {
        let mut source = format!(
            "#version 310 es\n#define {GLSL_VERTEX} true\n#ifndef GL_EXT_shader_pixel_local_storage\n#define gl_VertexID gl_VertexIndex\n#endif\n#define {GLSL_ENABLE_CLIPPING} true\n"
        );
        BuildLoadStoreEXTGLSL(&mut source, LoadStoreActionsEXT::none);
        *context.m_loadStoreEXTVertexShader = compileShaderModuleWagyuRaw(&device, &source);
        *context.m_loadStoreEXTUniforms = Some(makeUniformBufferRing(
            context,
            std::mem::size_of::<f32>() * 4,
        ));
    }

    let mut bufferDesc = WGPUBufferDescriptor::default();
    bufferDesc.mappedAtCreation = super::webgpu_decl::WGPU_TRUE;
    bufferDesc.usage = super::webgpu_cpp_decl::BufferUsage::Index.into();
    bufferDesc.size = std::mem::size_of_val(&gpu::kTessSpanIndices) as u64;
    *context.m_tessSpanIndexBuffer = unsafe { device.CreateBuffer(&bufferDesc) };
    unsafe { initializeMappedBuffer(&context.m_tessSpanIndexBuffer, &gpu::kTessSpanIndices) };

    bufferDesc.usage = super::webgpu_cpp_decl::BufferUsage::Vertex.into();
    bufferDesc.size =
        u64::from(gpu::kPatchVertexBufferCount) * std::mem::size_of::<gpu::PatchVertex>() as u64;
    *context.m_pathPatchVertexBuffer = unsafe { device.CreateBuffer(&bufferDesc) };
    bufferDesc.usage = super::webgpu_cpp_decl::BufferUsage::Index.into();
    bufferDesc.size = (u64::from(gpu::kPatchIndexBufferCount) * std::mem::size_of::<u16>() as u64)
        .next_multiple_of(4);
    *context.m_pathPatchIndexBuffer = unsafe { device.CreateBuffer(&bufferDesc) };
    unsafe {
        gpu::GeneratePatchBufferData(
            context
                .m_pathPatchVertexBuffer
                .GetMappedRange(0, super::webgpu_decl::WGPU_WHOLE_MAP_SIZE)
                .cast(),
            context
                .m_pathPatchIndexBuffer
                .GetMappedRange(0, super::webgpu_decl::WGPU_WHOLE_MAP_SIZE)
                .cast(),
        );
        context.m_pathPatchVertexBuffer.Unmap();
        context.m_pathPatchIndexBuffer.Unmap();
    }

    bufferDesc.usage = super::webgpu_cpp_decl::BufferUsage::Vertex.into();
    bufferDesc.size = std::mem::size_of_val(&gpu::kImageRectVertices) as u64;
    *context.m_imageRectVertexBuffer = unsafe { device.CreateBuffer(&bufferDesc) };
    unsafe { initializeMappedBuffer(&context.m_imageRectVertexBuffer, &gpu::kImageRectVertices) };
    bufferDesc.usage = super::webgpu_cpp_decl::BufferUsage::Index.into();
    bufferDesc.size = (std::mem::size_of_val(&gpu::kImageRectIndices) as u64).next_multiple_of(4);
    *context.m_imageRectIndexBuffer = unsafe { device.CreateBuffer(&bufferDesc) };
    unsafe { initializeMappedBuffer(&context.m_imageRectIndexBuffer, &gpu::kImageRectIndices) };

    *context.m_gaussianIntegralTexture = makeTexture(
        &device,
        (TextureUsage::TextureBinding | TextureUsage::CopyDst).intoBitmask(),
        gpu::GAUSSIAN_TABLE_SIZE,
        2,
        TextureFormat::R16Float,
        1,
    );
    let mut destination = WGPUTexelCopyTextureInfo::default();
    destination.texture = context.m_gaussianIntegralTexture.Get();
    let mut uploadLayout = WGPUTexelCopyBufferLayout::default();
    uploadLayout.bytesPerRow =
        unsafe { std::mem::size_of_val(&gpu::g_gaussianIntegralTableF16) as u32 };
    let extent = WGPUExtent3D {
        width: gpu::GAUSSIAN_TABLE_SIZE,
        height: 1,
        depthOrArrayLayers: 1,
    };
    unsafe {
        queue.WriteTexture(
            &destination,
            gpu::g_gaussianIntegralTableF16.as_ptr().cast(),
            std::mem::size_of_val(&gpu::g_gaussianIntegralTableF16),
            &uploadLayout,
            &extent,
        );
        destination.origin.y = 1;
        queue.WriteTexture(
            &destination,
            gpu::g_inverseGaussianIntegralTableF16.as_ptr().cast(),
            std::mem::size_of_val(&gpu::g_inverseGaussianIntegralTableF16),
            &uploadLayout,
            &extent,
        );
    }
    *context.m_gaussianIntegralTextureView = makeView(&context.m_gaussianIntegralTexture);
    *context.m_nullTexture = makeTexture(
        &device,
        TextureUsage::TextureBinding,
        1,
        1,
        TextureFormat::RGBA8Unorm,
        1,
    );
    *context.m_nullTextureView = makeView(&context.m_nullTexture);

    // Helper pipelines (color ramp, tessellate, feather atlas) and atomic
    // ubershader draw pipelines are compiled lazily on first use during flush
    // instead of executing 22 synchronous CreateRenderPipeline calls during
    // context startup. `atomicUbershaderFeatures` and `m_wgslShaderModules`
    // still collapse feature-bit churn and cache compiled WGSL modules.
}

fn makeTexture(
    device: &super::webgpu_cpp_decl::Device,
    usage: TextureUsage,
    width: u32,
    height: u32,
    format: TextureFormat,
    sampleCount: u32,
) -> WagyuTexture {
    let mut desc = WGPUTextureDescriptor::default();
    desc.usage = usage.into();
    desc.size.width = width;
    desc.size.height = height;
    desc.size.depthOrArrayLayers = 1;
    desc.format = format.into();
    desc.mipLevelCount = 1;
    desc.sampleCount = sampleCount;
    unsafe { device.CreateTexture(&desc) }
}

fn makeView(texture: &WagyuTexture) -> TextureView {
    unsafe { texture.CreateView(std::ptr::null()) }
}

pub(crate) fn newRenderTarget(
    device: super::webgpu_cpp_decl::Device,
    platformFeatures: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::PlatformFeatures,
    capabilities: &Capabilities,
    framebufferFormat: TextureFormat,
    width: u32,
    height: u32,
) -> RenderTargetWebGPU {
    let mut base = RenderTarget::new(width, height);
    base.destroy_complete =
        |base| unsafe { drop(Box::from_raw(base.cast::<RenderTargetWebGPU>())) };
    let mut transientPLSUsage = TextureUsage::RenderAttachment;
    let mut transientMSAAColorUsage = TextureUsage::RenderAttachment;
    let mut transientDepthStencilUsage = TextureUsage::RenderAttachment;
    if capabilities.plsType == PixelLocalStorageType::VK_EXT_rasterization_order_attachment_access {
        transientPLSUsage |= TextureUsage(
            (WGPUTextureUsage_WagyuInputAttachment | WGPUTextureUsage_WagyuTransientAttachment)
                as u64,
        );
    }
    if platformFeatures.supportsBlendAdvancedKHR {
        transientMSAAColorUsage |= TextureUsage(
            (WGPUTextureUsage_WagyuTransientAttachment | WGPUTextureUsage_WagyuMSAAResolveSource)
                as u64,
        );
        transientDepthStencilUsage |=
            TextureUsage(WGPUTextureUsage_WagyuTransientAttachment as u64);
    }
    RenderTargetWebGPU {
        base: std::mem::ManuallyDrop::new(base),
        m_device: std::mem::ManuallyDrop::new(device),
        m_framebufferFormat: framebufferFormat,
        m_transientPLSUsage: transientPLSUsage,
        m_transientMSAAColorUsage: transientMSAAColorUsage,
        m_transientDepthStencilUsage: transientDepthStencilUsage,
        m_targetTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_coverageTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_clipTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_scratchColorTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_msaaColorTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_depthStencilTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_msaaDepthStencilTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_dstColorTexture: std::mem::ManuallyDrop::new(WagyuTexture::default()),
        m_targetTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_coverageTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_clipTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_scratchColorTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_msaaColorTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_depthStencilTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_msaaDepthStencilTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
        m_dstColorTextureView: std::mem::ManuallyDrop::new(TextureView::default()),
    }
}

pub(crate) fn makeRenderTarget(
    context: &RenderContextWebGPUImpl,
    framebufferFormat: TextureFormat,
    width: u32,
    height: u32,
) -> rcp<RenderTargetWebGPU> {
    make_rcp(|| {
        newRenderTarget(
            (&*context.m_device).clone(),
            context.platformFeatures(),
            &context.m_capabilities,
            framebufferFormat,
            width,
            height,
        )
    })
}

pub(crate) fn coverageTextureView(target: &mut RenderTargetWebGPU) -> TextureView {
    if target.m_coverageTextureView.Get().is_null() {
        *target.m_coverageTexture = makeTexture(
            &target.m_device,
            target.m_transientPLSUsage,
            target.width(),
            target.height(),
            TextureFormat::R32Uint,
            1,
        );
        *target.m_coverageTextureView = makeView(&target.m_coverageTexture);
    }
    (&*target.m_coverageTextureView).clone()
}

pub(crate) fn clipTextureView(target: &mut RenderTargetWebGPU) -> TextureView {
    if target.m_clipTexture.Get().is_null() {
        *target.m_clipTexture = makeTexture(
            &target.m_device,
            target.m_transientPLSUsage,
            target.width(),
            target.height(),
            TextureFormat::R32Uint,
            1,
        );
        *target.m_clipTextureView = makeView(&target.m_clipTexture);
    }
    (&*target.m_clipTextureView).clone()
}

pub(crate) fn scratchColorTextureView(target: &mut RenderTargetWebGPU) -> TextureView {
    if target.m_scratchColorTexture.Get().is_null() {
        *target.m_scratchColorTexture = makeTexture(
            &target.m_device,
            target.m_transientPLSUsage,
            target.width(),
            target.height(),
            target.m_framebufferFormat,
            1,
        );
        *target.m_scratchColorTextureView = makeView(&target.m_scratchColorTexture);
    }
    (&*target.m_scratchColorTextureView).clone()
}

pub(crate) fn msaaColorTextureView(target: &mut RenderTargetWebGPU) -> TextureView {
    if target.m_msaaColorTexture.Get().is_null() {
        *target.m_msaaColorTexture = makeTexture(
            &target.m_device,
            target.m_transientMSAAColorUsage,
            target.width(),
            target.height(),
            target.m_framebufferFormat,
            MSAASampleCount,
        );
        *target.m_msaaColorTextureView = makeView(&target.m_msaaColorTexture);
    }
    (&*target.m_msaaColorTextureView).clone()
}

pub(crate) fn depthStencilTextureView(target: &mut RenderTargetWebGPU, msaa: bool) -> TextureView {
    let width = target.width();
    let height = target.height();
    let (texture, view) = if msaa {
        (
            &mut target.m_msaaDepthStencilTexture,
            &mut target.m_msaaDepthStencilTextureView,
        )
    } else {
        (
            &mut target.m_depthStencilTexture,
            &mut target.m_depthStencilTextureView,
        )
    };
    if view.Get().is_null() {
        assert!(texture.Get().is_null());
        **texture = makeTexture(
            &target.m_device,
            target.m_transientDepthStencilUsage,
            width,
            height,
            TextureFormat::Depth24PlusStencil8,
            if msaa { MSAASampleCount } else { 1 },
        );
        **view = makeView(texture);
    }
    (&**view).clone()
}

pub(crate) fn dstColorTexture(target: &mut RenderTargetWebGPU) -> WagyuTexture {
    if target.m_dstColorTexture.Get().is_null() {
        *target.m_dstColorTexture = makeTexture(
            &target.m_device,
            (TextureUsage::CopyDst | TextureUsage::TextureBinding | TextureUsage::RenderAttachment)
                .intoBitmask(),
            target.width(),
            target.height(),
            target.m_framebufferFormat,
            1,
        );
    }
    (&*target.m_dstColorTexture).clone()
}

pub(crate) fn dstColorTextureView(target: &mut RenderTargetWebGPU) -> TextureView {
    if target.m_dstColorTextureView.Get().is_null() {
        let texture = dstColorTexture(target);
        *target.m_dstColorTextureView = makeView(&texture);
    }
    (&*target.m_dstColorTextureView).clone()
}

pub(crate) fn copyTargetToDstColorTexture(
    target: &mut RenderTargetWebGPU,
    commandEncoder: &CommandEncoder,
    dstReadBounds: IAABB,
) {
    let sourceOrigin = WGPUOrigin3D {
        x: dstReadBounds.left as u32,
        y: dstReadBounds.top as u32,
        z: 0,
    };
    let mut source = WGPUTexelCopyTextureInfo::default();
    source.texture = target.m_targetTexture.Get();
    source.origin = sourceOrigin;
    let destinationTexture = dstColorTexture(target);
    let mut destination = WGPUTexelCopyTextureInfo::default();
    destination.texture = destinationTexture.Get();
    destination.origin = WGPUOrigin3D {
        x: dstReadBounds.left as u32,
        y: dstReadBounds.top as u32,
        z: 0,
    };
    let copySize = WGPUExtent3D {
        width: dstReadBounds.right.wrapping_sub(dstReadBounds.left) as u32,
        height: dstReadBounds.bottom.wrapping_sub(dstReadBounds.top) as u32,
        depthOrArrayLayers: 1,
    };
    unsafe { commandEncoder.CopyTextureToTexture(&source, &destination, &copySize) };
}

#[derive(Clone, Copy)]
struct FlushBufferRings {
    flush: *mut BufferRing,
    path: *mut BufferRing,
    paintAux: *mut BufferRing,
    contour: *mut BufferRing,
    gradSpan: *mut BufferRing,
    tessSpan: *mut BufferRing,
    triangle: *mut BufferRing,
    imageRectInstance: *mut BufferRing,
    imageMeshInstance: *mut BufferRing,
}

fn flushBufferRings(context: &mut RenderContextWebGPUImpl) -> FlushBufferRings {
    FlushBufferRings {
        flush: context.base.flushUniformBufferRing(),
        path: context.base.pathBufferRing(),
        paintAux: context.base.paintAuxBufferRing(),
        contour: context.base.contourBufferRing(),
        gradSpan: context.base.gradSpanBufferRing(),
        tessSpan: context.base.tessSpanBufferRing(),
        triangle: context.base.triangleBufferRing(),
        imageRectInstance: context.base.imageRectInstanceBufferRing(),
        imageMeshInstance: context.base.imageMeshInstanceBufferRing(),
    }
}

unsafe fn encodeOffscreenPasses(
    context: &mut RenderContextWebGPUImpl,
    desc: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
    commandEncoder: &CommandEncoder,
    perFlushEntries: &[WGPUBindGroupEntry; RenderContextWebGPUImpl::DRAW_BINDINGS_COUNT],
    rings: FlushBufferRings,
) {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp as gpu;

    if desc.gradDataHeight > 0 {
        if context.m_colorRampPipeline.is_none() {
            let colorRamp = newColorRampPipeline(context);
            *context.m_colorRampPipeline = Some(Box::new(colorRamp));
        }
        let pipeline = context
            .m_colorRampPipeline
            .as_ref()
            .expect("color ramp pipeline");
        let group = cached_flush_bind_group(
            context,
            pipeline.m_bindGroupLayout.Get(),
            &perFlushEntries[..RenderContextWebGPUImpl::COLOR_RAMP_BINDINGS_COUNT],
        );
        let mut attachment = super::webgpu_decl::WGPURenderPassColorAttachment::default();
        attachment.view = context.m_gradientTextureView.Get();
        attachment.depthSlice = super::webgpu_decl::WGPU_DEPTH_SLICE_UNDEFINED;
        attachment.loadOp = super::webgpu_cpp_decl::LoadOp::Clear.into();
        attachment.storeOp = super::webgpu_cpp_decl::StoreOp::Store.into();
        let mut passDescriptor = super::webgpu_decl::WGPURenderPassDescriptor::default();
        passDescriptor.colorAttachmentCount = 1;
        passDescriptor.colorAttachments = &attachment;
        let pass = unsafe { commandEncoder.BeginRenderPass(&passDescriptor) };
        unsafe {
            pass.SetViewport(
                0.0,
                0.0,
                gpu::kGradTextureWidth as f32,
                desc.gradDataHeight as f32,
                0.0,
                1.0,
            );
            pass.SetPipeline(pipeline.m_renderPipeline.Get());
            pass.SetVertexBuffer(
                0,
                webgpuBuffer(rings.gradSpan).Get(),
                (desc.firstGradSpan * std::mem::size_of::<gpu::GradientSpan>()) as u64,
                super::webgpu_decl::WGPU_WHOLE_SIZE,
            );
            pass.SetBindGroup(0, group.get(), 0, std::ptr::null());
            pass.Draw(
                gpu::GRAD_SPAN_TRI_STRIP_VERTEX_COUNT,
                desc.gradSpanCount,
                0,
                0,
            );
            pass.End();
        }
    }

    if desc.tessVertexSpanCount > 0 {
        if context.m_tessellatePipeline.is_none() {
            let tessellate = newTessellatePipeline(context);
            *context.m_tessellatePipeline = Some(Box::new(tessellate));
        }
        let pipeline = context
            .m_tessellatePipeline
            .as_ref()
            .expect("tessellate pipeline");
        let group = cached_flush_bind_group(
            context,
            pipeline.m_perFlushBindingsLayout.Get(),
            &perFlushEntries[..RenderContextWebGPUImpl::TESS_BINDINGS_COUNT],
        );
        let mut attachment = super::webgpu_decl::WGPURenderPassColorAttachment::default();
        attachment.view = context.m_tessVertexTextureView.Get();
        attachment.depthSlice = super::webgpu_decl::WGPU_DEPTH_SLICE_UNDEFINED;
        attachment.loadOp = super::webgpu_cpp_decl::LoadOp::Clear.into();
        attachment.storeOp = super::webgpu_cpp_decl::StoreOp::Store.into();
        let mut passDescriptor = super::webgpu_decl::WGPURenderPassDescriptor::default();
        passDescriptor.colorAttachmentCount = 1;
        passDescriptor.colorAttachments = &attachment;
        let pass = unsafe { commandEncoder.BeginRenderPass(&passDescriptor) };
        unsafe {
            pass.SetViewport(
                0.0,
                0.0,
                gpu::kTessTextureWidth as f32,
                desc.tessDataHeight as f32,
                0.0,
                1.0,
            );
            pass.SetPipeline(pipeline.m_renderPipeline.Get());
            pass.SetVertexBuffer(
                0,
                webgpuBuffer(rings.tessSpan).Get(),
                (desc.firstTessVertexSpan * std::mem::size_of::<gpu::TessVertexSpan>()) as u64,
                super::webgpu_decl::WGPU_WHOLE_SIZE,
            );
            pass.SetIndexBuffer(
                context.m_tessSpanIndexBuffer.Get(),
                super::webgpu_cpp_decl::IndexFormat::Uint16.into(),
                0,
                super::webgpu_decl::WGPU_WHOLE_SIZE,
            );
            pass.SetBindGroup(
                PER_FLUSH_BINDINGS_SET as u32,
                group.get(),
                0,
                std::ptr::null(),
            );
            pass.SetBindGroup(
                WEBGPU_SAMPLER_BINDINGS_SET as u32,
                context.m_samplerBindings.Get(),
                0,
                std::ptr::null(),
            );
            pass.DrawIndexed(
                gpu::kTessSpanIndices.len() as u32,
                desc.tessVertexSpanCount,
                0,
                0,
                0,
            );
            pass.End();
        }
    }

    if desc.featherAtlasFillBatchCount | desc.featherAtlasStrokeBatchCount != 0 {
        if context.m_featherAtlasPipeline.is_none() {
            let featherAtlas = newFeatherAtlasPipeline(context);
            *context.m_featherAtlasPipeline = Some(Box::new(featherAtlas));
        }
        let pipeline = context
            .m_featherAtlasPipeline
            .as_ref()
            .expect("feather atlas pipeline");
        let group = cached_flush_bind_group(
            context,
            pipeline.m_perFlushBindingsLayout.Get(),
            &perFlushEntries[..RenderContextWebGPUImpl::FEATHER_ATLAS_BINDINGS_COUNT],
        );
        let mut attachment = super::webgpu_decl::WGPURenderPassColorAttachment::default();
        attachment.view = context.m_featherAtlasTextureView.Get();
        attachment.depthSlice = super::webgpu_decl::WGPU_DEPTH_SLICE_UNDEFINED;
        attachment.loadOp = super::webgpu_cpp_decl::LoadOp::Clear.into();
        attachment.storeOp = super::webgpu_cpp_decl::StoreOp::Store.into();
        let mut passDescriptor = super::webgpu_decl::WGPURenderPassDescriptor::default();
        passDescriptor.colorAttachmentCount = 1;
        passDescriptor.colorAttachments = &attachment;
        let pass = unsafe { commandEncoder.BeginRenderPass(&passDescriptor) };
        unsafe {
            pass.SetViewport(
                0.0,
                0.0,
                desc.featherAtlasContentWidth as f32,
                desc.featherAtlasContentHeight as f32,
                0.0,
                1.0,
            );
            pass.SetVertexBuffer(
                0,
                context.m_pathPatchVertexBuffer.Get(),
                0,
                super::webgpu_decl::WGPU_WHOLE_SIZE,
            );
            pass.SetIndexBuffer(
                context.m_pathPatchIndexBuffer.Get(),
                super::webgpu_cpp_decl::IndexFormat::Uint16.into(),
                0,
                super::webgpu_decl::WGPU_WHOLE_SIZE,
            );
            pass.SetBindGroup(
                PER_FLUSH_BINDINGS_SET as u32,
                group.get(),
                0,
                std::ptr::null(),
            );
            pass.SetBindGroup(
                WEBGPU_SAMPLER_BINDINGS_SET as u32,
                context.m_samplerBindings.Get(),
                0,
                std::ptr::null(),
            );
        }
        if desc.featherAtlasFillBatchCount != 0 {
            unsafe { pass.SetPipeline(pipeline.m_fillPipeline.Get()) };
            let batches = unsafe {
                std::slice::from_raw_parts(
                    desc.featherAtlasFillBatches.expect("fill batches").as_ptr(),
                    desc.featherAtlasFillBatchCount,
                )
            };
            for batch in batches {
                unsafe {
                    pass.SetScissorRect(
                        u32::from(batch.scissor.left),
                        u32::from(batch.scissor.top),
                        u32::from(batch.scissor.right - batch.scissor.left),
                        u32::from(batch.scissor.bottom - batch.scissor.top),
                    );
                    pass.DrawIndexed(
                        gpu::kMidpointFanCenterAAPatchIndexCount,
                        batch.patchCount,
                        gpu::kMidpointFanCenterAAPatchBaseIndex,
                        0,
                        batch.basePatch,
                    );
                }
            }
        }
        if desc.featherAtlasStrokeBatchCount != 0 {
            unsafe { pass.SetPipeline(pipeline.m_strokePipeline.Get()) };
            let batches = unsafe {
                std::slice::from_raw_parts(
                    desc.featherAtlasStrokeBatches
                        .expect("stroke batches")
                        .as_ptr(),
                    desc.featherAtlasStrokeBatchCount,
                )
            };
            for batch in batches {
                unsafe {
                    pass.SetScissorRect(
                        u32::from(batch.scissor.left),
                        u32::from(batch.scissor.top),
                        u32::from(batch.scissor.right - batch.scissor.left),
                        u32::from(batch.scissor.bottom - batch.scissor.top),
                    );
                    pass.DrawIndexed(
                        gpu::kMidpointFanPatchBorderIndexCount,
                        batch.patchCount,
                        gpu::kMidpointFanPatchBaseIndex,
                        0,
                        batch.basePatch,
                    );
                }
            }
        }
        unsafe { pass.End() };
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn executeDrawList(
    context: &mut RenderContextWebGPUImpl,
    desc: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
    renderTarget: &mut RenderTargetWebGPU,
    rings: FlushBufferRings,
    renderPass: &mut dyn DrawRenderPassApi,
    drawEncoder: &mut super::webgpu_cpp_decl::RenderPassEncoder,
    perFlushBindings: &MaybeCachedBindGroup,
) {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        self as gpu, BarrierFlags, DrawType, InterlockMode, LoadAction, ShaderMiscFlags,
    };

    let layoutPointer =
        drawPipelineLayout(context, desc.interlockMode) as *const DrawPipelineLayout;
    let mut needsPerFlushBindings = true;
    let mut boundImageTextureView = TextureView::default();
    let mut boundImageSampler = None;
    let drawList = desc.drawList.expect("WebGPU flush source drawList");
    // SAFETY: the flush retains the list and its immutable batch links through submission.
    for batch in unsafe { drawList.as_ref().iter() } {
        let drawType = batch.drawType;
        if batch.barriers != BarrierFlags::none {
            renderPass.barrier(batch);
            if renderPass.encoder().Get() != drawEncoder.Get() {
                *drawEncoder = renderPass.encoder().clone();
                needsPerFlushBindings = true;
                boundImageTextureView = TextureView::default();
                boundImageSampler = None;
            }
        }
        if needsPerFlushBindings {
            unsafe {
                drawEncoder.SetBindGroup(
                    PER_FLUSH_BINDINGS_SET as u32,
                    perFlushBindings.get(),
                    0,
                    std::ptr::null(),
                )
            };
            needsPerFlushBindings = false;
        }

        let mut imageTextureView = (&*context.m_nullTextureView).clone();
        if let Some(texture) = batch.imageTexture {
            imageTextureView =
                unsafe { (&*texture.as_ptr().cast::<TextureWebGPUImpl>()).textureView() };
        } else if drawType == DrawType::renderPassInitialize
            && desc.colorLoadAction == LoadAction::preserveRenderTarget
        {
            if desc.interlockMode == InterlockMode::atomics && !desc.fixedFunctionColorOutput {
                imageTextureView = renderTarget.targetTextureView();
            } else if desc.interlockMode == InterlockMode::depthStencil {
                imageTextureView = dstColorTextureView(renderTarget);
            }
        }
        if boundImageTextureView.Get() != imageTextureView.Get()
            || boundImageSampler != Some(batch.imageSampler)
        {
            let samplerKey = batch.imageSampler.asKey();
            let layout = unsafe { &*layoutPointer }.m_bindGroupLayouts[PER_DRAW_BINDINGS_SET].Get();
            let layoutKey = layout as usize;
            let makeBindGroup = || {
                let mut textureEntry = WGPUBindGroupEntry::default();
                textureEntry.binding = IMAGE_TEXTURE_IDX;
                textureEntry.textureView = imageTextureView.Get();
                let mut samplerEntry = WGPUBindGroupEntry::default();
                samplerEntry.binding = WEBGPU_IMAGE_SAMPLER_IDX;
                samplerEntry.sampler = context.m_imageSamplers[samplerKey as usize].Get();
                let entries = [textureEntry, samplerEntry];
                let mut descriptor = WGPUBindGroupDescriptor::default();
                descriptor.layout = layout;
                descriptor.entryCount = entries.len();
                descriptor.entries = entries.as_ptr();
                unsafe { context.m_device.CreateBindGroup(&descriptor) }
            };
            if let Some(texture) = batch.imageTexture {
                let textureImpl = unsafe { &*texture.as_ptr().cast::<TextureWebGPUImpl>() };
                let mut cached = textureImpl.m_cachedBindGroups.borrow_mut();
                let rawGroup = if let Some((_, _, existing)) = cached
                    .iter()
                    .find(|(l, s, _)| *l == layoutKey && *s == samplerKey)
                {
                    existing.Get()
                } else {
                    let group = makeBindGroup();
                    let raw = group.Get();
                    cached.push((layoutKey, samplerKey, group));
                    raw
                };
                unsafe {
                    drawEncoder.SetBindGroup(
                        PER_DRAW_BINDINGS_SET as u32,
                        rawGroup,
                        0,
                        std::ptr::null(),
                    )
                };
            } else if imageTextureView.Get() == context.m_nullTextureView.Get() {
                let mut cached = context.m_nullImageBindGroups.borrow_mut();
                let rawGroup = if let Some((_, _, existing)) = cached
                    .iter()
                    .find(|(l, s, _)| *l == layoutKey && *s == samplerKey)
                {
                    existing.Get()
                } else {
                    let group = makeBindGroup();
                    let raw = group.Get();
                    cached.push((layoutKey, samplerKey, group));
                    raw
                };
                unsafe {
                    drawEncoder.SetBindGroup(
                        PER_DRAW_BINDINGS_SET as u32,
                        rawGroup,
                        0,
                        std::ptr::null(),
                    )
                };
            } else {
                let bindings = makeBindGroup();
                unsafe {
                    drawEncoder.SetBindGroup(
                        PER_DRAW_BINDINGS_SET as u32,
                        bindings.Get(),
                        0,
                        std::ptr::null(),
                    )
                };
            }
            boundImageTextureView = imageTextureView;
            boundImageSampler = Some(batch.imageSampler);
        }

        #[cfg(feature = "native-wagyu-experimental")]
        let targetIsGLFBO0 = context.m_capabilities.backendType == BackendType::OpenGLES
            && unsafe {
                super::webgpu_wagyu_decl::wgpuWagyuTextureIsSwapchain(
                    renderTarget.m_targetTexture.Get(),
                ) == super::webgpu_decl::WGPU_TRUE
            };
        #[cfg(not(feature = "native-wagyu-experimental"))]
        let targetIsGLFBO0 = false;
        let mut shaderMiscFlags = batch.shaderMiscFlags;
        if desc.interlockMode == InterlockMode::atomics && !desc.fixedFunctionColorOutput {
            if drawType == DrawType::renderPassInitialize {
                if desc.colorLoadAction == LoadAction::clear {
                    shaderMiscFlags |= ShaderMiscFlags::storeColorClear;
                } else if desc.colorLoadAction == LoadAction::preserveRenderTarget {
                    shaderMiscFlags |= ShaderMiscFlags::loadColorFromDstTexture;
                }
            } else if drawType == DrawType::renderPassResolve {
                shaderMiscFlags |= ShaderMiscFlags::coalescedResolveAndTransfer;
            }
        }
        let shaderFeatures = if desc.interlockMode == InterlockMode::atomics {
            atomicUbershaderFeatures(
                desc.combinedShaderFeatures,
                drawType,
                shaderMiscFlags,
                desc.fixedFunctionColorOutput,
                context.platformFeatures(),
            )
        } else {
            batch.shaderFeatures
        };
        let framebufferFormat = renderTarget.framebufferFormat();
        let pipelineKey = drawPipelineKey(
            drawType,
            shaderFeatures,
            desc.interlockMode,
            shaderMiscFlags,
            batch.drawContents,
            desc.fixedFunctionColorOutput,
            batch.firstBlendMode,
            framebufferFormat,
            renderPass.msaa(),
            targetIsGLFBO0,
            context.platformFeatures(),
        );
        if !context.m_drawPipelines.contains_key(&pipelineKey) {
            let pipeline = newDrawPipeline(
                context,
                drawType,
                shaderFeatures,
                desc.interlockMode,
                shaderMiscFlags,
                batch.drawContents,
                batch.firstBlendMode,
                desc.fixedFunctionColorOutput,
                framebufferFormat,
                renderPass.msaa(),
                targetIsGLFBO0,
            );
            context.m_drawPipelines.insert(pipelineKey, pipeline);
        }
        let drawPipeline = context
            .m_drawPipelines
            .get(&pipelineKey)
            .expect("draw pipeline");
        drawPipeline.bind(&drawEncoder, 0);

        match drawType {
            DrawType::midpointFanPatches
            | DrawType::midpointFanCenterAAPatches
            | DrawType::outerCurvePatches => unsafe {
                drawEncoder.SetVertexBuffer(
                    0,
                    context.m_pathPatchVertexBuffer.Get(),
                    0,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.SetIndexBuffer(
                    context.m_pathPatchIndexBuffer.Get(),
                    super::webgpu_cpp_decl::IndexFormat::Uint16.into(),
                    0,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.DrawIndexed(
                    batch.indexCountPerInstance,
                    batch.elementCount(),
                    batch.baseIndex,
                    0,
                    batch.baseElement(),
                );
            },
            DrawType::stencilOuterCubicBorrowedCoverage
            | DrawType::stencilOuterCubicReset
            | DrawType::stencilOuterCubicWinding
            | DrawType::stencilOuterCubicCover
            | DrawType::stencilOuterCubics
            | DrawType::stencilMidpointFanBorrowedCoverage
            | DrawType::stencilMidpointFans
            | DrawType::stencilMidpointFanReset
            | DrawType::stencilMidpointFanWinding
            | DrawType::stencilMidpointFanCover
            | DrawType::depthStrokes
            | DrawType::depthAAStrokes
            | DrawType::depthAAOuterHairline => unsafe {
                let indexOffset = batch.baseIndex as usize * std::mem::size_of::<u16>();
                drawEncoder.SetIndexBuffer(
                    context.m_pathPatchIndexBuffer.Get(),
                    super::webgpu_cpp_decl::IndexFormat::Uint16.into(),
                    indexOffset as u64,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                // SAFETY: the flush retains all range nodes with immutable links during the draw.
                for draw in unsafe {
                    crate::mechanical_port::source::renderer::include::rive::renderer::range_chunker_hpp::DSIndexRangeChunker::drawsForBatch(batch)
                } {
                    drawEncoder.DrawIndexed(draw.indexCount, 1, 0, draw.baseVertex, 0);
                }
            },
            DrawType::stencilDynamicMidpointFans | DrawType::stencilDynamicOuterCubics => unsafe {
                drawEncoder.SetIndexBuffer(
                    context.m_pathPatchIndexBuffer.Get(),
                    super::webgpu_cpp_decl::IndexFormat::Uint16.into(),
                    u64::from(batch.baseIndex) * std::mem::size_of::<u16>() as u64,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                // SAFETY: the frame retains the complete immutable range chain while it is submitted.
                for (rangeIndex, range) in unsafe { batch.elementRanges() }.into_iter().enumerate()
                {
                    for i in 0..drawPipeline.passCount() {
                        // The first range's pass 0 was already bound above.
                        if rangeIndex != 0 || i != 0 {
                            drawPipeline.bind(&drawEncoder, i);
                        }
                        // SAFETY: range belongs to the frame-owned immutable chain above.
                        for draw in unsafe {
                            crate::mechanical_port::source::renderer::include::rive::renderer::range_chunker_hpp::DSIndexRangeChunker::drawsForDynamicFillSubpass(
                            batch, range, drawPipeline.pipelineState(i),
                        )
                        } {
                            drawEncoder.DrawIndexed(draw.indexCount, 1, 0, draw.baseVertex, 0);
                        }
                    }
                }
            },
            DrawType::clipReset | DrawType::interiorTriangulation | DrawType::featherAtlasBlit => unsafe {
                drawEncoder.SetVertexBuffer(
                    0,
                    webgpuBuffer(rings.triangle).Get(),
                    0,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.Draw(batch.elementCount(), 1, batch.baseElement(), 0);
            },
            DrawType::imageRect => unsafe {
                assert_eq!(desc.interlockMode, InterlockMode::atomics);
                drawEncoder.SetVertexBuffer(
                    0,
                    context.m_imageRectVertexBuffer.Get(),
                    0,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.SetVertexBuffer(
                    1,
                    webgpuBuffer(rings.imageRectInstance).Get(),
                    u64::from(batch.baseElement())
                        * std::mem::size_of::<gpu::ImageRectInstance>() as u64,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.SetIndexBuffer(
                    context.m_imageRectIndexBuffer.Get(),
                    super::webgpu_cpp_decl::IndexFormat::Uint16.into(),
                    0,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.DrawIndexed(
                    batch.indexCountPerInstance,
                    batch.elementCount(),
                    batch.baseIndex,
                    0,
                    0,
                );
            },
            DrawType::imageMesh => unsafe {
                let vertex = &*batch
                    .vertexBuffer
                    .expect("image mesh vertex buffer")
                    .as_ptr()
                    .cast::<RenderBufferWebGPUImpl>();
                let uv = &*batch
                    .uvBuffer
                    .expect("image mesh uv buffer")
                    .as_ptr()
                    .cast::<RenderBufferWebGPUImpl>();
                let index = &*batch
                    .indexBuffer
                    .expect("image mesh index buffer")
                    .as_ptr()
                    .cast::<RenderBufferWebGPUImpl>();
                drawEncoder.SetVertexBuffer(
                    0,
                    vertex.submittedBuffer().Get(),
                    0,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.SetVertexBuffer(
                    1,
                    uv.submittedBuffer().Get(),
                    0,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.SetVertexBuffer(
                    2,
                    webgpuBuffer(rings.imageMeshInstance).Get(),
                    u64::from(batch.baseElement())
                        * std::mem::size_of::<gpu::ImageMeshInstance>() as u64,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.SetIndexBuffer(
                    index.submittedBuffer().Get(),
                    super::webgpu_cpp_decl::IndexFormat::Uint16.into(),
                    0,
                    super::webgpu_decl::WGPU_WHOLE_SIZE,
                );
                drawEncoder.DrawIndexed(
                    batch.indexCountPerInstance,
                    batch.elementCount(),
                    batch.baseIndex,
                    0,
                    0,
                );
            },
            DrawType::renderPassInitialize | DrawType::renderPassResolve => unsafe {
                drawEncoder.Draw(4, 1, 0, 0)
            },
        }
    }
}

pub(crate) unsafe fn flush(
    context: &mut RenderContextWebGPUImpl,
    desc: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
) {
    use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
        self as gpu, InterlockMode,
    };
    let renderTarget = unsafe {
        &mut *desc
            .renderTarget
            .expect("flush renderTarget")
            .as_ptr()
            .cast::<RenderTargetWebGPU>()
    };
    let external = desc
        .externalCommandBuffer
        .expect("WebGPU flush requires an external command buffer");
    let commandEncoder = unsafe {
        CommandEncoder::FromBorrowed(
            external
                .as_ptr()
                .cast::<super::webgpu_decl::WGPUCommandEncoderImpl>(),
        )
    };
    let rings = flushBufferRings(context);
    let ring_ptrs = [
        rings.flush as usize,
        rings.path as usize,
        rings.paintAux as usize,
        rings.contour as usize,
    ];
    if context.m_lastFlushRingPtrs.get() != ring_ptrs {
        invalidate_cached_flush_bind_groups(context);
        context.m_lastFlushRingPtrs.set(ring_ptrs);
    } else {
        let mut cache = context.m_cachedFlushBindGroups.borrow_mut();
        if cache.len() > MAX_CACHED_FLUSH_BIND_GROUPS {
            let excess = cache.len() - MAX_CACHED_FLUSH_BIND_GROUPS;
            cache.drain(..excess);
        }
    }

    if context.m_capabilities.polyfillVertexStorageBuffers {
        if desc.pathCount > 0 {
            unsafe {
                updateWebGPUStorageTexture::<gpu::PathData>(
                    rings.path,
                    desc.pathCount,
                    desc.firstPath,
                    &commandEncoder,
                );
                updateWebGPUStorageTexture::<gpu::PaintAuxData>(
                    rings.paintAux,
                    desc.pathCount,
                    desc.firstPaintAux,
                    &commandEncoder,
                );
            }
        }
        if desc.contourCount > 0 {
            unsafe {
                updateWebGPUStorageTexture::<gpu::ContourData>(
                    rings.contour,
                    desc.contourCount,
                    desc.firstContour,
                    &commandEncoder,
                )
            };
        }
    }

    let mut perFlushEntries: [WGPUBindGroupEntry; RenderContextWebGPUImpl::DRAW_BINDINGS_COUNT] =
        std::array::from_fn(|_| WGPUBindGroupEntry::default());
    perFlushEntries[0].binding = FLUSH_UNIFORM_BUFFER_IDX;
    perFlushEntries[0].buffer = unsafe { webgpuBuffer(rings.flush).Get() };
    perFlushEntries[0].offset = desc.flushUniformDataOffsetInBytes as u64;
    for (index, binding, ring, offset) in [
        (
            1,
            PATH_BUFFER_IDX,
            rings.path,
            desc.firstPath * std::mem::size_of::<gpu::PathData>(),
        ),
        (
            2,
            PAINT_AUX_BUFFER_IDX,
            rings.paintAux,
            desc.firstPaintAux * std::mem::size_of::<gpu::PaintAuxData>(),
        ),
        (
            3,
            CONTOUR_BUFFER_IDX,
            rings.contour,
            desc.firstContour * std::mem::size_of::<gpu::ContourData>(),
        ),
    ] {
        perFlushEntries[index].binding = binding;
        if context.m_capabilities.polyfillVertexStorageBuffers {
            perFlushEntries[index].textureView = unsafe { webgpuStorageTextureView(ring).Get() };
        } else {
            perFlushEntries[index].buffer = unsafe { webgpuBuffer(ring).Get() };
            perFlushEntries[index].offset = offset as u64;
        }
    }
    for (index, binding, view) in [
        (
            4,
            GAUSSIAN_INTEGRAL_TEXTURE_IDX,
            context.m_gaussianIntegralTextureView.Get(),
        ),
        (
            5,
            TESS_VERTEX_TEXTURE_IDX,
            context.m_tessVertexTextureView.Get(),
        ),
        (
            6,
            FEATHER_ATLAS_TEXTURE_IDX,
            context.m_featherAtlasTextureView.Get(),
        ),
        (7, GRAD_TEXTURE_IDX, context.m_gradientTextureView.Get()),
        (
            8,
            DST_COLOR_TEXTURE_IDX,
            if desc.interlockMode == InterlockMode::depthStencil && !desc.fixedFunctionColorOutput {
                dstColorTextureView(renderTarget).Get()
            } else {
                context.m_nullTextureView.Get()
            },
        ),
    ] {
        perFlushEntries[index].binding = binding;
        perFlushEntries[index].textureView = view;
    }
    unsafe { encodeOffscreenPasses(context, desc, &commandEncoder, &perFlushEntries, rings) };

    let contextPointer = context as *mut RenderContextWebGPUImpl;
    let mut renderPass =
        unsafe { makeDrawRenderPass(contextPointer, desc, commandEncoder.clone()) };
    let mut drawEncoder = renderPass.encoder().clone();
    let usingPLS = matches!(
        desc.interlockMode,
        InterlockMode::rasterOrdering | InterlockMode::clockwise
    );
    #[cfg(feature = "native-wagyu-experimental")]
    let usingInputAttachmentBindings = usingPLS
        && context.m_capabilities.plsType
            == PixelLocalStorageType::VK_EXT_rasterization_order_attachment_access;
    #[cfg(not(feature = "native-wagyu-experimental"))]
    let usingInputAttachmentBindings = false;
    #[cfg(feature = "native-wagyu-experimental")]
    if usingInputAttachmentBindings {
        let views = [
            renderTarget.targetTextureView(),
            clipTextureView(renderTarget),
            scratchColorTextureView(renderTarget),
            coverageTextureView(renderTarget),
        ];
        let entries: [WGPUBindGroupEntry; PLS_PLANE_COUNT] = std::array::from_fn(|index| {
            let mut entry = WGPUBindGroupEntry::default();
            entry.binding = index as u32;
            entry.textureView = views[index].Get();
            entry
        });
        let layout = drawPipelineLayout(context, desc.interlockMode).m_bindGroupLayouts
            [PLS_TEXTURE_BINDINGS_SET]
            .Get();
        let mut groupDescriptor = WGPUBindGroupDescriptor::default();
        groupDescriptor.layout = layout;
        groupDescriptor.entryCount = entries.len();
        groupDescriptor.entries = entries.as_ptr();
        let bindings = unsafe { context.m_device.CreateBindGroup(&groupDescriptor) };
        unsafe {
            drawEncoder.SetBindGroup(
                PLS_TEXTURE_BINDINGS_SET as u32,
                bindings.Get(),
                0,
                std::ptr::null(),
            )
        };
    }

    #[cfg(feature = "native-wagyu-experimental")]
    let usingShaderPixelLocalStorageEXT = usingPLS
        && context.m_capabilities.plsType
            == PixelLocalStorageType::GL_EXT_shader_pixel_local_storage;
    #[cfg(not(feature = "native-wagyu-experimental"))]
    let usingShaderPixelLocalStorageEXT = false;
    #[cfg(feature = "native-wagyu-experimental")]
    if usingShaderPixelLocalStorageEXT {
        if desc.fixedFunctionColorOutput {
            assert!(context.m_capabilities.GL_EXT_shader_pixel_local_storage2);
            let clearValues = [desc.coverageClearValue, 0];
            unsafe {
                super::webgpu_wagyu_decl::wgpuWagyuRenderPassEncoderClearPixelLocalStorage(
                    drawEncoder.Get(),
                    0,
                    clearValues.len() as u32,
                    clearValues.as_ptr(),
                )
            };
        } else {
            let mut clearColor = [0.0; 4];
            let loadActions = BuildLoadActionsEXT(desc, &mut clearColor);
            let key = loadStoreEXTPipelineKey(loadActions, renderTarget.framebufferFormat());
            if !context.m_loadStoreEXTPipelines.contains_key(&key) {
                let pipeline =
                    newLoadStoreEXTPipeline(context, loadActions, renderTarget.framebufferFormat());
                context.m_loadStoreEXTPipelines.insert(key, pipeline);
            }
            let (layout, pipeline) = {
                let selected = context
                    .m_loadStoreEXTPipelines
                    .get(&key)
                    .expect("load pipeline");
                (
                    selected.m_bindGroupLayout.clone(),
                    selected.m_renderPipeline.clone(),
                )
            };
            if loadActions.has(LoadStoreActionsEXT::clearColor) {
                let uniforms = context
                    .m_loadStoreEXTUniforms
                    .as_mut()
                    .expect("load/store EXT uniforms");
                let mapped = uniforms.mapBuffer(std::mem::size_of_val(&clearColor));
                unsafe {
                    std::ptr::copy_nonoverlapping(
                        clearColor.as_ptr().cast::<u8>(),
                        mapped.cast::<u8>(),
                        std::mem::size_of_val(&clearColor),
                    )
                };
                uniforms.unmapAndSubmitBuffer();
                let mut entry = WGPUBindGroupEntry::default();
                entry.buffer = uniforms.submittedBuffer().Get();
                let mut groupDescriptor = WGPUBindGroupDescriptor::default();
                groupDescriptor.layout = layout.Get();
                groupDescriptor.entryCount = 1;
                groupDescriptor.entries = &entry;
                let bindings = unsafe { context.m_device.CreateBindGroup(&groupDescriptor) };
                unsafe { drawEncoder.SetBindGroup(0, bindings.Get(), 0, std::ptr::null()) };
            }
            unsafe {
                drawEncoder.SetPipeline(pipeline.Get());
                drawEncoder.Draw(4, 1, 0, 0);
            }
        }
    }

    let perFlushLayout = drawPipelineLayout(context, desc.interlockMode).m_bindGroupLayouts
        [PER_FLUSH_BINDINGS_SET]
        .Get();
    let perFlushBindings = if perFlushEntries[8].textureView == context.m_nullTextureView.Get() {
        cached_flush_bind_group(context, perFlushLayout, &perFlushEntries)
    } else {
        let mut groupDescriptor = WGPUBindGroupDescriptor::default();
        groupDescriptor.layout = perFlushLayout;
        groupDescriptor.entryCount = perFlushEntries.len();
        groupDescriptor.entries = perFlushEntries.as_ptr();
        MaybeCachedBindGroup::Owned(unsafe { context.m_device.CreateBindGroup(&groupDescriptor) })
    };

    executeDrawList(
        context,
        desc,
        renderTarget,
        rings,
        &mut *renderPass,
        &mut drawEncoder,
        &perFlushBindings,
    );

    #[cfg(feature = "native-wagyu-experimental")]
    if usingShaderPixelLocalStorageEXT && !desc.fixedFunctionColorOutput {
        let actions = LoadStoreActionsEXT::storeColor;
        let key = loadStoreEXTPipelineKey(actions, renderTarget.framebufferFormat());
        if !context.m_loadStoreEXTPipelines.contains_key(&key) {
            let pipeline =
                newLoadStoreEXTPipeline(context, actions, renderTarget.framebufferFormat());
            context.m_loadStoreEXTPipelines.insert(key, pipeline);
        }
        let pipeline = context
            .m_loadStoreEXTPipelines
            .get(&key)
            .expect("store pipeline")
            .m_renderPipeline
            .clone();
        unsafe {
            drawEncoder.SetPipeline(pipeline.Get());
            drawEncoder.Draw(4, 1, 0, 0);
        }
    }
}

pub(crate) unsafe fn ensureCanvasBacking(
    context: &mut RenderContextWebGPUImpl,
    canvas: *mut crate::mechanical_port::source::renderer::include::rive::renderer::render_canvas_hpp::RenderCanvas,
) {
    let canvas = unsafe { &mut *canvas };
    if canvas.isBacked() {
        return;
    }
    let (width, height) = (canvas.width(), canvas.height());

    let texture = makeTexture(
        &context.m_device,
        (TextureUsage::TextureBinding | TextureUsage::RenderAttachment | TextureUsage::CopySrc)
            .intoBitmask(),
        width,
        height,
        TextureFormat::RGBA8Unorm,
        1,
    );
    let texture = make_rcp(|| *TextureWebGPUImpl::new(width, height, texture));
    let mut renderTarget = makeRenderTarget(context, TextureFormat::RGBA8Unorm, width, height);
    unsafe {
        (&mut *renderTarget.get())
            .setTargetTextureView((&*texture.get()).textureView(), (&*texture.get()).texture())
    };
    let texture: rcp<RiveTexture> = unsafe { static_rcp_cast(texture) };
    let renderTarget: rcp<RenderTarget> = unsafe { static_rcp_cast(renderTarget) };
    canvas.setBacking(texture, renderTarget);
}

pub(crate) fn makeOreContext(
    context: &RenderContextWebGPUImpl,
) -> Option<Box<super::ore_context_wgpu_decl::ContextWGPU>> {
    super::ore_context_wgpu_decl::ContextWGPU::Make(
        (&*context.m_device).clone(),
        (&*context.m_queue).clone(),
        context.m_capabilities.backendType,
    )
}

pub(crate) fn makeCommandBuffer(context: &mut RenderContextWebGPUImpl) -> *mut core::ffi::c_void {
    let encoder = unsafe { context.m_device.CreateCommandEncoder(std::ptr::null()) };
    encoder.MoveToCHandle().cast()
}

pub(crate) unsafe fn commitCommandBuffer(
    context: &mut RenderContextWebGPUImpl,
    commandBuffer: *mut core::ffi::c_void,
) {
    if commandBuffer.is_null() {
        return;
    }
    let encoder = unsafe { CommandEncoder::Acquire(commandBuffer.cast()) };
    let commands = unsafe { encoder.Finish(std::ptr::null()) };
    let command = commands.Get();
    unsafe { context.m_queue.Submit(1, &command) };
}

impl RenderContextHelperImplAccess for RenderContextWebGPUImpl {
    fn renderContextHelperImpl(&self) -> &RenderContextHelperImpl {
        &self.base
    }

    fn renderContextHelperImplMut(&mut self) -> &mut RenderContextHelperImpl {
        &mut self.base
    }
}

impl RenderContextHelperBufferFactoryContract for RenderContextWebGPUImpl {
    fn makeUniformBufferRing(
        &mut self,
        capacityInBytes: usize,
    ) -> Option<Box<dyn BufferRingContract>> {
        invalidate_cached_flush_bind_groups(self);
        let capacity = capacityInBytes.max(256);
        assert_eq!(capacity % 256, 0);
        Some(Box::new(BufferWebGPU::new(
            (&*self.m_device).clone(),
            (&*self.m_queue).clone(),
            capacity,
            super::webgpu_cpp_decl::BufferUsage::Uniform,
        )))
    }

    fn makeStorageBufferRing(
        &mut self,
        capacityInBytes: usize,
        bufferStructure: StorageBufferStructure,
    ) -> Option<Box<dyn BufferRingContract>> {
        invalidate_cached_flush_bind_groups(self);
        if self.m_capabilities.polyfillVertexStorageBuffers {
            Some(Box::new(StorageTextureBufferWebGPU::new(
                (&*self.m_device).clone(),
                (&*self.m_queue).clone(),
                capacityInBytes,
                bufferStructure,
            )))
        } else {
            Some(Box::new(BufferWebGPU::new(
                (&*self.m_device).clone(),
                (&*self.m_queue).clone(),
                capacityInBytes,
                super::webgpu_cpp_decl::BufferUsage::Storage,
            )))
        }
    }

    fn makeVertexBufferRing(
        &mut self,
        capacityInBytes: usize,
    ) -> Option<Box<dyn BufferRingContract>> {
        Some(Box::new(BufferWebGPU::new(
            (&*self.m_device).clone(),
            (&*self.m_queue).clone(),
            capacityInBytes,
            super::webgpu_cpp_decl::BufferUsage::Vertex,
        )))
    }
}

impl RenderContextHelperBackendContract for RenderContextWebGPUImpl {
    fn makeRenderBuffer(
        &mut self,
        ty: RenderBufferType,
        flags: RenderBufferFlags,
        bytes: usize,
    ) -> rcp<RenderBuffer> {
        makeRenderBuffer(self, ty, flags, bytes)
    }

    fn makeImageTexture(
        &mut self,
        width: u32,
        height: u32,
        levels: u32,
        format: GPUTextureFormat,
        data: &[u8],
        blockWidth: u8,
        blockHeight: u8,
        srgb: bool,
        generateRemainingMips: bool,
    ) -> rcp<RiveTexture> {
        makeImageTexture(
            self,
            width,
            height,
            levels,
            format,
            data,
            blockWidth,
            blockHeight,
            srgb,
            generateRemainingMips,
        )
    }

    unsafe fn ensureCanvasBacking(
        &mut self,
        canvas: *mut crate::mechanical_port::source::renderer::include::rive::renderer::render_canvas_hpp::RenderCanvas,
    ) {
        unsafe { ensureCanvasBacking(self, canvas) }
    }

    #[cfg(any(
        feature = "native-ore-metal-experimental",
        feature = "native-ore-vulkan-experimental",
        feature = "native-webgpu-experimental",
        feature = "ore-gl"
    ))]
    fn makeOreContext(
        &mut self,
    ) -> Option<Box<crate::mechanical_port::source::include::rive::factory_hpp::OreContext>> {
        makeOreContext(self).map(|context| {
            Box::new(
                crate::mechanical_port::source::include::rive::factory_hpp::OreContext::WGPU(
                    std::rc::Rc::new(std::cell::RefCell::new(*context)),
                ),
            )
        })
    }

    fn resizeGradientTexture(&mut self, width: u32, height: u32) {
        resizeGradientTexture(self, width, height)
    }

    fn resizeTessellationTexture(&mut self, width: u32, height: u32) {
        resizeTessellationTexture(self, width, height)
    }

    fn resizeFeatherAtlasTexture(&mut self, width: u32, height: u32) {
        resizeFeatherAtlasTexture(self, width, height)
    }

    fn resizeAtomicCoverageBacking(&mut self, width: u32, height: u32) {
        resizeAtomicCoverageBacking(self, width, height)
    }

    unsafe fn flush(
        &mut self,
        descriptor: &crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::FlushDescriptor,
    ) {
        unsafe { flush(self, descriptor) }
    }

    fn makeCommandBuffer(&mut self) -> *mut core::ffi::c_void {
        makeCommandBuffer(self)
    }

    unsafe fn commitCommandBuffer(&mut self, commandBuffer: *mut core::ffi::c_void) {
        unsafe { commitCommandBuffer(self, commandBuffer) }
    }
}

pub(crate) fn MakeContext(
    adapter: Adapter,
    device: Device,
    queue: Queue,
    contextOptions: ContextOptions,
) -> std::pin::Pin<Box<RenderContext>> {
    let mut implementation = Box::new(newContext(adapter, device, queue, contextOptions));
    initGPUObjects(&mut implementation);
    <RenderContext as RenderContextContract>::new(implementation)
}

pub(crate) const SOURCE_CPP_LINE_COUNT: usize = 5115;
pub(crate) const SOURCE_TOP_LEVEL_HELPER_COUNT: usize = 14;
const _: [(); 180745] = [(); PINNED_SOURCE.len()];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn specialization_values_keep_the_upstream_semantic_slots() {
        for (feature, expectedIndex) in [
            (ShaderFeatures::ENABLE_CLIPPING, 0),
            (ShaderFeatures::ENABLE_CLIP_RECT, 1),
            (ShaderFeatures::ENABLE_ADVANCED_BLEND, 2),
            (ShaderFeatures::ENABLE_FEATHER, 3),
            (ShaderFeatures::ENABLE_MODULATED_IMAGE, 4),
            (ShaderFeatures::ENABLE_EVEN_ODD, 5),
            (ShaderFeatures::ENABLE_NESTED_CLIPPING, 6),
            (ShaderFeatures::ENABLE_HSL_BLEND_MODES, 7),
            (ShaderFeatures::ENABLE_DITHER, 8),
            (ShaderFeatures::ENABLE_ANGULAR_GRADIENT, 9),
        ] {
            let values = shaderPermutationFlags(
                gpu::DrawType::midpointFanPatches,
                feature,
                ShaderMiscFlags::none,
            );
            assert_eq!(values[expectedIndex], 1.0);
            assert_eq!(values.iter().sum::<f64>(), 1.0);
        }
        for (flag, expectedIndex) in [
            (ShaderMiscFlags::clockwiseFill, 10),
            (ShaderMiscFlags::nestedClipUpdateOnly, 11),
            (ShaderMiscFlags::borrowedCoveragePass, 12),
            (ShaderMiscFlags::storeColorClear, 13),
            (ShaderMiscFlags::loadColorFromDstTexture, 14),
        ] {
            let values = shaderPermutationFlags(
                gpu::DrawType::midpointFanPatches,
                ShaderFeatures::NONE,
                flag,
            );
            assert_eq!(values[expectedIndex], 1.0);
            assert_eq!(values.iter().sum::<f64>(), 1.0);
        }
        let values = shaderPermutationFlags(
            gpu::DrawType::midpointFanPatches,
            ShaderFeatures::NONE,
            ShaderMiscFlags::none,
        );
        assert_eq!(values, [0.0; 18]);
        let values = shaderPermutationFlags(
            gpu::DrawType::depthAAOuterHairline,
            ShaderFeatures::NONE,
            ShaderMiscFlags::none,
        );
        assert_eq!(values[17], 1.0);
        assert_eq!(values.iter().sum::<f64>(), 1.0);
        for draw_type in [gpu::DrawType::depthStrokes, gpu::DrawType::depthAAStrokes] {
            let values =
                shaderPermutationFlags(draw_type, ShaderFeatures::NONE, ShaderMiscFlags::none);
            assert_eq!(values[16], 1.0);
            assert_eq!(values.iter().sum::<f64>(), 1.0);
        }
    }

    #[test]
    fn atomic_scissor_conversion_accepts_zero_and_positive_bounds() {
        assert_eq!(
            checkedScissorRect(&IAABB {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            }),
            [0, 0, 0, 0]
        );
        assert_eq!(
            checkedScissorRect(&IAABB {
                left: 3,
                top: 5,
                right: 13,
                bottom: 25,
            }),
            [3, 5, 10, 20]
        );
    }

    #[test]
    #[should_panic(expected = "WebGPU scissor left must be nonnegative")]
    fn atomic_scissor_conversion_rejects_negative_origin() {
        let _ = checkedScissorRect(&IAABB {
            left: -1,
            top: 0,
            right: 1,
            bottom: 1,
        });
    }

    #[test]
    #[should_panic(expected = "WebGPU scissor width must be nonnegative and fit u32")]
    fn atomic_scissor_conversion_rejects_inverted_bounds() {
        let _ = checkedScissorRect(&IAABB {
            left: 2,
            top: 0,
            right: 1,
            bottom: 1,
        });
    }

    #[test]
    #[should_panic(expected = "WebGPU scissor width must be nonnegative and fit u32")]
    fn atomic_scissor_conversion_rejects_overflow() {
        let _ = checkedScissorRect(&IAABB {
            left: i32::MIN,
            top: 0,
            right: i32::MAX,
            bottom: 1,
        });
    }

    #[test]
    fn specialization_entries_keep_the_shifted_upstream_indices() {
        // WebGPU shares the 18-slot specialization contract with Vulkan.
        // Only declared slots are sent.
        let mut values = [0.0; SPECIALIZATION_COUNT];
        values[13] = 1.0;
        values[14] = 2.0;
        values[15] = 3.0;
        values[16] = 4.0;
        values[17] = 5.0;
        let entries = buildConstantEntries(
            Some(
                "@id(13) override clear = false;\n@id(14) override load = false;\n@id(15) override arm = false;\n@id(16) override polar = false;\n@id(17) override hairline = false;",
            ),
            &values,
        );
        assert_eq!(SPECIALIZATION_COUNT, 18);
        assert_eq!(
            SPECIALIZATION_IDS,
            [
                "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12", "13", "14",
                "15", "16", "17"
            ]
        );
        assert_eq!(
            entries.iter().map(|entry| entry.value).collect::<Vec<_>>(),
            [1.0, 2.0, 3.0, 4.0, 5.0]
        );
        assert!(buildConstantEntries(None, &values).is_empty());
    }

    const GENERATED_GLSL_PRODUCTS: [&str; 18] = [
        include_str!("../webgl2/source/generated_glsl_embedded/advanced_blend.minified.glsl"),
        include_str!("../webgl2/source/generated_glsl_embedded/bezier_utils.minified.glsl"),
        include_str!("../webgl2/source/generated_glsl_embedded/color_ramp.minified.glsl"),
        include_str!("../webgl2/source/generated_glsl_embedded/common.minified.glsl"),
        include_str!("../webgl2/source/generated_glsl_embedded/constants.minified.glsl"),
        include_str!("../webgl2/source/generated_glsl_embedded/draw_clockwise_clip.minified.frag"),
        include_str!("../webgl2/source/generated_glsl_embedded/draw_clockwise_path.minified.frag"),
        include_str!("../webgl2/source/generated_glsl_embedded/draw_image_mesh.minified.vert"),
        include_str!("../webgl2/source/generated_glsl_embedded/draw_mesh.minified.frag"),
        include_str!("../webgl2/source/generated_glsl_embedded/draw_path.minified.vert"),
        include_str!("../webgl2/source/generated_glsl_embedded/draw_path_common.minified.glsl"),
        include_str!(
            "../webgl2/source/generated_glsl_embedded/draw_raster_order_path.minified.frag"
        ),
        include_str!("../webgl2/source/generated_glsl_embedded/flush_uniforms.minified.glsl"),
        include_str!("../webgl2/source/generated_glsl_embedded/glsl.minified.glsl"),
        include_str!(
            "../webgl2/source/generated_glsl_embedded/gradient_packing_common.minified.glsl"
        ),
        include_str!("../webgl2/source/generated_glsl_embedded/pls_load_store_ext.minified.glsl"),
        include_str!("../webgl2/source/generated_glsl_embedded/render_atlas.minified.glsl"),
        include_str!("../webgl2/source/generated_glsl_embedded/tessellate.minified.glsl"),
    ];

    #[test]
    fn generated_glsl_output_denominator_is_frozen() {
        assert_eq!(GENERATED_GLSL_PRODUCTS.len(), 18);
        assert_eq!(
            GENERATED_GLSL_PRODUCTS
                .iter()
                .map(|source| source.len())
                .sum::<usize>(),
            47_270
        );
    }

    #[test]
    fn assembled_spirv_sampler_define_matches_embedded_shader_conditional() {
        let mut source = String::from("#version 460\n");
        addGlslDefine(&mut source, GLSL_TARGET_SPIRV);
        addGlslDefine(&mut source, GLSL_USE_WEBGPU_SAMPLERS);
        appendGlslParts(&mut source, &[GLSL_GLSL]);
        let define = format!("#define {GLSL_USE_WEBGPU_SAMPLERS} true\n");
        let conditional = format!("#ifdef {GLSL_USE_WEBGPU_SAMPLERS}\n");
        let define_pos = source.find(&define).expect("sampler define emitted");
        let conditional_pos = source
            .find(&conditional)
            .expect("same symbol selects sampler bindings");
        assert!(define_pos < conditional_pos);
        assert!(source[conditional_pos..].starts_with(
            "#ifdef VF\n#define f4(W5,a) layout(set=Uh,binding=W5) uniform mediump sampler a;\n"
        ));
        assert!(!source.contains("#ifdef USE_WEBGPU_SAMPLERS"));
    }

    #[test]
    fn minified_export_names_match_the_frozen_map() {
        let exports = include_str!("source/generated_glsl/glsl.glsl.exports.h");
        assert_eq!(
            crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::ShaderFeatureCount,
            10
        );
        for (sourceName, generatedName) in [
            ("VERTEX", GLSL_VERTEX),
            ("FRAGMENT", GLSL_FRAGMENT),
            ("POST_INVERT_Y", GLSL_POST_INVERT_Y),
            (
                "DISABLE_SHADER_STORAGE_BUFFERS",
                GLSL_DISABLE_SHADER_STORAGE_BUFFERS,
            ),
            ("DRAW_PATH", GLSL_DRAW_PATH),
            ("ENABLE_FEATHER", GLSL_ENABLE_FEATHER),
            ("ENABLE_INSTANCE_INDEX", GLSL_ENABLE_INSTANCE_INDEX),
            (
                "BASE_INSTANCE_UNIFORM_NAME",
                GLSL_BASE_INSTANCE_UNIFORM_NAME,
            ),
            ("ATLAS_FEATHERED_FILL", GLSL_ATLAS_FEATHERED_FILL),
            ("ATLAS_FEATHERED_STROKE", GLSL_ATLAS_FEATHERED_STROKE),
            ("CLEAR_COLOR", GLSL_CLEAR_COLOR),
            ("LOAD_COLOR", GLSL_LOAD_COLOR),
            ("STORE_COLOR", GLSL_STORE_COLOR),
            ("CLEAR_COVERAGE", GLSL_CLEAR_COVERAGE),
            ("CLEAR_CLIP", GLSL_CLEAR_CLIP),
            ("ENABLE_CLIPPING", GLSL_ENABLE_CLIPPING),
            ("ENABLE_CLIP_RECT", GLSL_ENABLE_CLIP_RECT),
            ("ENABLE_ADVANCED_BLEND", GLSL_ENABLE_ADVANCED_BLEND),
            ("ENABLE_EVEN_ODD", GLSL_ENABLE_EVEN_ODD),
            ("ENABLE_NESTED_CLIPPING", GLSL_ENABLE_NESTED_CLIPPING),
            ("ENABLE_HSL_BLEND_MODES", GLSL_ENABLE_HSL_BLEND_MODES),
            ("ENABLE_DITHER", GLSL_ENABLE_DITHER),
            ("ENABLE_MODULATED_IMAGE", GLSL_ENABLE_MODULATED_IMAGE),
            ("ENABLE_ANGULAR_GRADIENT", GLSL_ENABLE_ANGULAR_GRADIENT),
            ("TARGET_SPIRV", GLSL_TARGET_SPIRV),
            ("USE_WEBGPU_SAMPLERS", GLSL_USE_WEBGPU_SAMPLERS),
            ("PLS_IMPL_EXT_NATIVE", GLSL_PLS_IMPL_EXT_NATIVE),
            ("PLS_IMPL_NONE", GLSL_PLS_IMPL_NONE),
            ("PLS_IMPL_SUBPASS_LOAD", GLSL_PLS_IMPL_SUBPASS_LOAD),
            ("DRAW_INTERIOR_TRIANGLES", GLSL_DRAW_INTERIOR_TRIANGLES),
            ("FEATHER_ATLAS_BLIT", GLSL_FEATHER_ATLAS_BLIT),
            ("DRAW_IMAGE", GLSL_DRAW_IMAGE),
            ("DRAW_IMAGE_RECT", GLSL_DRAW_IMAGE_RECT),
            ("DRAW_IMAGE_MESH", GLSL_DRAW_IMAGE_MESH),
            (
                "FIXED_FUNCTION_COLOR_OUTPUT",
                GLSL_FIXED_FUNCTION_COLOR_OUTPUT,
            ),
            ("CLOCKWISE_FILL", GLSL_CLOCKWISE_FILL),
            ("BORROWED_COVERAGE_PASS", GLSL_BORROWED_COVERAGE_PASS),
            ("OPTIONALLY_FLAT", GLSL_OPTIONALLY_FLAT),
        ] {
            assert!(exports.contains(&format!("#define GLSL_{sourceName} \"{generatedName}\"")));
        }
    }

    #[test]
    fn load_store_pipeline_key_preserves_all_action_bits() {
        let actions = LoadStoreActionsEXT(
            LoadStoreActionsEXT::clearColor.0
                | LoadStoreActionsEXT::loadColor.0
                | LoadStoreActionsEXT::storeColor.0
                | LoadStoreActionsEXT::clearCoverage.0
                | LoadStoreActionsEXT::clearClip.0,
        );
        let key = loadStoreEXTPipelineKey(actions, TextureFormat::RGBA8Unorm);
        assert_eq!(key & 0x1f, 0x1f);
        assert_eq!(key >> 5, TextureFormat::RGBA8Unorm.0);
    }

    #[test]
    fn webgpu_wgsl_stripped_sources_preserve_overrides_and_shrink_size() {
        let samples = [
            (
                "atomic_draw_path.webgpu_frag.wgsl",
                include_str!("../../generated/atomic_draw_path.webgpu_frag.wgsl"),
                WGSL_ATOMIC_DRAW_PATH_WEBGPU_FRAG,
            ),
            (
                "draw_depthstencil_path.webgpu_vert.wgsl",
                include_str!("../../generated/draw_depthstencil_path.webgpu_vert.wgsl"),
                WGSL_DRAW_DEPTHSTENCIL_PATH_WEBGPU_VERT,
            ),
            (
                "tessellate.webgpu_vert.wgsl",
                include_str!("../../generated/tessellate.webgpu_vert.wgsl"),
                WGSL_TESSELLATE_WEBGPU_VERT,
            ),
            (
                "color_ramp.frag.wgsl",
                include_str!("../../generated/color_ramp.frag.wgsl"),
                WGSL_COLOR_RAMP_FRAG,
            ),
        ];
        for (name, raw, stripped) in samples {
            assert!(
                stripped.len() < raw.len(),
                "{name}: expected stripped WGSL ({}) to be smaller than raw ({})",
                stripped.len(),
                raw.len()
            );
            for line in stripped.lines() {
                assert!(!line.is_empty(), "{name}: unexpected blank line in stripped WGSL");
                assert_eq!(line, line.trim(), "{name}: unexpected leading/trailing whitespace");
            }
            for index in 0..SPECIALIZATION_COUNT {
                assert_eq!(
                    shaderUsesOverride(raw, index),
                    shaderUsesOverride(stripped, index),
                    "{name}: @id({index}) override detection diverged after stripping"
                );
            }
        }
    }

    #[test]
    fn atomic_backing_allocation_retains_high_water_mark_and_frees_on_zero() {
        let limit = 128 * 1024 * 1024;
        // First allocation grows with 25% headroom (4096-byte aligned).
        let alloc = next_atomic_backing_allocation(0, 17_940_480, limit).expect("initial allocation");
        assert!(alloc >= 21_872_640, "25% headroom covers small animated resize: {alloc}");
        assert_eq!(alloc % 4096, 0);

        // Subsequent small animated resizes stay inside allocated capacity -> zero reallocations.
        assert_eq!(next_atomic_backing_allocation(alloc, 18_432_000, limit), None);
        assert_eq!(next_atomic_backing_allocation(alloc, 19_415_040, limit), None);
        assert_eq!(next_atomic_backing_allocation(alloc, 21_872_640, limit), None);

        // Smaller offscreen canvases rendered in the same frame reuse the
        // high-water backing without mid-frame shrink/reallocate thrash.
        assert_eq!(next_atomic_backing_allocation(alloc, alloc / 2, limit), None);
        assert_eq!(next_atomic_backing_allocation(alloc, alloc / 5, limit), None);

        // Exceeding allocated capacity reallocates with headroom.
        let grown = next_atomic_backing_allocation(alloc, alloc + 4096, limit).expect("growth");
        assert!(grown > alloc + 4096);

        // Large target near maxStorageBufferBindingSize (e.g. 5632x5632 = 126,877,696 B)
        // caps headroom at the device limit instead of exceeding it.
        let near_limit = next_atomic_backing_allocation(0, 126_877_696, limit).expect("near limit");
        assert!(near_limit >= 126_877_696 && near_limit <= limit, "capped at limit: {near_limit}");

        // Zero frees buffers; repeated zero is a no-op.
        assert_eq!(next_atomic_backing_allocation(alloc, 0, limit), Some(0));
        assert_eq!(next_atomic_backing_allocation(0, 0, limit), None);
    }

    #[test]
    fn coalesced_atomic_ubershader_keys_collapse_feature_bit_churn() {
        use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp::{
            DrawContents, DrawType, InterlockMode, PlatformFeatures, ShaderFeatures,
            ShaderMiscFlags,
        };
        let mut platform = PlatformFeatures::default();
        platform.supportsAtomicMode = true;
        platform.avoidFixedFunctionAtomicColorOutput = true;

        let feature_sets = [
            ShaderFeatures::NONE,
            ShaderFeatures::ENABLE_CLIPPING,
            ShaderFeatures(
                ShaderFeatures::ENABLE_CLIPPING.0
                    | ShaderFeatures::ENABLE_FEATHER.0
                    | ShaderFeatures::ENABLE_EVEN_ODD.0,
            ),
            ShaderFeatures(
                ShaderFeatures::ENABLE_CLIP_RECT.0
                    | ShaderFeatures::ENABLE_ADVANCED_BLEND.0
                    | ShaderFeatures::ENABLE_HSL_BLEND_MODES.0
                    | ShaderFeatures::ENABLE_DITHER.0
                    | ShaderFeatures::ENABLE_ANGULAR_GRADIENT.0,
            ),
        ];

        for (draw_type, misc) in [
            (DrawType::renderPassInitialize, ShaderMiscFlags::storeColorClear),
            (
                DrawType::renderPassInitialize,
                ShaderMiscFlags::loadColorFromDstTexture,
            ),
            (DrawType::midpointFanPatches, ShaderMiscFlags::none),
            (DrawType::outerCurvePatches, ShaderMiscFlags::none),
            (DrawType::interiorTriangulation, ShaderMiscFlags::none),
            (DrawType::featherAtlasBlit, ShaderMiscFlags::none),
            (DrawType::imageRect, ShaderMiscFlags::none),
            (DrawType::imageMesh, ShaderMiscFlags::none),
            (
                DrawType::renderPassResolve,
                ShaderMiscFlags::coalescedResolveAndTransfer,
            ),
        ] {
            let base_features =
                atomicUbershaderFeatures(ShaderFeatures::NONE, draw_type, misc, false, &platform);
            let base_key = drawPipelineKey(
                draw_type,
                base_features,
                InterlockMode::atomics,
                misc,
                DrawContents::none,
                false,
                nux_render_api::BlendMode::SrcOver,
                TextureFormat::BGRA8Unorm,
                false,
                false,
                &platform,
            );
            for features in feature_sets {
                let resolved =
                    atomicUbershaderFeatures(features, draw_type, misc, false, &platform);
                assert_eq!(resolved, base_features);
                let key = drawPipelineKey(
                    draw_type,
                    resolved,
                    InterlockMode::atomics,
                    misc,
                    DrawContents::none,
                    false,
                    nux_render_api::BlendMode::SrcOver,
                    TextureFormat::BGRA8Unorm,
                    false,
                    false,
                    &platform,
                );
                assert_eq!(key, base_key);
            }
        }
    }
}
