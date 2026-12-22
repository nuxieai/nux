//! ORE GPU executor for native `<model3d>` glTF 2.0 metallic-roughness PBR rendering.
//!
//! Runs directly on the active [`OreContextHandle`] exposed by [`Factory::ore`]
//! across WebGPU, WebGL2, Apple Metal, and Android Vulkan SPIR-V — zero Luau VM,
//! zero `wgpu` dependency. On headless/recording factories (`factory.ore().is_none()`),
//! returns `Ok(None)` cleanly.

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use crate::compact_hash_map::CompactU64HashMap;

use nux_ore_metal::bind_group_layout::{bindingMapForStages, makeBindGroupLayoutFromBindingMap};
use nux_ore_metal::context::{ContextApi, ShaderTarget};
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nux_ore_metal::types::{
    BindGroupDesc, BlendFactor, BlendOp, BlendState, BufferDesc, BufferUsage, ClearColor,
    ColorAttachment, ColorTargetState, ColorWriteMask, CompareFunction, CullMode,
    DepthStencilAttachment, DepthStencilState, FaceWinding, Filter, IndexFormat, LoadOp,
    PipelineDesc, PrimitiveTopology, RenderPassDesc, SampEntry, SamplerDesc, StoreOp, TexEntry,
    TextureAspect, TextureDataDesc, TextureDesc, TextureFormat, TextureViewDesc,
    TextureViewDimension, UBOEntry, VertexAttribute, VertexBufferLayout, VertexFormat,
    VertexStepMode, WrapMode,
};
use sha2::{Digest, Sha256};

use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::shader_hook_runner::{RetainedTarget, decode_hook_artifact, ensure_retained_target};
use crate::{
    Factory, GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection, GpuCanvasShaderProfile,
    GpuCanvasShaderProvenance, GpuCanvasShaderStage, OreContextHandle, RenderCanvasHandle,
};

const MODEL3D_LABEL: &str = "nuxie.model3d.pbr";
const MODEL3D_SHADER_ASSET_ID: u32 = u32::MAX - 1;
const MODEL3D_VERTEX_STRIDE: u32 = 56;
pub const MODEL3D_UBO_BYTE_SIZE: usize = 368;
const ROW_ALIGNMENT: u32 = 256;

/// SHA-256 of the exact repository-embedded, unsigned-enveloped
/// `crates/nux-model3d/shaders/model3d_pbr.rstb` binary (4-backend `All`,
/// iOS `AppleMetal`, and Android `AndroidVulkan` canonical slices). Only bytes
/// matching one of these exact digests are granted built-in native Metal/Vulkan
/// provenance.
const BUILTIN_MODEL3D_PBR_SHA256: [u8; 32] = [
    0x73, 0x2e, 0x80, 0x59, 0x7d, 0xa0, 0x57, 0x43, 0x70, 0x20, 0x12, 0xc9, 0xc6, 0x10, 0xb1, 0x36,
    0x41, 0x7d, 0xde, 0x7b, 0xba, 0x11, 0xf9, 0x6b, 0x57, 0xdc, 0x7a, 0x2e, 0x6b, 0x69, 0x87, 0x2a,
];
const BUILTIN_MODEL3D_PBR_APPLE_METAL_SHA256: [u8; 32] = [
    0x76, 0x0c, 0x75, 0xfb, 0x09, 0x4d, 0x44, 0xf1, 0x94, 0x06, 0x8d, 0x68, 0xc9, 0xf2, 0xa7, 0xe5,
    0x60, 0x8d, 0x45, 0xcd, 0xe7, 0x6c, 0xaf, 0x3e, 0xee, 0x82, 0x41, 0xb4, 0xe2, 0x04, 0x38, 0xc9,
];
const BUILTIN_MODEL3D_PBR_ANDROID_VULKAN_SHA256: [u8; 32] = [
    0xb7, 0xff, 0x63, 0xb3, 0x47, 0x10, 0xc0, 0x4c, 0x9b, 0x80, 0xa6, 0x7c, 0xa3, 0x0d, 0x3c, 0x7c,
    0xd0, 0xb2, 0x37, 0xfd, 0xbf, 0xfe, 0xbe, 0x1d, 0x6c, 0x88, 0xa4, 0xcf, 0x9b, 0x15, 0x7f, 0x02,
];

/// glTF texture address mode mapped to ORE `WrapMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Model3dAddressMode {
    #[default]
    Repeat,
    ClampToEdge,
    MirroredRepeat,
}

/// glTF texture filter mode mapped to ORE `Filter`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Model3dFilterMode {
    Nearest,
    #[default]
    Linear,
}

/// Sampler parameters for one glTF texture.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Model3dSamplerSpec {
    pub wrap_u: Model3dAddressMode,
    pub wrap_v: Model3dAddressMode,
    pub min_filter: Model3dFilterMode,
    pub mag_filter: Model3dFilterMode,
    /// Mipmap filter mode (`None` disables mipmapping via `maxLod = 0.0`).
    pub mipmap_filter: Option<Model3dFilterMode>,
}

impl Default for Model3dSamplerSpec {
    fn default() -> Self {
        Self {
            wrap_u: Model3dAddressMode::Repeat,
            wrap_v: Model3dAddressMode::Repeat,
            min_filter: Model3dFilterMode::Linear,
            mag_filter: Model3dFilterMode::Linear,
            mipmap_filter: Some(Model3dFilterMode::Linear),
        }
    }
}

/// Decoded straight-alpha RGBA8 pixels for one deduplicated glTF image.
#[derive(Clone, Copy, Debug)]
pub struct Model3dImageData<'a> {
    pub width: u32,
    pub height: u32,
    /// Tightly-packed straight-alpha RGBA8 pixels (`width * height * 4` bytes).
    pub rgba_pixels: &'a [u8],
}

/// glTF texture slot referencing a deduplicated image index + sampler settings.
#[derive(Clone, Copy, Debug)]
pub struct Model3dTextureData {
    /// Index into [`Model3dPassParams::images`].
    pub image_index: usize,
    pub sampler: Model3dSamplerSpec,
}

/// Raw interleaved vertex & index bytes for one baked primitive.
pub struct Model3dMeshPrimitiveData<'a> {
    pub vertex_bytes: &'a [u8],
    pub index_bytes: &'a [u8],
    pub index_count: u32,
}

/// One primitive submission within a `<model3d>` render pass.
pub struct Model3dPassDraw<'a> {
    pub primitive_index: usize,
    pub ubo_bytes: &'a [u8; MODEL3D_UBO_BYTE_SIZE],
    pub alpha_blend: bool,
    pub double_sided: bool,
    /// `true` when the draw's node transform has negative determinant (mirrors
    /// triangle winding, requiring clockwise front-face culling).
    pub mirrored: bool,
    /// Positive view-space Z depth (`-view_z`; larger = farther from camera),
    /// used to sort alpha-blended draws back-to-front.
    pub sort_depth: f32,
    /// Optional per-frame dynamic vertex override (e.g. skinned mesh deformation).
    pub dynamic_vertex_bytes: Option<&'a [u8]>,
    /// Optional index into [`Model3dPassParams::textures`] for `baseColorTexture`.
    pub base_color_texture: Option<usize>,
    /// Optional index into [`Model3dPassParams::textures`] for `metallicRoughnessTexture`.
    pub metallic_roughness_texture: Option<usize>,
    /// Optional index into [`Model3dPassParams::textures`] for `emissiveTexture`.
    pub emissive_texture: Option<usize>,
    /// Optional index into [`Model3dPassParams::textures`] for `normalTexture`.
    pub normal_texture: Option<usize>,
    /// Optional index into [`Model3dPassParams::textures`] for `occlusionTexture`.
    pub occlusion_texture: Option<usize>,
}

/// Inputs for executing one `<model3d>` PBR pass on ORE.
pub struct Model3dPassParams<'a> {
    pub asset_id: u32,
    pub pbr_shader_rstb: &'a [u8],
    pub primitives: &'a [Model3dMeshPrimitiveData<'a>],
    /// Deduplicated straight-alpha RGBA8 images indexed by `Model3dTextureData::image_index`.
    pub images: &'a [Model3dImageData<'a>],
    pub textures: &'a [Model3dTextureData],
    pub draws: &'a [Model3dPassDraw<'a>],
    pub width: u32,
    pub height: u32,
}

pub(crate) struct UploadedPrimitive {
    pub(crate) vertex_buffer: AnyResourceHandle,
    pub(crate) index_buffer: AnyResourceHandle,
    pub(crate) index_count: u32,
}

pub(crate) struct UploadedModelImage {
    pub(crate) _texture: AnyResourceHandle,
    pub(crate) view: AnyResourceHandle,
}

pub(crate) struct UploadedModelTexture {
    pub(crate) image_index: usize,
    pub(crate) sampler: AnyResourceHandle,
}

/// Hard byte cap for multi-asset retention in the shared static glTF GPU asset
/// cache across `<model3d>` and `<scene3d>` (128 MiB: accommodates common
/// multi-texture models such as 4x2048x2048 RGBA8 with full mip chains ~85.3 MiB
/// while bounding multi-asset working sets).
pub const MAX_SHARED_MODEL3D_GPU_CACHE_BYTES: u64 = 128 * 1024 * 1024;

/// Single-asset ceiling strictly above the worst-case output accepted by
/// `nuxie_model3d::try_bake_model` (`MAX_BAKED_VERTICES * 56` + `MAX_BAKED_INDICES * 4`
/// + `< 2 * MAX_DECODED_TEXTURE_BYTES` with mipmaps ≈ 258 MiB). Guarantees any
/// admitted model stays renderable on its own after evicting other cached assets.
pub const MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES: u64 = 288 * 1024 * 1024;

#[inline]
pub(crate) fn shared_model3d_cache_limit(single_asset: bool) -> u64 {
    if single_asset {
        MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES
    } else {
        MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
    }
}

pub(crate) fn estimate_model_asset_gpu_bytes(
    primitives: &[Model3dMeshPrimitiveData<'_>],
    images: &[Model3dImageData<'_>],
) -> u64 {
    let mut total = 0u64;
    for prim in primitives {
        if prim.vertex_bytes.is_empty() || prim.index_bytes.is_empty() || prim.index_count == 0 {
            continue;
        }
        total = total
            .saturating_add(prim.vertex_bytes.len() as u64)
            .saturating_add(prim.index_bytes.len() as u64);
    }
    for img in images {
        let valid_pixels = img.width > 0
            && img.height > 0
            && (img.width as usize)
                .checked_mul(img.height as usize)
                .and_then(|n| n.checked_mul(4))
                .is_some_and(|expected| img.rgba_pixels.len() == expected);
        if !valid_pixels {
            continue;
        }
        let mut mw = img.width;
        let mut mh = img.height;
        let mips = mip_level_count(mw, mh);
        for _ in 0..mips {
            total = total.saturating_add((mw as u64).saturating_mul(mh as u64).saturating_mul(4));
            mw = (mw / 2).max(1);
            mh = (mh / 2).max(1);
        }
    }
    total
}

pub(crate) struct UploadedModelAsset {
    pub(crate) primitives: Vec<Option<UploadedPrimitive>>,
    pub(crate) images: Vec<Option<UploadedModelImage>>,
    pub(crate) textures: Vec<Option<UploadedModelTexture>>,
    pub(crate) gpu_bytes: u64,
}

struct CompiledPbrPipelines {
    _shader: ExactGpuCanvasShaderOccurrence,
    group0_layout: AnyResourceHandle,
    opaque_ccw: AnyResourceHandle,
    opaque_cw: AnyResourceHandle,
    opaque_double_sided_ccw: AnyResourceHandle,
    opaque_double_sided_cw: AnyResourceHandle,
    blend_ccw: AnyResourceHandle,
    blend_cw: AnyResourceHandle,
    blend_double_sided_ccw: AnyResourceHandle,
    blend_double_sided_cw: AnyResourceHandle,
}

impl CompiledPbrPipelines {
    fn pipeline_for(
        &self,
        alpha_blend: bool,
        double_sided: bool,
        mirrored: bool,
    ) -> &AnyResourceHandle {
        match (alpha_blend, double_sided, mirrored) {
            (false, true, false) => &self.opaque_double_sided_ccw,
            (false, true, true) => &self.opaque_double_sided_cw,
            (false, false, false) => &self.opaque_ccw,
            (false, false, true) => &self.opaque_cw,
            (true, true, false) => &self.blend_double_sided_ccw,
            (true, true, true) => &self.blend_double_sided_cw,
            (true, false, false) => &self.blend_ccw,
            (true, false, true) => &self.blend_cw,
        }
    }
}

/// Returns the ORE device's confirmed maximum MSAA sample count, falling back
/// to `1` while a deferred context has not yet been bound to a device
/// (`!ctx.featuresKnown()`).
pub(crate) fn ore_confirmed_max_samples(ctx: &dyn ContextApi) -> u32 {
    // Only Apple Metal (`msl`) and WebGPU (`wgsl`) guarantee 4x MSAA support on both
    // `canvasTargetFormat()` and `depth32float` whenever `featuresKnown()` reports
    // `maxSamples >= 4`. Keep Vulkan/WebGL2 at 1x until format-specific queries exist.
    if ctx.featuresKnown()
        && matches!(ctx.shaderTarget(), ShaderTarget::msl | ShaderTarget::wgsl)
    {
        ctx.features().maxSamples.max(1)
    } else {
        1
    }
}

/// Default hardware MSAA sample count for `<model3d>` and `<scene3d>` passes.
pub const MODEL3D_MSAA_SAMPLES: u32 = 4;
/// Pixel area threshold above which `<model3d>` falls back to 1x to bound GPU memory.
const MODEL3D_MSAA_MAX_PIXELS: u64 = 2_097_152;

pub(crate) struct RetainedDepthTarget {
    pub(crate) _texture: AnyResourceHandle,
    pub(crate) view: AnyResourceHandle,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) sample_count: u32,
}

pub(crate) struct RetainedMsaaColorTarget {
    pub(crate) _texture: AnyResourceHandle,
    pub(crate) view: AnyResourceHandle,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) format: TextureFormat,
    pub(crate) sample_count: u32,
}

/// Per-`<model3d>` instance retained GPU targets (color canvas, optional MSAA
/// color target, depth buffer, and per-draw UBO ring so deferred recorded passes
/// never alias uniform data).
#[derive(Default)]
pub struct Model3dSurfaceState {
    color: Option<RetainedTarget>,
    msaa_color: Option<RetainedMsaaColorTarget>,
    depth: Option<RetainedDepthTarget>,
    draw_ubos: Vec<AnyResourceHandle>,
    dynamic_vbs: Vec<Option<(AnyResourceHandle, u32)>>,
}

impl Model3dSurfaceState {
    pub fn current_canvas(&self) -> Option<&RenderCanvasHandle> {
        self.color.as_ref().map(|t| &t.canvas)
    }
}

/// Shared uploaded glTF GPU resource cache (`asset_id -> UploadedModelAsset`)
/// shared between [`Model3dGpuCache`] and [`crate::Scene3dGpuCache`] within a scene
/// so rendering the same `.glb` through both `<model3d>` and `<scene3d>` reuses
/// vertex buffers, index buffers, textures, and mipmaps without duplication.
#[derive(Clone, Default)]
pub struct SharedModel3dAssetCache(
    pub(crate) Rc<RefCell<CompactU64HashMap<u32, UploadedModelAsset>>>,
);

impl SharedModel3dAssetCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }
}

/// Shared ORE PBR pipeline and uploaded mesh/texture cache for all `<model3d>`
/// instances owned by a scene.
#[derive(Default)]
pub struct Model3dGpuCache {
    pipelines: CompactU64HashMap<u32, CompiledPbrPipelines>,
    uploaded_assets: SharedModel3dAssetCache,
    fallback_white_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
    fallback_normal_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
    fallback_sampler: Option<AnyResourceHandle>,
}

impl Model3dGpuCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn new_with_shared_assets(uploaded_assets: SharedModel3dAssetCache) -> Self {
        Self {
            uploaded_assets,
            ..Self::default()
        }
    }

    pub fn shared_assets(&self) -> SharedModel3dAssetCache {
        self.uploaded_assets.clone()
    }

    pub fn invalidate_asset(&mut self, asset_id: u32) {
        self.uploaded_assets.0.borrow_mut().remove(&asset_id);
    }

    pub fn clear(&mut self) {
        self.pipelines.clear();
        self.uploaded_assets.0.borrow_mut().clear();
        self.fallback_white_tex = None;
        self.fallback_normal_tex = None;
        self.fallback_sampler = None;
    }

    /// Renders one `<model3d>` PBR pass into `state.color` with a `depth32float`
    /// depth buffer. Returns `Ok(Some(canvas))` on live ORE factories, or
    /// `Ok(None)` cleanly on headless/recording factories (`factory.ore().is_none()`).
    pub fn execute_pass(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut Model3dSurfaceState,
        params: &Model3dPassParams<'_>,
    ) -> Result<Option<RenderCanvasHandle>, String> {
        if params.width == 0 || params.height == 0 || params.draws.is_empty() {
            return Ok(None);
        }
        let Some(ore) = factory.ore() else {
            return Ok(None);
        };
        let (profile, target_format, max_samples) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
                ore_confirmed_max_samples(&*ctx),
            )
        };

        let sample_count = if max_samples >= MODEL3D_MSAA_SAMPLES
            && u64::from(params.width).saturating_mul(u64::from(params.height))
                <= MODEL3D_MSAA_MAX_PIXELS
        {
            MODEL3D_MSAA_SAMPLES
        } else {
            1
        };

        if !self.pipelines.contains_key(&sample_count) {
            let compiled = compile_pbr_pipelines(
                &ore,
                params.pbr_shader_rstb,
                profile,
                target_format,
                sample_count,
            )?;
            self.pipelines.insert(sample_count, compiled);
        }

        ensure_retained_target(factory, &ore, &mut state.color, params.width, params.height)?;

        let Some(pipelines) = self.pipelines.get(&sample_count) else {
            return Ok(None);
        };

        // Upload mesh buffers and deduplicated straight-alpha RGBA8 glTF images
        // (with mipmap chains) for `asset_id` once and reuse across all frames
        // and across `<model3d>` + `<scene3d>` renderers sharing this cache.
        {
            let mut assets_map = self.uploaded_assets.0.borrow_mut();
            let (existing_prims, existing_imgs, existing_texs) = assets_map
                .get(&params.asset_id)
                .map_or((0, 0, 0), |existing| {
                    (
                        existing.primitives.len(),
                        existing.images.len(),
                        existing.textures.len(),
                    )
                });
            let needs_full = !assets_map.contains_key(&params.asset_id);
            let needs_tail = !needs_full
                && (existing_prims < params.primitives.len()
                    || existing_imgs < params.images.len()
                    || existing_texs < params.textures.len());
            if needs_full || needs_tail {
                let total_asset_bytes =
                    estimate_model_asset_gpu_bytes(params.primitives, params.images);
                let single_limit = shared_model3d_cache_limit(true);
                if total_asset_bytes > single_limit {
                    return Err(format!(
                        "model3d static GPU cache budget exceeded ({total_asset_bytes} > {single_limit} bytes)"
                    ));
                }
                let existing_bytes = assets_map
                    .get(&params.asset_id)
                    .map_or(0u64, |a| a.gpu_bytes);
                let delta_bytes = total_asset_bytes.saturating_sub(existing_bytes);
                let mut cache_bytes: u64 = assets_map.values().map(|a| a.gpu_bytes).sum();
                if cache_bytes.saturating_add(delta_bytes) > MAX_SHARED_MODEL3D_GPU_CACHE_BYTES {
                    let evict_ids: Vec<u32> = assets_map
                        .keys()
                        .filter(|&k| k != params.asset_id)
                        .collect();
                    for k in evict_ids {
                        if cache_bytes.saturating_add(delta_bytes)
                            <= MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                        {
                            break;
                        }
                        if let Some(removed) = assets_map.remove(&k) {
                            cache_bytes = cache_bytes.saturating_sub(removed.gpu_bytes);
                        }
                    }
                    if cache_bytes.saturating_add(delta_bytes) > single_limit {
                        return Err(format!(
                            "model3d static GPU cache budget exceeded ({} > {single_limit} bytes)",
                            cache_bytes.saturating_add(delta_bytes)
                        ));
                    }
                }
                // Stage all fallible allocations BEFORE inserting/extending `assets_map`
                // so a mid-upload GPU allocation failure never publishes a partial asset.
                let mut ctx = ore.borrow_mut();
                let mut new_primitives =
                    Vec::with_capacity(params.primitives.len().saturating_sub(existing_prims));
                for prim in params.primitives.iter().skip(existing_prims) {
                    if prim.vertex_bytes.is_empty()
                        || prim.index_bytes.is_empty()
                        || prim.index_count == 0
                    {
                        new_primitives.push(None);
                        continue;
                    }
                    ctx.clearLastError();
                    let vb = ctx
                        .makeBuffer(&BufferDesc {
                            usage: BufferUsage::vertex,
                            size: prim.vertex_bytes.len() as u32,
                            data: Some(prim.vertex_bytes),
                            immutable: true,
                            label: Some("nux.model3d.vb"),
                        })
                        .ok_or_else(|| {
                            format!("model3d vertex buffer failed: {}", ctx.lastError())
                        })?;
                    ctx.clearLastError();
                    let ib = ctx
                        .makeBuffer(&BufferDesc {
                            usage: BufferUsage::index,
                            size: prim.index_bytes.len() as u32,
                            data: Some(prim.index_bytes),
                            immutable: true,
                            label: Some("nux.model3d.ib"),
                        })
                        .ok_or_else(|| {
                            format!("model3d index buffer failed: {}", ctx.lastError())
                        })?;
                    new_primitives.push(Some(UploadedPrimitive {
                        vertex_buffer: vb,
                        index_buffer: ib,
                        index_count: prim.index_count,
                    }));
                }
                let mut new_images =
                    Vec::with_capacity(params.images.len().saturating_sub(existing_imgs));
                for img in params.images.iter().skip(existing_imgs) {
                    let valid_pixels = img.width > 0
                        && img.height > 0
                        && (img.width as usize)
                            .checked_mul(img.height as usize)
                            .and_then(|n| n.checked_mul(4))
                            .is_some_and(|expected| img.rgba_pixels.len() == expected);
                    let uploaded_img = if !valid_pixels {
                        None
                    } else {
                        // Propagate transient GPU upload failures so the shared asset
                        // cache does not permanently retain missing textures.
                        Some(upload_rgba_texture_with_mipmaps(&mut *ctx, *img)?)
                    };
                    new_images.push(uploaded_img);
                }
                let mut new_textures =
                    Vec::with_capacity(params.textures.len().saturating_sub(existing_texs));
                let existing_entry = assets_map.get(&params.asset_id);
                for tex in params.textures.iter().skip(existing_texs) {
                    let has_img = if tex.image_index < existing_imgs {
                        existing_entry
                            .and_then(|e| e.images.get(tex.image_index))
                            .is_some_and(Option::is_some)
                    } else {
                        new_images
                            .get(tex.image_index - existing_imgs)
                            .is_some_and(Option::is_some)
                    };
                    let uploaded_tex = if has_img {
                        Some(UploadedModelTexture {
                            image_index: tex.image_index,
                            sampler: make_model3d_sampler(&mut *ctx, tex.sampler)?,
                        })
                    } else {
                        None
                    };
                    new_textures.push(uploaded_tex);
                }
                if needs_full {
                    assets_map.insert(
                        params.asset_id,
                        UploadedModelAsset {
                            primitives: new_primitives,
                            images: new_images,
                            textures: new_textures,
                            gpu_bytes: total_asset_bytes,
                        },
                    );
                } else if let Some(entry) = assets_map.get_mut(&params.asset_id) {
                    entry.primitives.extend(new_primitives);
                    entry.images.extend(new_images);
                    entry.textures.extend(new_textures);
                    entry.gpu_bytes = total_asset_bytes;
                }
            }
        }

        let assets_guard = self.uploaded_assets.0.borrow();
        let Some(uploaded_asset) = assets_guard.get(&params.asset_id) else {
            return Ok(None);
        };
        let uploaded = &uploaded_asset.primitives;
        if !uploaded.iter().any(Option::is_some) {
            return Ok(None);
        }

        // Order draws: opaque/masked first, then alpha-blended sorted back-to-front
        // (descending view-space Z depth = farther from camera drawn first).
        let ordered_indices = sort_pass_draw_indices(params.draws);
        // Deduplicate GPU dynamic vertex buffer uploads across draws that share
        // the same deformed vertex byte slice `(ptr, len)` (e.g. instanced
        // morph-animated or skinned meshes with identical poses).
        let (unique_dyn_streams, draw_dyn_vb_slots) =
            dedup_dynamic_vertex_slots(params.draws, &ordered_indices);

        let bind_groups: Vec<AnyResourceHandle> = {
            let mut ctx = ore.borrow_mut();
            ensure_depth_target_msaa(
                &mut *ctx,
                &mut state.depth,
                params.width,
                params.height,
                sample_count,
            )?;
            if sample_count > 1 {
                ensure_msaa_color_target(
                    &mut *ctx,
                    &mut state.msaa_color,
                    params.width,
                    params.height,
                    target_format,
                    sample_count,
                    "nux.model3d.msaa_color",
                )?;
            } else {
                state.msaa_color = None;
            }
            if self.fallback_white_tex.is_none() {
                self.fallback_white_tex = Some(make_solid_1x1_texture(
                    &mut *ctx,
                    [255, 255, 255, 255],
                    "nux.model3d.fallback_white",
                )?);
            }
            if self.fallback_normal_tex.is_none() {
                self.fallback_normal_tex = Some(make_solid_1x1_texture(
                    &mut *ctx,
                    [128, 128, 255, 255],
                    "nux.model3d.fallback_normal",
                )?);
            }
            if self.fallback_sampler.is_none() {
                self.fallback_sampler = Some(make_model3d_sampler(
                    &mut *ctx,
                    Model3dSamplerSpec {
                        mipmap_filter: None,
                        ..Model3dSamplerSpec::default()
                    },
                )?);
            }
            let Some((_, fallback_white_view)) = self.fallback_white_tex.as_ref() else {
                return Ok(None);
            };
            let Some((_, fallback_normal_view)) = self.fallback_normal_tex.as_ref() else {
                return Ok(None);
            };
            let Some(fallback_sampler) = self.fallback_sampler.as_ref() else {
                return Ok(None);
            };
            let asset_images = &uploaded_asset.images;
            let asset_textures = &uploaded_asset.textures;

            while state.draw_ubos.len() < ordered_indices.len() {
                ctx.clearLastError();
                let zero = [0u8; MODEL3D_UBO_BYTE_SIZE];
                let buf = ctx
                    .makeBuffer(&BufferDesc {
                        usage: BufferUsage::uniform,
                        size: MODEL3D_UBO_BYTE_SIZE as u32,
                        data: Some(&zero),
                        immutable: false,
                        label: Some("nux.model3d.globals"),
                    })
                    .ok_or_else(|| format!("model3d UBO failed: {}", ctx.lastError()))?;
                state.draw_ubos.push(buf);
            }
            if state.dynamic_vbs.len() < unique_dyn_streams.len() {
                state
                    .dynamic_vbs
                    .resize_with(unique_dyn_streams.len(), || None);
            }
            for (vb_slot, dyn_bytes) in unique_dyn_streams.iter().enumerate() {
                let byte_len = dyn_bytes.len() as u32;
                let needs_alloc = state.dynamic_vbs[vb_slot]
                    .as_ref()
                    .is_none_or(|(_, cap)| *cap < byte_len);
                if needs_alloc {
                    ctx.clearLastError();
                    let vb = ctx
                        .makeBuffer(&BufferDesc {
                            usage: BufferUsage::vertex,
                            size: byte_len,
                            data: Some(dyn_bytes),
                            immutable: false,
                            label: Some("nux.model3d.dyn_vb"),
                        })
                        .ok_or_else(|| {
                            format!("model3d dynamic vertex buffer failed: {}", ctx.lastError())
                        })?;
                    state.dynamic_vbs[vb_slot] = Some((vb, byte_len));
                } else if let Some((vb, _)) = &state.dynamic_vbs[vb_slot] {
                    let _ = vb.update(dyn_bytes, byte_len, 0);
                }
            }

            let mut groups = Vec::with_capacity(ordered_indices.len());
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                let draw = &params.draws[draw_idx];

                let ubo = &state.draw_ubos[slot_idx];
                let _ = ubo.update(draw.ubo_bytes, MODEL3D_UBO_BYTE_SIZE as u32, 0);
                let ubos = [UBOEntry {
                    slot: 0,
                    buffer: Some(ubo),
                    offset: 0,
                    size: 0,
                }];
                let resolve_tex = |idx: Option<usize>, use_normal_fallback: bool| {
                    if let Some(t) = idx
                        .and_then(|i| asset_textures.get(i))
                        .and_then(|o| o.as_ref())
                        && let Some(img) = asset_images.get(t.image_index).and_then(|o| o.as_ref())
                    {
                        (&img.view, &t.sampler)
                    } else {
                        let fallback_view = if use_normal_fallback {
                            fallback_normal_view
                        } else {
                            fallback_white_view
                        };
                        (fallback_view, fallback_sampler)
                    }
                };
                let (base_view, base_samp) = resolve_tex(draw.base_color_texture, false);
                let (mr_view, mr_samp) = resolve_tex(draw.metallic_roughness_texture, false);
                let (em_view, em_samp) = resolve_tex(draw.emissive_texture, false);
                let (normal_view, normal_samp) = resolve_tex(draw.normal_texture, true);
                let (occ_view, occ_samp) = resolve_tex(draw.occlusion_texture, false);
                let tex_entries = [
                    TexEntry {
                        slot: 1,
                        view: Some(base_view),
                    },
                    TexEntry {
                        slot: 2,
                        view: Some(mr_view),
                    },
                    TexEntry {
                        slot: 3,
                        view: Some(em_view),
                    },
                    TexEntry {
                        slot: 4,
                        view: Some(normal_view),
                    },
                    TexEntry {
                        slot: 5,
                        view: Some(occ_view),
                    },
                ];
                let samp_entries = [
                    SampEntry {
                        slot: 6,
                        sampler: Some(base_samp),
                    },
                    SampEntry {
                        slot: 7,
                        sampler: Some(mr_samp),
                    },
                    SampEntry {
                        slot: 8,
                        sampler: Some(em_samp),
                    },
                    SampEntry {
                        slot: 9,
                        sampler: Some(normal_samp),
                    },
                    SampEntry {
                        slot: 10,
                        sampler: Some(occ_samp),
                    },
                ];
                ctx.clearLastError();
                let bg = ctx
                    .makeBindGroup(&BindGroupDesc {
                        layout: Some(&pipelines.group0_layout),
                        ubos: &ubos,
                        uboCount: 1,
                        textures: &tex_entries,
                        textureCount: tex_entries.len() as u32,
                        samplers: &samp_entries,
                        samplerCount: samp_entries.len() as u32,
                        label: Some("nux.model3d.bg0"),
                    })
                    .ok_or_else(|| format!("model3d bind group failed: {}", ctx.lastError()))?;
                groups.push(bg);
            }
            groups
        };

        let (Some(color_target), Some(depth_target)) = (state.color.as_ref(), state.depth.as_ref())
        else {
            return Ok(None);
        };

        let mut pass_desc = RenderPassDesc {
            colorCount: 1,
            depthStencil: DepthStencilAttachment {
                view: Some(&depth_target.view),
                depthLoadOp: LoadOp::clear,
                depthStoreOp: StoreOp::discard,
                depthClearValue: 1.0,
                stencilLoadOp: LoadOp::clear,
                stencilStoreOp: StoreOp::discard,
                stencilClearValue: 0,
            },
            label: Some(MODEL3D_LABEL),
            ..RenderPassDesc::default()
        };
        let msaa_view = state.msaa_color.as_ref().map(|m| &m.view);
        pass_desc.colorAttachments[0] = ColorAttachment {
            view: Some(msaa_view.unwrap_or(&color_target.view)),
            resolveTarget: msaa_view.map(|_| &color_target.view),
            loadOp: LoadOp::clear,
            storeOp: if msaa_view.is_some() {
                StoreOp::discard
            } else {
                StoreOp::store
            },
            clearColor: ClearColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            },
        };

        if let Some(mut pass) = beginRecordedRenderPass(ore.clone(), &pass_desc) {
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                let draw = &params.draws[draw_idx];
                let Some(Some(mesh)) = uploaded.get(draw.primitive_index) else {
                    continue;
                };
                let vb = if let Some(vb_slot) = draw_dyn_vb_slots.get(slot_idx).copied().flatten()
                    && let Some((dyn_vb, _)) =
                        state.dynamic_vbs.get(vb_slot).and_then(|s| s.as_ref())
                {
                    dyn_vb
                } else {
                    &mesh.vertex_buffer
                };
                let pipeline =
                    pipelines.pipeline_for(draw.alpha_blend, draw.double_sided, draw.mirrored);
                pass.setPipeline(Some(pipeline));
                pass.setBindGroup(0, Some(&bind_groups[slot_idx]), None, 0);
                pass.setVertexBuffer(0, Some(vb), 0);
                pass.setIndexBuffer(Some(&mesh.index_buffer), IndexFormat::uint32, 0);
                pass.drawIndexed(mesh.index_count, 1, 0, 0, 0);
            }
            pass.finish();
        }

        let canvas = state.color.as_ref().map(|t| t.canvas.clone());
        factory.scrub_state_after_ore();
        Ok(canvas)
    }
}

/// Decodes the built-in `model3d_pbr.rstb` artifact. Native Metal/Vulkan
/// provenance is granted ONLY when `rstb_bytes` matches the exact embedded
/// `BUILTIN_MODEL3D_PBR_SHA256` digest.
pub fn decode_builtin_pbr_artifact(
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
) -> Result<GpuCanvasShaderArtifact, String> {
    let digest: [u8; 32] = Sha256::digest(rstb_bytes).into();
    let provenance = if digest == BUILTIN_MODEL3D_PBR_SHA256
        || digest == BUILTIN_MODEL3D_PBR_APPLE_METAL_SHA256
        || digest == BUILTIN_MODEL3D_PBR_ANDROID_VULKAN_SHA256
    {
        Some(GpuCanvasShaderProvenance {
            artifact_size: rstb_bytes.len() as u64,
            artifact_sha256: digest,
        })
    } else {
        None
    };
    decode_hook_artifact(MODEL3D_SHADER_ASSET_ID, rstb_bytes, provenance, profile)
}

fn map_wrap_mode(mode: Model3dAddressMode) -> WrapMode {
    match mode {
        Model3dAddressMode::Repeat => WrapMode::repeat,
        Model3dAddressMode::ClampToEdge => WrapMode::clampToEdge,
        Model3dAddressMode::MirroredRepeat => WrapMode::mirrorRepeat,
    }
}

fn map_filter_mode(mode: Model3dFilterMode) -> Filter {
    match mode {
        Model3dFilterMode::Nearest => Filter::nearest,
        Model3dFilterMode::Linear => Filter::linear,
    }
}

fn sampler_desc_for_spec(spec: Model3dSamplerSpec) -> SamplerDesc<'static> {
    let (mipmap_filter, max_lod) = match spec.mipmap_filter {
        Some(filter) => (map_filter_mode(filter), 32.0),
        None => (Filter::nearest, 0.0),
    };
    SamplerDesc {
        minFilter: map_filter_mode(spec.min_filter),
        magFilter: map_filter_mode(spec.mag_filter),
        mipmapFilter: mipmap_filter,
        wrapU: map_wrap_mode(spec.wrap_u),
        wrapV: map_wrap_mode(spec.wrap_v),
        maxLod: max_lod,
        ..SamplerDesc::default()
    }
}

pub(crate) fn make_model3d_sampler(
    ctx: &mut dyn ContextApi,
    spec: Model3dSamplerSpec,
) -> Result<AnyResourceHandle, String> {
    ctx.clearLastError();
    let desc = sampler_desc_for_spec(spec);
    ctx.makeSampler(&desc)
        .ok_or_else(|| format!("model3d sampler failed: {}", ctx.lastError()))
}

fn sort_pass_draw_indices(draws: &[Model3dPassDraw<'_>]) -> Vec<usize> {
    let mut ordered: Vec<usize> = (0..draws.len()).collect();
    ordered.sort_by(|&a, &b| {
        let da = &draws[a];
        let db = &draws[b];
        match da.alpha_blend.cmp(&db.alpha_blend) {
            Ordering::Equal if da.alpha_blend => db.sort_depth.total_cmp(&da.sort_depth),
            other => other,
        }
    });
    ordered
}

/// Deduplicates dynamic vertex streams across ordered draws sharing the exact
/// same deformed slice `(ptr, len)` so instanced poses upload and allocate one
/// GPU vertex buffer per unique deformed stream rather than one per draw.
fn dedup_dynamic_vertex_slots<'a>(
    draws: &[Model3dPassDraw<'a>],
    ordered_indices: &[usize],
) -> (Vec<&'a [u8]>, Vec<Option<usize>>) {
    let mut unique_streams: Vec<&'a [u8]> = Vec::new();
    let mut key_to_slot: HashMap<(usize, usize), usize> = HashMap::new();
    let mut draw_slots: Vec<Option<usize>> = Vec::with_capacity(ordered_indices.len());
    for &draw_idx in ordered_indices {
        let slot = if let Some(dyn_bytes) = draws[draw_idx].dynamic_vertex_bytes
            && !dyn_bytes.is_empty()
        {
            let key = (dyn_bytes.as_ptr() as usize, dyn_bytes.len());
            let vb_slot = *key_to_slot.entry(key).or_insert_with(|| {
                let next = unique_streams.len();
                unique_streams.push(dyn_bytes);
                next
            });
            Some(vb_slot)
        } else {
            None
        };
        draw_slots.push(slot);
    }
    (unique_streams, draw_slots)
}

fn mip_level_count(width: u32, height: u32) -> u32 {
    let max_dim = width.max(height);
    if max_dim <= 1 { 1 } else { max_dim.ilog2() + 1 }
}

fn downsample_rgba_2x(src: &[u8], width: u32, height: u32) -> (u32, u32, Vec<u8>) {
    let nw = (width / 2).max(1);
    let nh = (height / 2).max(1);
    let mut dst = vec![0u8; (nw as usize) * (nh as usize) * 4];
    for y in 0..nh {
        let sy_start = y * 2;
        let sy_end = if y + 1 == nh { height } else { (y + 1) * 2 };
        for x in 0..nw {
            let sx_start = x * 2;
            let sx_end = if x + 1 == nw { width } else { (x + 1) * 2 };
            let mut sums = [0u32; 4];
            let mut count = 0u32;
            for sy in sy_start..sy_end {
                for sx in sx_start..sx_end {
                    let i = ((sy * width + sx) * 4) as usize;
                    for c in 0..4 {
                        sums[c] += u32::from(src[i + c]);
                    }
                    count += 1;
                }
            }
            let di = ((y * nw + x) * 4) as usize;
            let half = count / 2;
            for c in 0..4 {
                dst[di + c] = ((sums[c] + half) / count) as u8;
            }
        }
    }
    (nw, nh, dst)
}

fn upload_rgba_mip(
    tex: &AnyResourceHandle,
    mip_level: u32,
    width: u32,
    height: u32,
    rgba_pixels: &[u8],
) -> Result<(), String> {
    let unpadded_row = width
        .checked_mul(4)
        .ok_or_else(|| "model3d texture row byte overflow".to_owned())?;
    let aligned_row = unpadded_row.div_ceil(ROW_ALIGNMENT) * ROW_ALIGNMENT;
    let total_bytes = (aligned_row as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| "model3d texture upload size overflow".to_owned())?;
    let mut padded = vec![0u8; total_bytes];
    for y in 0..height as usize {
        let src_start = y * (unpadded_row as usize);
        let dst_start = y * (aligned_row as usize);
        padded[dst_start..dst_start + (unpadded_row as usize)]
            .copy_from_slice(&rgba_pixels[src_start..src_start + (unpadded_row as usize)]);
    }
    tex.upload(&TextureDataDesc {
        data: Some(&padded),
        bytesPerRow: aligned_row,
        rowsPerImage: height,
        mipLevel: mip_level,
        width,
        height,
        ..TextureDataDesc::default()
    })
    .map_err(|e| format!("model3d texture mip {mip_level} upload failed: {e:?}"))
}

pub(crate) fn upload_rgba_texture_with_mipmaps(
    ctx: &mut dyn ContextApi,
    img: Model3dImageData<'_>,
) -> Result<UploadedModelImage, String> {
    let expected = (img.width as usize)
        .checked_mul(img.height as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or_else(|| "model3d texture size overflow".to_owned())?;
    if img.width == 0 || img.height == 0 || img.rgba_pixels.len() != expected {
        return Err("model3d texture pixel buffer does not match dimensions".to_owned());
    }
    let mip_count = mip_level_count(img.width, img.height);
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width: img.width,
            height: img.height,
            format: TextureFormat::rgba8unorm,
            numMipmaps: mip_count,
            label: Some("nux.model3d.texture"),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("model3d texture create failed: {}", ctx.lastError()))?;

    upload_rgba_mip(&tex, 0, img.width, img.height, img.rgba_pixels)?;
    let mut cur_w = img.width;
    let mut cur_h = img.height;
    let mut cur_pixels: Vec<u8> = Vec::new();
    for level in 1..mip_count {
        let src: &[u8] = if level == 1 {
            img.rgba_pixels
        } else {
            &cur_pixels
        };
        let (nw, nh, next_pixels) = downsample_rgba_2x(src, cur_w, cur_h);
        upload_rgba_mip(&tex, level, nw, nh, &next_pixels)?;
        cur_w = nw;
        cur_h = nh;
        cur_pixels = next_pixels;
    }

    ctx.clearLastError();
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            mipCount: mip_count,
            ..TextureViewDesc::default()
        })
        .ok_or_else(|| format!("model3d texture view failed: {}", ctx.lastError()))?;
    Ok(UploadedModelImage {
        _texture: tex,
        view,
    })
}

pub(crate) fn make_solid_1x1_texture(
    ctx: &mut dyn ContextApi,
    rgba: [u8; 4],
    label: &str,
) -> Result<(AnyResourceHandle, AnyResourceHandle), String> {
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width: 1,
            height: 1,
            format: TextureFormat::rgba8unorm,
            numMipmaps: 1,
            label: Some(label),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("model3d fallback texture failed: {}", ctx.lastError()))?;
    let mut padded = vec![0u8; ROW_ALIGNMENT as usize];
    padded[0..4].copy_from_slice(&rgba);
    tex.upload(&TextureDataDesc {
        data: Some(&padded),
        bytesPerRow: ROW_ALIGNMENT,
        rowsPerImage: 1,
        mipLevel: 0,
        width: 1,
        height: 1,
        ..TextureDataDesc::default()
    })
    .map_err(|e| format!("model3d fallback texture upload failed: {e:?}"))?;
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            mipCount: 1,
            ..TextureViewDesc::default()
        })
        .ok_or_else(|| format!("model3d fallback texture view failed: {}", ctx.lastError()))?;
    Ok((tex, view))
}

pub(crate) fn ensure_depth_target(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<RetainedDepthTarget>,
    width: u32,
    height: u32,
) -> Result<(), String> {
    ensure_depth_target_msaa(ctx, slot, width, height, 1)
}

pub(crate) fn ensure_depth_target_msaa(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<RetainedDepthTarget>,
    width: u32,
    height: u32,
    sample_count: u32,
) -> Result<(), String> {
    let samples = sample_count.max(1);
    if slot
        .as_ref()
        .is_some_and(|d| d.width == width && d.height == height && d.sample_count == samples)
    {
        return Ok(());
    }
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width,
            height,
            depthOrArrayLayers: 1,
            format: TextureFormat::depth32float,
            renderTarget: true,
            numMipmaps: 1,
            sampleCount: samples,
            label: Some("nux.model3d.depth"),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("model3d depth texture failed: {}", ctx.lastError()))?;
    ctx.clearLastError();
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            dimension: TextureViewDimension::texture2D,
            aspect: TextureAspect::depthOnly,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
        })
        .ok_or_else(|| format!("model3d depth view failed: {}", ctx.lastError()))?;
    *slot = Some(RetainedDepthTarget {
        _texture: tex,
        view,
        width,
        height,
        sample_count: samples,
    });
    Ok(())
}

pub(crate) fn ensure_msaa_color_target(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<RetainedMsaaColorTarget>,
    width: u32,
    height: u32,
    format: TextureFormat,
    sample_count: u32,
    label: &str,
) -> Result<(), String> {
    let samples = sample_count.max(2);
    if slot.as_ref().is_some_and(|t| {
        t.width == width && t.height == height && t.format == format && t.sample_count == samples
    }) {
        return Ok(());
    }
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width,
            height,
            depthOrArrayLayers: 1,
            format,
            renderTarget: true,
            numMipmaps: 1,
            sampleCount: samples,
            label: Some(label),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("{label} texture failed: {}", ctx.lastError()))?;
    ctx.clearLastError();
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            dimension: TextureViewDimension::texture2D,
            aspect: TextureAspect::all,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
        })
        .ok_or_else(|| format!("{label} view failed: {}", ctx.lastError()))?;
    *slot = Some(RetainedMsaaColorTarget {
        _texture: tex,
        view,
        width,
        height,
        format,
        sample_count: samples,
    });
    Ok(())
}

fn compile_pbr_pipelines(
    ore: &OreContextHandle,
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
    format: TextureFormat,
    sample_count: u32,
) -> Result<CompiledPbrPipelines, String> {
    let artifact = decode_builtin_pbr_artifact(rstb_bytes, profile)?;
    let shader = {
        let mut ctx = ore.borrow_mut();
        ExactGpuCanvasShaderOccurrence::compile(&mut *ctx, profile, &artifact, Rc::new(()))
            .map_err(|e| format!("model3d PBR shader compile failed: {e}"))?
    };

    let pick_entry = |stage: GpuCanvasShaderStage,
                      canonical: &str|
     -> Result<(AnyResourceHandle, String), String> {
        let entry = shader
            .entries()
            .iter()
            .find(|e| e.stage == stage && e.logical_entry_point == canonical)
            .or_else(|| shader.entries().iter().find(|e| e.stage == stage))
            .ok_or_else(|| format!("model3d PBR shader missing {stage:?} entry point"))?;
        let sel = GpuCanvasShaderEntrySelection {
            logical_entry_point: entry.logical_entry_point.clone(),
            physical_entry_point: entry.physical_entry_point.clone(),
        };
        let (module, resolved) = shader
            .module_for(stage, Some(&sel))
            .map_err(|e| format!("model3d PBR entry lookup failed: {e}"))?;
        Ok((module.clone(), resolved.physical_entry_point.clone()))
    };

    let (vs_mod, vs_entry) = pick_entry(GpuCanvasShaderStage::Vertex, "vs_main")?;
    let (fs_mod, fs_entry) = pick_entry(GpuCanvasShaderStage::Fragment, "fs_main")?;

    let mut ctx = ore.borrow_mut();
    let binding_map = bindingMapForStages(vs_mod.shaderModuleBase(), fs_mod.shaderModuleBase());
    let group0_layout = makeBindGroupLayoutFromBindingMap(
        &mut *ctx,
        &binding_map,
        0,
        &[],
        vs_mod.shaderModuleBase(),
        fs_mod.shaderModuleBase(),
        Some(vs_entry.as_str()),
        Some(fs_entry.as_str()),
    )
    .ok_or_else(|| "model3d PBR missing Group 0 bind group layout".to_owned())?;

    let layout_refs = [Some(&group0_layout)];
    let attrs = [
        VertexAttribute {
            offset: 0,
            shaderSlot: 0,
            format: VertexFormat::float3,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 12,
            shaderSlot: 1,
            format: VertexFormat::float3,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 24,
            shaderSlot: 2,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 32,
            shaderSlot: 3,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 48,
            shaderSlot: 4,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
    ];
    let buffers = [VertexBufferLayout {
        stride: MODEL3D_VERTEX_STRIDE,
        stepMode: VertexStepMode::vertex,
        attributes: Some(&attrs),
        attributeCount: attrs.len() as u32,
    }];

    let alpha_blend_state = BlendState {
        srcColor: BlendFactor::srcAlpha,
        dstColor: BlendFactor::oneMinusSrcAlpha,
        colorOp: BlendOp::add,
        srcAlpha: BlendFactor::one,
        dstAlpha: BlendFactor::oneMinusSrcAlpha,
        alphaOp: BlendOp::add,
    };

    let mut build_variant = |alpha_blend: bool,
                             double_sided: bool,
                             winding: FaceWinding|
     -> Result<AnyResourceHandle, String> {
        let mut desc = PipelineDesc {
            vertexModule: Some(&vs_mod),
            vertexEntryPoint: Some(vs_entry.as_str()),
            fragmentModule: Some(&fs_mod),
            fragmentEntryPoint: Some(fs_entry.as_str()),
            vertexBuffers: Some(&buffers),
            vertexBufferCount: buffers.len() as u32,
            topology: PrimitiveTopology::triangleList,
            indexFormat: IndexFormat::uint32,
            cullMode: if double_sided {
                CullMode::none
            } else {
                CullMode::back
            },
            winding,
            colorCount: 1,
            depthStencil: DepthStencilState {
                format: TextureFormat::depth32float,
                depthCompare: CompareFunction::less,
                depthWriteEnabled: !alpha_blend,
                ..DepthStencilState::default()
            },
            sampleCount: sample_count.max(1),
            bindGroupLayouts: Some(&layout_refs),
            bindGroupLayoutCount: layout_refs.len() as u32,
            label: Some(MODEL3D_LABEL),
            ..PipelineDesc::default()
        };
        desc.colorTargets[0] = ColorTargetState {
            format,
            blendEnabled: alpha_blend,
            blend: alpha_blend_state,
            writeMask: ColorWriteMask::all,
        };
        let mut error = String::new();
        ctx.makePipeline(&desc, Some(&mut error))
            .ok_or_else(|| format!("model3d PBR pipeline failed: {error}"))
    };

    let opaque_ccw = build_variant(false, false, FaceWinding::counterClockwise)?;
    let opaque_cw = build_variant(false, false, FaceWinding::clockwise)?;
    let opaque_double_sided_ccw = build_variant(false, true, FaceWinding::counterClockwise)?;
    let opaque_double_sided_cw = build_variant(false, true, FaceWinding::clockwise)?;
    let blend_ccw = build_variant(true, false, FaceWinding::counterClockwise)?;
    let blend_cw = build_variant(true, false, FaceWinding::clockwise)?;
    let blend_double_sided_ccw = build_variant(true, true, FaceWinding::counterClockwise)?;
    let blend_double_sided_cw = build_variant(true, true, FaceWinding::clockwise)?;

    Ok(CompiledPbrPipelines {
        _shader: shader,
        group0_layout,
        opaque_ccw,
        opaque_cw,
        opaque_double_sided_ccw,
        opaque_double_sided_cw,
        blend_ccw,
        blend_cw,
        blend_double_sided_ccw,
        blend_double_sided_cw,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_enveloped_slice(
        full: &[u8],
        target: crate::shader_asset::RstbTargetProfile,
    ) -> Vec<u8> {
        let mut out = vec![0u8];
        out.extend_from_slice(&crate::shader_asset::slice_rstb(&full[1..], target).unwrap());
        out
    }

    #[test]
    fn embedded_pbr_rstb_decodes_on_all_four_profiles() {
        for profile in [
            GpuCanvasShaderProfile::WebGpu,
            GpuCanvasShaderProfile::WebGl2,
            GpuCanvasShaderProfile::TrustedAppleMetal,
            GpuCanvasShaderProfile::TrustedVulkanSpirV,
        ] {
            let decoded = decode_builtin_pbr_artifact(nux_model3d::RAW_MODEL3D_PBR_RSTB, profile);
            assert!(
                decoded.is_ok(),
                "full model3d_pbr.rstb failed to decode on {profile:?}: {:?}",
                decoded.err()
            );
        }
    }

    #[test]
    fn embedded_pbr_rstb_matches_target_slice_and_decodes() {
        let (expected_bytes, expected_profiles): (Vec<u8>, &[GpuCanvasShaderProfile]) =
            match nux_model3d::EMBEDDED_SHADER_PROFILE {
                "all" => (
                    nux_model3d::RAW_MODEL3D_PBR_RSTB.to_vec(),
                    &[
                        GpuCanvasShaderProfile::WebGpu,
                        GpuCanvasShaderProfile::WebGl2,
                        GpuCanvasShaderProfile::TrustedAppleMetal,
                        GpuCanvasShaderProfile::TrustedVulkanSpirV,
                    ],
                ),
                "web" => (
                    make_enveloped_slice(
                        nux_model3d::RAW_MODEL3D_PBR_RSTB,
                        crate::shader_asset::RstbTargetProfile::Web,
                    ),
                    &[
                        GpuCanvasShaderProfile::WebGpu,
                        GpuCanvasShaderProfile::WebGl2,
                    ],
                ),
                "web_wgsl" => (
                    crate::rstb_slice::slice_enveloped_rstb(
                        nux_model3d::RAW_MODEL3D_PBR_RSTB,
                        crate::rstb_slice::TargetProfile::WebWgsl,
                        "model3d_pbr.rstb",
                    ),
                    &[GpuCanvasShaderProfile::WebGpu],
                ),
                "web_glsl" => (
                    crate::rstb_slice::slice_enveloped_rstb(
                        nux_model3d::RAW_MODEL3D_PBR_RSTB,
                        crate::rstb_slice::TargetProfile::WebGlsl,
                        "model3d_pbr.rstb",
                    ),
                    &[GpuCanvasShaderProfile::WebGl2],
                ),
                "apple_metal" => (
                    make_enveloped_slice(
                        nux_model3d::RAW_MODEL3D_PBR_RSTB,
                        crate::shader_asset::RstbTargetProfile::AppleMetal,
                    ),
                    &[GpuCanvasShaderProfile::TrustedAppleMetal],
                ),
                "android_vulkan" => (
                    make_enveloped_slice(
                        nux_model3d::RAW_MODEL3D_PBR_RSTB,
                        crate::shader_asset::RstbTargetProfile::AndroidVulkan,
                    ),
                    &[GpuCanvasShaderProfile::TrustedVulkanSpirV],
                ),
                other => panic!("unexpected EMBEDDED_SHADER_PROFILE {other}"),
            };
        let embedded = nux_model3d::pbr_shader_rstb();
        assert_eq!(embedded, expected_bytes.as_slice());
        for &profile in expected_profiles {
            let decoded = decode_builtin_pbr_artifact(embedded, profile);
            assert!(
                decoded.is_ok(),
                "embedded model3d_pbr.rstb failed to decode on {profile:?}: {:?}",
                decoded.err()
            );
        }
    }

    #[test]
    fn target_sliced_pbr_rstb_preserves_provenance_and_decodes() {
        let full = nux_model3d::RAW_MODEL3D_PBR_RSTB;
        let web = make_enveloped_slice(full, crate::shader_asset::RstbTargetProfile::Web);
        assert!(decode_builtin_pbr_artifact(&web, GpuCanvasShaderProfile::WebGpu).is_ok());
        assert!(decode_builtin_pbr_artifact(&web, GpuCanvasShaderProfile::WebGl2).is_ok());
        assert!(
            decode_builtin_pbr_artifact(&web, GpuCanvasShaderProfile::TrustedAppleMetal).is_err()
        );
        let web_wgsl = crate::rstb_slice::slice_enveloped_rstb(
            full,
            crate::rstb_slice::TargetProfile::WebWgsl,
            "model3d_pbr.rstb",
        );
        assert!(decode_builtin_pbr_artifact(&web_wgsl, GpuCanvasShaderProfile::WebGpu).is_ok());
        assert!(decode_builtin_pbr_artifact(&web_wgsl, GpuCanvasShaderProfile::WebGl2).is_err());
        let web_glsl = crate::rstb_slice::slice_enveloped_rstb(
            full,
            crate::rstb_slice::TargetProfile::WebGlsl,
            "model3d_pbr.rstb",
        );
        assert!(decode_builtin_pbr_artifact(&web_glsl, GpuCanvasShaderProfile::WebGl2).is_ok());
        assert!(decode_builtin_pbr_artifact(&web_glsl, GpuCanvasShaderProfile::WebGpu).is_err());
        let apple = make_enveloped_slice(full, crate::shader_asset::RstbTargetProfile::AppleMetal);
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&apple)),
            BUILTIN_MODEL3D_PBR_APPLE_METAL_SHA256
        );
        assert!(
            decode_builtin_pbr_artifact(&apple, GpuCanvasShaderProfile::TrustedAppleMetal).is_ok()
        );
        let mut bad_apple = apple.clone();
        bad_apple.push(0);
        assert!(
            decode_builtin_pbr_artifact(&bad_apple, GpuCanvasShaderProfile::TrustedAppleMetal)
                .is_err()
        );
        let android =
            make_enveloped_slice(full, crate::shader_asset::RstbTargetProfile::AndroidVulkan);
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&android)),
            BUILTIN_MODEL3D_PBR_ANDROID_VULKAN_SHA256
        );
        assert!(
            decode_builtin_pbr_artifact(&android, GpuCanvasShaderProfile::TrustedVulkanSpirV)
                .is_ok()
        );
    }

    #[test]
    fn non_builtin_bytes_are_rejected_on_native_profiles() {
        let mut tampered = nux_model3d::pbr_shader_rstb().to_vec();
        tampered.push(0);
        assert!(
            decode_builtin_pbr_artifact(&tampered, GpuCanvasShaderProfile::TrustedAppleMetal)
                .is_err()
        );
        assert!(
            decode_builtin_pbr_artifact(&tampered, GpuCanvasShaderProfile::TrustedVulkanSpirV)
                .is_err()
        );
    }

    #[test]
    fn ubo_and_vertex_stride_match_nuxie_model3d() {
        assert_eq!(
            MODEL3D_UBO_BYTE_SIZE,
            nux_model3d::bake::MODEL3D_UBO_BYTE_SIZE
        );
        assert_eq!(
            MODEL3D_VERTEX_STRIDE as usize,
            nux_model3d::bake::PbrVertex::STRIDE_BYTES
        );
    }

    #[test]
    fn maps_all_gltf_mipmap_sampler_modes_accurately() {
        let non_mip = sampler_desc_for_spec(Model3dSamplerSpec {
            wrap_u: Model3dAddressMode::ClampToEdge,
            wrap_v: Model3dAddressMode::MirroredRepeat,
            min_filter: Model3dFilterMode::Nearest,
            mag_filter: Model3dFilterMode::Linear,
            mipmap_filter: None,
        });
        assert!(matches!(non_mip.minFilter, Filter::nearest));
        assert!(matches!(non_mip.magFilter, Filter::linear));
        assert!(matches!(non_mip.mipmapFilter, Filter::nearest));
        assert_eq!(non_mip.maxLod, 0.0);
        assert!(matches!(non_mip.wrapU, WrapMode::clampToEdge));
        assert!(matches!(non_mip.wrapV, WrapMode::mirrorRepeat));

        let trilinear = sampler_desc_for_spec(Model3dSamplerSpec {
            wrap_u: Model3dAddressMode::Repeat,
            wrap_v: Model3dAddressMode::Repeat,
            min_filter: Model3dFilterMode::Linear,
            mag_filter: Model3dFilterMode::Linear,
            mipmap_filter: Some(Model3dFilterMode::Linear),
        });
        assert!(matches!(trilinear.minFilter, Filter::linear));
        assert!(matches!(trilinear.mipmapFilter, Filter::linear));
        assert_eq!(trilinear.maxLod, 32.0);

        let nearest_mip_linear = sampler_desc_for_spec(Model3dSamplerSpec {
            min_filter: Model3dFilterMode::Nearest,
            mag_filter: Model3dFilterMode::Nearest,
            mipmap_filter: Some(Model3dFilterMode::Linear),
            ..Model3dSamplerSpec::default()
        });
        assert!(matches!(nearest_mip_linear.minFilter, Filter::nearest));
        assert!(matches!(nearest_mip_linear.mipmapFilter, Filter::linear));
        assert_eq!(nearest_mip_linear.maxLod, 32.0);

        let linear_mip_nearest = sampler_desc_for_spec(Model3dSamplerSpec {
            min_filter: Model3dFilterMode::Linear,
            mag_filter: Model3dFilterMode::Linear,
            mipmap_filter: Some(Model3dFilterMode::Nearest),
            ..Model3dSamplerSpec::default()
        });
        assert!(matches!(linear_mip_nearest.minFilter, Filter::linear));
        assert!(matches!(linear_mip_nearest.mipmapFilter, Filter::nearest));
        assert_eq!(linear_mip_nearest.maxLod, 32.0);
    }

    #[test]
    fn mip_level_count_and_straight_alpha_box_downsample() {
        assert_eq!(mip_level_count(1, 1), 1);
        assert_eq!(mip_level_count(2, 2), 2);
        assert_eq!(mip_level_count(4, 2), 3);
        assert_eq!(mip_level_count(256, 256), 9);

        let pixels = [
            100u8, 0, 0, 0, 200, 0, 0, 100, // row 0
            100, 0, 0, 200, 200, 0, 0, 100, // row 1
        ];
        let (nw, nh, down) = downsample_rgba_2x(&pixels, 2, 2);
        assert_eq!((nw, nh), (1, 1));
        assert_eq!(down, vec![150, 0, 0, 100]);
    }

    #[test]
    fn sort_pass_draw_indices_keeps_opaque_first_and_sorts_blend_back_to_front() {
        let ubo = [0u8; MODEL3D_UBO_BYTE_SIZE];
        let mk = |alpha_blend: bool, sort_depth: f32| Model3dPassDraw {
            primitive_index: 0,
            ubo_bytes: &ubo,
            alpha_blend,
            double_sided: false,
            mirrored: false,
            sort_depth,
            dynamic_vertex_bytes: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
        };
        let draws = [
            mk(true, 2.0),  // 0: near blend
            mk(false, 9.0), // 1: opaque
            mk(true, 10.0), // 2: far blend
            mk(false, 1.0), // 3: opaque/mask
            mk(true, 5.5),  // 4: mid blend
        ];
        assert_eq!(sort_pass_draw_indices(&draws), vec![1, 3, 2, 4, 0]);
    }

    #[test]
    fn dedup_dynamic_vertex_slots_shares_single_gpu_vb_for_identical_streams() {
        fn mk<'a>(
            ubo: &'a [u8; MODEL3D_UBO_BYTE_SIZE],
            dyn_bytes: Option<&'a [u8]>,
        ) -> Model3dPassDraw<'a> {
            Model3dPassDraw {
                primitive_index: 0,
                ubo_bytes: ubo,
                alpha_blend: false,
                double_sided: false,
                mirrored: false,
                sort_depth: 0.0,
                dynamic_vertex_bytes: dyn_bytes,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
            }
        }
        let ubo = [0u8; MODEL3D_UBO_BYTE_SIZE];
        let stream_a = vec![1u8; MODEL3D_VERTEX_STRIDE as usize * 3];
        let stream_b = vec![2u8; MODEL3D_VERTEX_STRIDE as usize * 3];
        let draws = [
            mk(&ubo, Some(&stream_a)),
            mk(&ubo, None),
            mk(&ubo, Some(&stream_a)),
            mk(&ubo, Some(&stream_b)),
            mk(&ubo, Some(&stream_a)),
        ];
        let ordered: Vec<usize> = (0..draws.len()).collect();
        let (unique, slots) = dedup_dynamic_vertex_slots(&draws, &ordered);
        assert_eq!(
            unique.len(),
            2,
            "identical deformed slices must upload a single shared GPU vertex buffer"
        );
        assert_eq!(slots, vec![Some(0), None, Some(0), Some(1), Some(0)]);
    }
}
