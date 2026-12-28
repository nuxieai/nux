//! ORE GPU executor for native `<model3d>` glTF 2.0 metallic-roughness PBR rendering.
//!
//! Runs directly on the active [`OreContextHandle`] exposed by [`Factory::ore`]
//! across WebGPU, WebGL2, Apple Metal, and Android Vulkan SPIR-V — zero Luau VM,
//! zero `wgpu` dependency. On headless/recording factories (`factory.ore().is_none()`),
//! returns `Ok(None)` cleanly.

use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::rc::{Rc, Weak};
use std::sync::Arc;

use crate::compact_hash_map::{CompactU64HashMap, SliceSlotInterner};

use nux_ore_metal::bind_group_layout::{bindingMapForStages, makeBindGroupLayoutFromBindingMap};
use nux_ore_metal::context::{ContextApi, ShaderTarget};
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nux_ore_metal::types::{
    BlendFactor, BlendOp, BlendState, BufferUsage, ClearColor, ColorAttachment, ColorTargetState,
    ColorWriteMask, CompareFunction, CullMode, DepthStencilAttachment, DepthStencilState,
    FaceWinding, Filter, IndexFormat, LoadOp, PipelineDesc, PrimitiveTopology, RenderPassDesc,
    SampEntry, SamplerDesc, StoreOp, TexEntry, TextureAspect, TextureDataDesc, TextureDesc,
    TextureFormat, TextureViewDesc, UBOEntry, VertexAttribute, VertexBufferLayout, VertexFormat,
    VertexStepMode, WrapMode,
};
use sha2::{Digest, Sha256};

use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::shader_hook_runner::{
    RetainedTarget, decode_hook_artifact, ensure_retained_target, ensure_sized_ore_buffer,
    ensure_ubo_pool, make_ore_bind_group, make_ore_buffer, make_render_target_texture_and_view,
};
use crate::{
    DeferredFrameCommitToken, Factory, GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection,
    GpuCanvasShaderProfile, GpuCanvasShaderProvenance, GpuCanvasShaderStage, OreContextHandle,
    RenderCanvasHandle,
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
    0x4b, 0xeb, 0x4b, 0xf3, 0x7e, 0x9a, 0x8a, 0x0e, 0xfd, 0x98, 0x23, 0x48, 0x12, 0x36, 0x5d, 0x5b,
    0xde, 0x56, 0xf6, 0x2c, 0x4c, 0x71, 0xa5, 0xe2, 0x74, 0x39, 0x09, 0xc3, 0x18, 0x5d, 0xca, 0x42,
];
const BUILTIN_MODEL3D_PBR_APPLE_METAL_SHA256: [u8; 32] = [
    0x90, 0x56, 0x9f, 0xa3, 0xff, 0x16, 0x5f, 0x66, 0x27, 0xc6, 0x1f, 0x34, 0xbe, 0x30, 0x4e, 0x1c,
    0x98, 0xc6, 0x63, 0x53, 0xb8, 0x70, 0x26, 0x7e, 0x04, 0x03, 0xcf, 0x60, 0xa4, 0xe4, 0xe9, 0x16,
];
const BUILTIN_MODEL3D_PBR_ANDROID_VULKAN_SHA256: [u8; 32] = [
    0x89, 0x32, 0x14, 0x5a, 0x5c, 0x74, 0xe2, 0x34, 0x09, 0xbc, 0x54, 0x0b, 0x21, 0xc2, 0xfe, 0x26,
    0xc5, 0x83, 0xc6, 0xf4, 0xf3, 0xbe, 0xe0, 0x38, 0x04, 0x84, 0x0c, 0xf2, 0xca, 0x7f, 0xc5, 0x9a,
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

/// Optional static immutable GPU deformation payload for one baked primitive
/// (uploaded lazily on demand when `<scene3d>` draws that primitive via
/// `vs_main_deformed`).
#[derive(Clone, Copy, Debug)]
pub struct Model3dPrimitiveDeformData<'a> {
    pub vertex_count: u32,
    /// Optional asset-scoped deduplication key (e.g. `(mesh << 32) | primitive`)
    /// allowing multiple baked variants with different rest morph weights to
    /// share one GPU `undeformed_vertex_buffer` and one `morph_texture`.
    pub prim_share_key: Option<u64>,
    /// Undeformed bind-pose `PbrVertex` stream (`56 B/vert`) when distinct from
    /// `Model3dMeshPrimitiveData::vertex_bytes` (`None` reuses `vertex_bytes`).
    pub undeformed_vertex_bytes: Option<&'a [u8]>,
    /// Pre-validated, pre-normalized per-vertex `JOINTS_0` (`uint16x4`) +
    /// `WEIGHTS_0` (`float4`) stream (`24 B/vert`); `None` for morph-only meshes.
    pub skin_vertex_bytes: Option<&'a [u8]>,
    /// Power-of-two width in `{16, 32, ..., 2048}` of `morph_tex_rgba32f_bytes`,
    /// or `0` when this primitive has no morph delta texels.
    pub morph_tex_width: u32,
    pub morph_tex_height: u32,
    pub morph_tex_rgba32f_bytes: &'a [u8],
}

/// Raw interleaved vertex & index bytes for one baked primitive.
pub struct Model3dMeshPrimitiveData<'a> {
    pub vertex_bytes: &'a [u8],
    pub index_bytes: &'a [u8],
    pub index_count: u32,
    pub deform: Option<Model3dPrimitiveDeformData<'a>>,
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

#[inline]
fn is_deform_token_uncommitted(
    prev: Option<&Arc<DeferredFrameCommitToken>>,
    current_token: Option<&Arc<DeferredFrameCommitToken>>,
) -> bool {
    let Some(prev) = prev else {
        return false;
    };
    let same_frame = current_token.is_some_and(|cur| Arc::ptr_eq(prev, cur));
    !same_frame && !prev.is_committed()
}

pub(crate) struct UploadedSharedDeformBase {
    pub(crate) undeformed_vertex_buffer: Option<(
        AnyResourceHandle,
        u64,
        Option<Arc<DeferredFrameCommitToken>>,
    )>,
    pub(crate) morph_texture: Option<(
        AnyResourceHandle,
        AnyResourceHandle,
        u64,
        Option<Arc<DeferredFrameCommitToken>>,
    )>,
    pub(crate) undef_ref_count: u32,
    pub(crate) morph_ref_count: u32,
}

pub(crate) struct UploadedPrimitiveDeform {
    pub(crate) prim_share_key: Option<u64>,
    pub(crate) needs_undeformed_vb: bool,
    pub(crate) needs_morph_tex: bool,
    pub(crate) undeformed_vertex_buffer: Option<AnyResourceHandle>,
    pub(crate) skin_vertex_buffer: Option<AnyResourceHandle>,
    pub(crate) morph_texture: Option<(AnyResourceHandle, AnyResourceHandle)>,
    pub(crate) vertex_count: u32,
    pub(crate) gpu_bytes: u64,
    pub(crate) commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

pub(crate) struct UploadedPrimitive {
    pub(crate) vertex_buffer: AnyResourceHandle,
    pub(crate) index_buffer: AnyResourceHandle,
    pub(crate) index_count: u32,
    pub(crate) deform: Option<UploadedPrimitiveDeform>,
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
pub fn shared_model3d_cache_limit(single_asset: bool) -> u64 {
    if single_asset {
        MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES
    } else {
        MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
    }
}

pub(crate) fn estimate_primitive_deform_gpu_bytes(deform: &Model3dPrimitiveDeformData<'_>) -> u64 {
    let mut total = 0u64;
    if let Some(vb) = deform.undeformed_vertex_bytes {
        total = total.saturating_add(vb.len() as u64);
    }
    if let Some(sb) = deform.skin_vertex_bytes {
        total = total.saturating_add(sb.len() as u64);
    }
    if deform.morph_tex_width > 0
        && deform.morph_tex_height > 0
        && !deform.morph_tex_rgba32f_bytes.is_empty()
    {
        total = total.saturating_add(deform.morph_tex_rgba32f_bytes.len() as u64);
    }
    total
}

pub(crate) fn upload_rgba32f_texture(
    ctx: &mut dyn ContextApi,
    width: u32,
    height: u32,
    bytes: &[u8],
    label: &str,
) -> Result<(AnyResourceHandle, AnyResourceHandle), String> {
    let row_bytes = width
        .checked_mul(16)
        .ok_or_else(|| format!("{label} row byte overflow"))?;
    let expected = (row_bytes as usize)
        .checked_mul(height as usize)
        .ok_or_else(|| format!("{label} size overflow"))?;
    if width == 0 || height == 0 || bytes.len() != expected {
        return Err(format!(
            "{label} buffer length ({}) does not match {}x{} rgba32float ({expected})",
            bytes.len(),
            width,
            height
        ));
    }
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width,
            height,
            format: TextureFormat::rgba32float,
            numMipmaps: 1,
            label: Some(label),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("{label} texture create failed: {}", ctx.lastError()))?;

    let aligned_row = row_bytes.div_ceil(ROW_ALIGNMENT) * ROW_ALIGNMENT;
    if aligned_row == row_bytes {
        tex.upload(&TextureDataDesc {
            data: Some(bytes),
            bytesPerRow: row_bytes,
            rowsPerImage: height,
            mipLevel: 0,
            width,
            height,
            ..TextureDataDesc::default()
        })
        .map_err(|e| format!("{label} upload failed: {e:?}"))?;
    } else {
        let total = (aligned_row as usize)
            .checked_mul(height as usize)
            .ok_or_else(|| format!("{label} padded upload size overflow"))?;
        let mut padded = vec![0u8; total];
        for y in 0..height as usize {
            let src_start = y * (row_bytes as usize);
            let dst_start = y * (aligned_row as usize);
            padded[dst_start..dst_start + (row_bytes as usize)]
                .copy_from_slice(&bytes[src_start..src_start + (row_bytes as usize)]);
        }
        tex.upload(&TextureDataDesc {
            data: Some(&padded),
            bytesPerRow: aligned_row,
            rowsPerImage: height,
            mipLevel: 0,
            width,
            height,
            ..TextureDataDesc::default()
        })
        .map_err(|e| format!("{label} padded upload failed: {e:?}"))?;
    }
    ctx.clearLastError();
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            mipCount: 1,
            ..TextureViewDesc::default()
        })
        .ok_or_else(|| format!("{label} texture view failed: {}", ctx.lastError()))?;
    Ok((tex, view))
}

pub(crate) fn make_zero_rgba32f_fallback_texture(
    ctx: &mut dyn ContextApi,
    label: &str,
) -> Result<(AnyResourceHandle, AnyResourceHandle), String> {
    // 16x1 rgba32float = 256 bytes, satisfying WebGPU/Metal/Vulkan 256-byte row alignment with zero padding.
    let zeros = [0u8; 16 * 16];
    upload_rgba32f_texture(ctx, 16, 1, &zeros, label)
}

pub(crate) fn upload_primitive_deform_into_asset(
    ctx: &mut dyn ContextApi,
    asset: &mut UploadedModelAsset,
    prim_index: usize,
    deform: &Model3dPrimitiveDeformData<'_>,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
) -> Result<u64, String> {
    let skin_bytes_len = deform.skin_vertex_bytes.map_or(0u64, |b| b.len() as u64);
    let needs_undeformed_vb = deform
        .undeformed_vertex_bytes
        .is_some_and(|vb| !vb.is_empty());
    let needs_morph_tex = deform.morph_tex_width > 0
        && deform.morph_tex_height > 0
        && !deform.morph_tex_rgba32f_bytes.is_empty();
    let skin_vertex_buffer = if let Some(sb_bytes) = deform.skin_vertex_bytes
        && !sb_bytes.is_empty()
    {
        Some(make_ore_buffer(
            ctx,
            BufferUsage::vertex,
            sb_bytes,
            true,
            "nux.scene3d.skin_vb",
            "scene3d skin vertex buffer",
        )?)
    } else {
        None
    };

    if let Some(share_key) = deform.prim_share_key {
        let existing_base = asset.shared_deform_bases.get(&share_key);
        let upload_undef =
            needs_undeformed_vb && existing_base.is_none_or(|b| b.undeformed_vertex_buffer.is_none());
        let upload_morph =
            needs_morph_tex && existing_base.is_none_or(|b| b.morph_texture.is_none());

        // Stage fallible GPU allocations before mutating `asset` so errors stay atomic.
        let new_undef = if upload_undef && let Some(vb_bytes) = deform.undeformed_vertex_bytes {
            let buf = make_ore_buffer(
                ctx,
                BufferUsage::vertex,
                vb_bytes,
                true,
                "nux.scene3d.base_vb",
                "scene3d undeformed vertex buffer",
            )?;
            Some((buf, vb_bytes.len() as u64, commit_token.clone()))
        } else {
            None
        };
        let new_morph = if upload_morph {
            let (tex, view) = upload_rgba32f_texture(
                ctx,
                deform.morph_tex_width,
                deform.morph_tex_height,
                deform.morph_tex_rgba32f_bytes,
                "nux.scene3d.morph_tex",
            )?;
            Some((
                tex,
                view,
                deform.morph_tex_rgba32f_bytes.len() as u64,
                commit_token.clone(),
            ))
        } else {
            None
        };

        let mut added_bytes = skin_bytes_len;
        if let Some((_, b, _)) = &new_undef {
            added_bytes = added_bytes.saturating_add(*b);
        }
        if let Some((_, _, b, _)) = &new_morph {
            added_bytes = added_bytes.saturating_add(*b);
        }
        if let Some(Some(prim_entry)) = asset.primitives.get_mut(prim_index) {
            if let Some(base) = asset.shared_deform_bases.get_mut(&share_key) {
                if let Some(u) = new_undef {
                    base.undeformed_vertex_buffer = Some(u);
                }
                if let Some(m) = new_morph {
                    base.morph_texture = Some(m);
                }
                if needs_undeformed_vb {
                    base.undef_ref_count = base.undef_ref_count.saturating_add(1);
                }
                if needs_morph_tex {
                    base.morph_ref_count = base.morph_ref_count.saturating_add(1);
                }
            } else {
                asset.shared_deform_bases.insert(
                    share_key,
                    UploadedSharedDeformBase {
                        undeformed_vertex_buffer: new_undef,
                        morph_texture: new_morph,
                        undef_ref_count: u32::from(needs_undeformed_vb),
                        morph_ref_count: u32::from(needs_morph_tex),
                    },
                );
            }
            prim_entry.deform = Some(UploadedPrimitiveDeform {
                prim_share_key: Some(share_key),
                needs_undeformed_vb,
                needs_morph_tex,
                undeformed_vertex_buffer: None,
                skin_vertex_buffer,
                morph_texture: None,
                vertex_count: deform.vertex_count,
                gpu_bytes: skin_bytes_len,
                commit_token,
            });
            asset.gpu_bytes = asset.gpu_bytes.saturating_add(added_bytes);
            return Ok(added_bytes);
        }
        return Ok(0);
    }

    let gpu_bytes = estimate_primitive_deform_gpu_bytes(deform);
    let undeformed_vertex_buffer = if let Some(vb_bytes) = deform.undeformed_vertex_bytes
        && !vb_bytes.is_empty()
    {
        Some(make_ore_buffer(
            ctx,
            BufferUsage::vertex,
            vb_bytes,
            true,
            "nux.scene3d.base_vb",
            "scene3d undeformed vertex buffer",
        )?)
    } else {
        None
    };
    let morph_texture = if needs_morph_tex {
        Some(upload_rgba32f_texture(
            ctx,
            deform.morph_tex_width,
            deform.morph_tex_height,
            deform.morph_tex_rgba32f_bytes,
            "nux.scene3d.morph_tex",
        )?)
    } else {
        None
    };
    if let Some(Some(prim_entry)) = asset.primitives.get_mut(prim_index) {
        prim_entry.deform = Some(UploadedPrimitiveDeform {
            prim_share_key: None,
            needs_undeformed_vb,
            needs_morph_tex,
            undeformed_vertex_buffer,
            skin_vertex_buffer,
            morph_texture,
            vertex_count: deform.vertex_count,
            gpu_bytes,
            commit_token,
        });
        asset.gpu_bytes = asset.gpu_bytes.saturating_add(gpu_bytes);
        Ok(gpu_bytes)
    } else {
        Ok(0)
    }
}

pub fn estimate_model_asset_gpu_bytes(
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
    /// Asset-scoped shared immutable deformation bases (`undeformed_vb` +
    /// `morph_texture`) keyed by `(mesh << 32) | primitive` so baked variants
    /// with distinct rest morph weights upload only one GPU copy.
    pub(crate) shared_deform_bases: CompactU64HashMap<u64, UploadedSharedDeformBase>,
    /// Immutable base geometry + texture mipmap GPU byte footprint (excluding
    /// lazily-uploaded optional GPU deformation resources).
    pub(crate) base_gpu_bytes: u64,
    /// Total retained GPU bytes (`base_gpu_bytes + sum(exclusive deform) + sum(shared deform bases)`).
    pub(crate) gpu_bytes: u64,
}

impl UploadedModelAsset {
    pub(crate) fn deform_undeformed_vb(&self, pi: usize) -> Option<&AnyResourceHandle> {
        let deform = self.primitives.get(pi)?.as_ref()?.deform.as_ref()?;
        if !deform.needs_undeformed_vb {
            return None;
        }
        if let Some(ref vb) = deform.undeformed_vertex_buffer {
            return Some(vb);
        }
        let share_key = deform.prim_share_key?;
        self.shared_deform_bases
            .get(&share_key)?
            .undeformed_vertex_buffer
            .as_ref()
            .map(|(vb, _, _)| vb)
    }

    pub(crate) fn deform_morph_view(&self, pi: usize) -> Option<&AnyResourceHandle> {
        let deform = self.primitives.get(pi)?.as_ref()?.deform.as_ref()?;
        if !deform.needs_morph_tex {
            return None;
        }
        if let Some((_, ref view)) = deform.morph_texture {
            return Some(view);
        }
        let share_key = deform.prim_share_key?;
        self.shared_deform_bases
            .get(&share_key)?
            .morph_texture
            .as_ref()
            .map(|(_, view, _, _)| view)
    }

    /// Estimates the exact additional GPU bytes needed to upload `deform` into
    /// this already-uploaded asset, accounting for any already-uploaded shared
    /// base buffers.
    pub(crate) fn estimate_additional_deform_bytes(
        &self,
        deform: &Model3dPrimitiveDeformData<'_>,
    ) -> u64 {
        let Some(share_key) = deform.prim_share_key else {
            return estimate_primitive_deform_gpu_bytes(deform);
        };
        let mut total = deform.skin_vertex_bytes.map_or(0u64, |b| b.len() as u64);
        let existing = self.shared_deform_bases.get(&share_key);
        if existing.is_none_or(|b| b.undeformed_vertex_buffer.is_none())
            && let Some(vb) = deform.undeformed_vertex_bytes
        {
            total = total.saturating_add(vb.len() as u64);
        }
        if existing.is_none_or(|b| b.morph_texture.is_none())
            && deform.morph_tex_width > 0
            && deform.morph_tex_height > 0
            && !deform.morph_tex_rgba32f_bytes.is_empty()
        {
            total = total.saturating_add(deform.morph_tex_rgba32f_bytes.len() as u64);
        }
        total
    }

    fn release_prim_deform_entry_with_keep(
        &mut self,
        removed: UploadedPrimitiveDeform,
        keep_shared_undef: impl Fn(u64) -> bool,
        keep_shared_morph: impl Fn(u64) -> bool,
    ) -> u64 {
        let mut freed = removed.gpu_bytes;
        if let Some(share_key) = removed.prim_share_key {
            let mut drop_base = false;
            if let Some(base) = self.shared_deform_bases.get_mut(&share_key) {
                if removed.needs_undeformed_vb {
                    base.undef_ref_count = base.undef_ref_count.saturating_sub(1);
                    if base.undef_ref_count == 0
                        && !keep_shared_undef(share_key)
                        && let Some((_, b, _)) = base.undeformed_vertex_buffer.take()
                    {
                        freed = freed.saturating_add(b);
                    }
                }
                if removed.needs_morph_tex {
                    base.morph_ref_count = base.morph_ref_count.saturating_sub(1);
                    if base.morph_ref_count == 0
                        && !keep_shared_morph(share_key)
                        && let Some((_, _, b, _)) = base.morph_texture.take()
                    {
                        freed = freed.saturating_add(b);
                    }
                }
                drop_base = base.undef_ref_count == 0
                    && base.morph_ref_count == 0
                    && base.undeformed_vertex_buffer.is_none()
                    && base.morph_texture.is_none();
            }
            if drop_base {
                self.shared_deform_bases.remove(&share_key);
            }
        }
        freed
    }

    /// Drops optional lazily-uploaded GPU deformation resources for any primitive
    /// where `keep_prim(prim_index)` is `false`, reclaiming shared bind-pose VBs
    /// and shared morph textures independently as soon as their respective active
    /// refcounts hit zero — while preserving shared subresources explicitly
    /// protected by `keep_shared_undef` / `keep_shared_morph` for pending uploads
    /// in the current frame.
    pub(crate) fn evict_unused_deform_resources(
        &mut self,
        mut keep_prim: impl FnMut(usize) -> bool,
        keep_shared_undef: impl Fn(u64) -> bool,
        keep_shared_morph: impl Fn(u64) -> bool,
    ) -> u64 {
        let mut freed = 0u64;
        for pi in 0..self.primitives.len() {
            if keep_prim(pi) {
                continue;
            }
            let removed = self
                .primitives
                .get_mut(pi)
                .and_then(Option::as_mut)
                .and_then(|prim| prim.deform.take());
            if let Some(removed) = removed {
                freed = freed.saturating_add(self.release_prim_deform_entry_with_keep(
                    removed,
                    &keep_shared_undef,
                    &keep_shared_morph,
                ));
            }
        }
        // Also reclaim any previously preserved shared subresources whose
        // refcount is 0 and that are no longer protected on this frame.
        let share_keys: Vec<u64> = self.shared_deform_bases.keys().collect();
        for share_key in share_keys {
            let mut drop_base = false;
            if let Some(base) = self.shared_deform_bases.get_mut(&share_key) {
                if base.undef_ref_count == 0
                    && !keep_shared_undef(share_key)
                    && let Some((_, b, _)) = base.undeformed_vertex_buffer.take()
                {
                    freed = freed.saturating_add(b);
                }
                if base.morph_ref_count == 0
                    && !keep_shared_morph(share_key)
                    && let Some((_, _, b, _)) = base.morph_texture.take()
                {
                    freed = freed.saturating_add(b);
                }
                drop_base = base.undef_ref_count == 0
                    && base.morph_ref_count == 0
                    && base.undeformed_vertex_buffer.is_none()
                    && base.morph_texture.is_none();
            }
            if drop_base {
                self.shared_deform_bases.remove(&share_key);
            }
        }
        self.gpu_bytes = self.gpu_bytes.saturating_sub(freed);
        freed
    }

    /// Evicts any lazily-uploaded GPU deformation buffers/textures recorded in an
    /// abandoned deferred frame whose commit token never committed.
    pub(crate) fn evict_uncommitted_deform_resources(
        &mut self,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) -> u64 {
        let mut freed = 0u64;
        // Step 1: Drop any `prim.deform` recorded in an uncommitted frame.
        for pi in 0..self.primitives.len() {
            let uncommitted = self
                .primitives
                .get(pi)
                .and_then(Option::as_ref)
                .and_then(|p| p.deform.as_ref())
                .is_some_and(|d| is_deform_token_uncommitted(d.commit_token.as_ref(), current_token));
            if uncommitted
                && let Some(removed) = self
                    .primitives
                    .get_mut(pi)
                    .and_then(Option::as_mut)
                    .and_then(|p| p.deform.take())
            {
                freed = freed.saturating_add(
                    self.release_prim_deform_entry_with_keep(removed, |_| false, |_| false),
                );
            }
        }
        // Step 2: Check remaining shared subresources whose own upload token never
        // committed, dropping any referencing `prim.deform` so the next frame
        // cleanly re-uploads them.
        let share_keys: Vec<u64> = self.shared_deform_bases.keys().collect();
        for share_key in share_keys {
            let (bad_undef, bad_morph) = self.shared_deform_bases.get(&share_key).map_or(
                (false, false),
                |b| {
                    (
                        b.undeformed_vertex_buffer.as_ref().is_some_and(|(_, _, tok)| {
                            is_deform_token_uncommitted(tok.as_ref(), current_token)
                        }),
                        b.morph_texture.as_ref().is_some_and(|(_, _, _, tok)| {
                            is_deform_token_uncommitted(tok.as_ref(), current_token)
                        }),
                    )
                },
            );
            if !bad_undef && !bad_morph {
                continue;
            }
            for pi in 0..self.primitives.len() {
                let uses_bad = self
                    .primitives
                    .get(pi)
                    .and_then(Option::as_ref)
                    .and_then(|p| p.deform.as_ref())
                    .is_some_and(|d| {
                        d.prim_share_key == Some(share_key)
                            && ((bad_undef && d.needs_undeformed_vb)
                                || (bad_morph && d.needs_morph_tex))
                    });
                if uses_bad
                    && let Some(removed) = self
                        .primitives
                        .get_mut(pi)
                        .and_then(Option::as_mut)
                        .and_then(|p| p.deform.take())
                {
                    freed = freed.saturating_add(
                        self.release_prim_deform_entry_with_keep(removed, |_| false, |_| false),
                    );
                }
            }
            if let Some(base) = self.shared_deform_bases.get_mut(&share_key) {
                if bad_undef && let Some((_, b, _)) = base.undeformed_vertex_buffer.take() {
                    freed = freed.saturating_add(b);
                }
                if bad_morph && let Some((_, _, b, _)) = base.morph_texture.take() {
                    freed = freed.saturating_add(b);
                }
                if base.undeformed_vertex_buffer.is_none() && base.morph_texture.is_none() {
                    self.shared_deform_bases.remove(&share_key);
                }
            }
        }
        self.gpu_bytes = self.gpu_bytes.saturating_sub(freed);
        freed
    }
}

struct CompiledPbrPipelines {
    _shader: ExactGpuCanvasShaderOccurrence,
    group0_layout: AnyResourceHandle,
    /// Indexed by `usize::from(alpha_blend) * 4 + usize::from(double_sided) * 2 + usize::from(mirrored)`.
    variants: Vec<AnyResourceHandle>,
}

impl CompiledPbrPipelines {
    fn pipeline_for(
        &self,
        alpha_blend: bool,
        double_sided: bool,
        mirrored: bool,
    ) -> &AnyResourceHandle {
        let idx =
            usize::from(alpha_blend) * 4 + usize::from(double_sided) * 2 + usize::from(mirrored);
        &self.variants[idx]
    }
}

/// Returns the ORE device's confirmed maximum MSAA sample count, falling back
/// to `1` while a deferred context has not yet been bound to a device
/// (`!ctx.featuresKnown()`).
pub(crate) fn ore_confirmed_max_samples(ctx: &dyn ContextApi) -> u32 {
    // Only Apple Metal (`msl`) and WebGPU (`wgsl`) guarantee 4x MSAA support on both
    // `canvasTargetFormat()` and `depth32float` whenever `featuresKnown()` reports
    // `maxSamples >= 4`. Keep Vulkan/WebGL2 at 1x until format-specific queries exist.
    if ctx.featuresKnown() && matches!(ctx.shaderTarget(), ShaderTarget::msl | ShaderTarget::wgsl) {
        ctx.features().maxSamples.max(1)
    } else {
        1
    }
}

/// Returns `true` when the active ORE device has confirmed support for
/// tile-memory-only (`MTLStorageMode::Memoryless`) transient render-target
/// attachments (`msaa_color` + `depth`), meaning they consume zero resident
/// RAM. Returns `false` while a deferred context has not yet been bound to a
/// device (`!ctx.featuresKnown()`) or on non-TBDR backends.
pub(crate) fn ore_supports_memoryless_render_targets(ctx: &dyn ContextApi) -> bool {
    ctx.featuresKnown() && ctx.features().memorylessRenderTargets
}

/// Default hardware MSAA sample count for `<model3d>` and `<scene3d>` passes.
pub const MODEL3D_MSAA_SAMPLES: u32 = 4;
/// Pixel area threshold above which `<model3d>` falls back to 1x to bound GPU
/// memory on backends without memoryless transient attachments.
const MODEL3D_MSAA_MAX_PIXELS: u64 = 2_097_152;

fn select_model3d_sample_count(
    max_samples: u32,
    memoryless_targets: bool,
    width: u32,
    height: u32,
) -> u32 {
    if max_samples >= MODEL3D_MSAA_SAMPLES
        && (memoryless_targets
            || u64::from(width).saturating_mul(u64::from(height)) <= MODEL3D_MSAA_MAX_PIXELS)
    {
        MODEL3D_MSAA_SAMPLES
    } else {
        1
    }
}

pub(crate) struct RetainedDepthTarget {
    pub(crate) _texture: AnyResourceHandle,
    pub(crate) view: AnyResourceHandle,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) sample_count: u32,
    pub(crate) transient: bool,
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

/// Observer notified synchronously whenever [`SharedModel3dAssetCache`] evicts
/// or clears uploaded glTF GPU assets so even idle `<scene3d>` surfaces drop
/// cached Group 0 / shadow bind groups that retain those texture views.
pub(crate) trait Model3dAssetEvictionObserver {
    fn on_shared_model_assets_evicted(&self);
}

/// Shared uploaded glTF GPU resource cache (`asset_id -> UploadedModelAsset`)
/// shared between [`Model3dGpuCache`] and [`crate::Scene3dGpuCache`] within a scene
/// so rendering the same `.glb` through both `<model3d>` and `<scene3d>` reuses
/// vertex buffers, index buffers, textures, and mipmaps without duplication.
#[derive(Clone, Default)]
pub struct SharedModel3dAssetCache(
    pub(crate) Rc<RefCell<CompactU64HashMap<u32, UploadedModelAsset>>>,
    pub(crate) Rc<Cell<u64>>,
    Rc<RefCell<Vec<Weak<dyn Model3dAssetEvictionObserver>>>>,
);

impl SharedModel3dAssetCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ptr_eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.0, &other.0)
    }

    /// Returns the resident base static GPU byte footprint (`base_gpu_bytes`)
    /// for `asset_id` if currently uploaded in this shared cache (including any
    /// `<model3d>` ground contact-shadow primitive and shadow texture mip chain
    /// already appended to the shared GPU asset).
    pub fn resident_base_gpu_bytes(&self, asset_id: u32) -> Option<u64> {
        self.0.borrow().get(&asset_id).map(|u| u.base_gpu_bytes)
    }

    #[inline]
    pub(crate) fn eviction_generation(&self) -> u64 {
        self.1.get()
    }

    pub(crate) fn register_eviction_observer(
        &self,
        observer: Weak<dyn Model3dAssetEvictionObserver>,
    ) {
        let mut observers = self.2.borrow_mut();
        observers.retain(|w| w.strong_count() > 0);
        if !observers.iter().any(|w| Weak::ptr_eq(w, &observer)) {
            observers.push(observer);
        }
    }

    pub(crate) fn bump_eviction_generation(&self) {
        self.1.set(self.1.get().wrapping_add(1));
        if let Ok(mut observers) = self.2.try_borrow_mut() {
            observers.retain(|w| {
                if let Some(obs) = w.upgrade() {
                    obs.on_shared_model_assets_evicted();
                    true
                } else {
                    false
                }
            });
        }
    }

    pub(crate) fn remove_asset(&self, asset_id: u32) -> Option<UploadedModelAsset> {
        let removed = self.0.borrow_mut().remove(&asset_id);
        if removed.is_some() {
            self.bump_eviction_generation();
        }
        removed
    }

    pub(crate) fn clear_assets(&self) {
        let mut map = self.0.borrow_mut();
        if !map.is_empty() {
            map.clear();
            drop(map);
            self.bump_eviction_generation();
        }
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
        self.uploaded_assets.remove_asset(asset_id);
    }

    pub fn clear(&mut self) {
        self.pipelines.clear();
        self.uploaded_assets.clear_assets();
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
        let (profile, target_format, max_samples, memoryless_targets) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
                ore_confirmed_max_samples(&*ctx),
                ore_supports_memoryless_render_targets(&*ctx),
            )
        };

        let sample_count =
            select_model3d_sample_count(max_samples, memoryless_targets, params.width, params.height);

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
                let tail_primitives = params.primitives.get(existing_prims..).unwrap_or(&[]);
                let tail_images = params.images.get(existing_imgs..).unwrap_or(&[]);
                let tail_textures = params.textures.get(existing_texs..).unwrap_or(&[]);
                let existing_base_bytes = assets_map
                    .get(&params.asset_id)
                    .map_or(0u64, |a| a.base_gpu_bytes);
                let delta_bytes = estimate_model_asset_gpu_bytes(tail_primitives, tail_images);
                let total_base_bytes = existing_base_bytes.saturating_add(delta_bytes);
                let single_limit = shared_model3d_cache_limit(true);
                if total_base_bytes > single_limit {
                    return Err(format!(
                        "model3d static GPU cache budget exceeded ({total_base_bytes} > {single_limit} bytes)"
                    ));
                }
                let mut cache_bytes: u64 = assets_map.values().map(|a| a.gpu_bytes).sum();
                if cache_bytes.saturating_add(delta_bytes) > MAX_SHARED_MODEL3D_GPU_CACHE_BYTES {
                    // First reclaim optional `<scene3d>` deformation resources that
                    // `<model3d>` never reads before evicting whole cached assets.
                    let all_ids: Vec<u32> = assets_map.keys().collect();
                    let mut evicted_deform = false;
                    for k in all_ids {
                        if cache_bytes.saturating_add(delta_bytes)
                            <= MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                        {
                            break;
                        }
                        if let Some(asset_entry) = assets_map.get_mut(&k) {
                            let freed = asset_entry
                                .evict_unused_deform_resources(|_| false, |_| false, |_| false);
                            if freed > 0 {
                                cache_bytes = cache_bytes.saturating_sub(freed);
                                evicted_deform = true;
                            }
                        }
                    }
                    if evicted_deform {
                        self.uploaded_assets.bump_eviction_generation();
                    }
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
                            self.uploaded_assets.bump_eviction_generation();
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
                let existing_images = assets_map
                    .get(&params.asset_id)
                    .map_or(&[][..], |e| e.images.as_slice());
                let (new_primitives, new_images, new_textures) = upload_model_asset_slices(
                    &mut *ctx,
                    tail_primitives,
                    tail_images,
                    tail_textures,
                    existing_images,
                    "nux.model3d.vb",
                    "model3d vertex buffer",
                    "nux.model3d.ib",
                    "model3d index buffer",
                )?;
                if needs_full {
                    assets_map.insert(
                        params.asset_id,
                        UploadedModelAsset {
                            primitives: new_primitives,
                            images: new_images,
                            textures: new_textures,
                            shared_deform_bases: CompactU64HashMap::new(),
                            base_gpu_bytes: total_base_bytes,
                            gpu_bytes: total_base_bytes,
                        },
                    );
                } else if let Some(entry) = assets_map.get_mut(&params.asset_id) {
                    entry.primitives.extend(new_primitives);
                    entry.images.extend(new_images);
                    entry.textures.extend(new_textures);
                    entry.base_gpu_bytes = entry.base_gpu_bytes.saturating_add(delta_bytes);
                    entry.gpu_bytes = entry.gpu_bytes.saturating_add(delta_bytes);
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
            ensure_default_pbr_fallbacks(
                &mut *ctx,
                &mut self.fallback_white_tex,
                &mut self.fallback_normal_tex,
                &mut self.fallback_sampler,
                "nux.model3d.fallback_white",
                "nux.model3d.fallback_normal",
            )?;
            let Some((_, fallback_white_view)) = self.fallback_white_tex.as_ref() else {
                return Ok(None);
            };
            let Some((_, fallback_normal_view)) = self.fallback_normal_tex.as_ref() else {
                return Ok(None);
            };
            let Some(fallback_sampler) = self.fallback_sampler.as_ref() else {
                return Ok(None);
            };

            let zero = [0u8; MODEL3D_UBO_BYTE_SIZE];
            ensure_ubo_pool(
                &mut *ctx,
                &mut state.draw_ubos,
                ordered_indices.len(),
                &zero,
                "nux.model3d.globals",
                "model3d UBO",
            )?;
            if state.dynamic_vbs.len() < unique_dyn_streams.len() {
                state
                    .dynamic_vbs
                    .resize_with(unique_dyn_streams.len(), || None);
            }
            for (vb_slot, dyn_bytes) in unique_dyn_streams.iter().enumerate() {
                ensure_sized_ore_buffer(
                    &mut *ctx,
                    &mut state.dynamic_vbs[vb_slot],
                    BufferUsage::vertex,
                    dyn_bytes,
                    false,
                    "nux.model3d.dyn_vb",
                    "model3d dynamic vertex buffer",
                )?;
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
                let [
                    (base_view, base_samp),
                    (mr_view, mr_samp),
                    (em_view, em_samp),
                    (normal_view, normal_samp),
                    (occ_view, occ_samp),
                ] = resolve_pbr_texture_set(
                    Some(uploaded_asset),
                    [
                        draw.base_color_texture,
                        draw.metallic_roughness_texture,
                        draw.emissive_texture,
                        draw.normal_texture,
                        draw.occlusion_texture,
                    ],
                    fallback_white_view,
                    fallback_normal_view,
                    fallback_sampler,
                );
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
                let bg = make_ore_bind_group(
                    &mut *ctx,
                    &pipelines.group0_layout,
                    &ubos,
                    &tex_entries,
                    &samp_entries,
                    "nux.model3d.bg0",
                    "model3d bind group",
                )?;
                groups.push(bg);
            }
            groups
        };

        let (Some(color_target), Some(depth_target)) = (state.color.as_ref(), state.depth.as_ref())
        else {
            return Ok(None);
        };

        let pass_desc = build_color_depth_pass_desc(
            &color_target.view,
            state.msaa_color.as_ref().map(|m| &m.view),
            &depth_target.view,
            ClearColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            },
            MODEL3D_LABEL,
        );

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

pub(crate) fn decode_builtin_verified_artifact(
    asset_id: u32,
    rstb_bytes: &[u8],
    trusted_digests: &[[u8; 32]],
    profile: GpuCanvasShaderProfile,
) -> Result<GpuCanvasShaderArtifact, String> {
    let digest: [u8; 32] = Sha256::digest(rstb_bytes).into();
    let provenance = if trusted_digests.contains(&digest) {
        Some(GpuCanvasShaderProvenance {
            artifact_size: rstb_bytes.len() as u64,
            artifact_sha256: digest,
        })
    } else {
        None
    };
    decode_hook_artifact(asset_id, rstb_bytes, provenance, profile)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn upload_model_asset_slices(
    ctx: &mut dyn ContextApi,
    primitives: &[Model3dMeshPrimitiveData<'_>],
    images: &[Model3dImageData<'_>],
    textures: &[Model3dTextureData],
    existing_images: &[Option<UploadedModelImage>],
    vb_label: &str,
    vb_err: &str,
    ib_label: &str,
    ib_err: &str,
) -> Result<
    (
        Vec<Option<UploadedPrimitive>>,
        Vec<Option<UploadedModelImage>>,
        Vec<Option<UploadedModelTexture>>,
    ),
    String,
> {
    let mut new_primitives = Vec::with_capacity(primitives.len());
    for prim in primitives {
        if prim.vertex_bytes.is_empty() || prim.index_bytes.is_empty() || prim.index_count == 0 {
            new_primitives.push(None);
            continue;
        }
        let vb = make_ore_buffer(
            ctx,
            BufferUsage::vertex,
            prim.vertex_bytes,
            true,
            vb_label,
            vb_err,
        )?;
        let ib = make_ore_buffer(
            ctx,
            BufferUsage::index,
            prim.index_bytes,
            true,
            ib_label,
            ib_err,
        )?;
        new_primitives.push(Some(UploadedPrimitive {
            vertex_buffer: vb,
            index_buffer: ib,
            index_count: prim.index_count,
            deform: None,
        }));
    }

    let mut new_images = Vec::with_capacity(images.len());
    for img in images {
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
            Some(upload_rgba_texture_with_mipmaps(ctx, *img)?)
        };
        new_images.push(uploaded_img);
    }

    let existing_img_count = existing_images.len();
    let mut new_textures = Vec::with_capacity(textures.len());
    for tex in textures {
        let has_img = if tex.image_index < existing_img_count {
            existing_images
                .get(tex.image_index)
                .is_some_and(Option::is_some)
        } else {
            new_images
                .get(tex.image_index - existing_img_count)
                .is_some_and(Option::is_some)
        };
        let uploaded_tex = if has_img {
            Some(UploadedModelTexture {
                image_index: tex.image_index,
                sampler: make_model3d_sampler(ctx, tex.sampler)?,
            })
        } else {
            None
        };
        new_textures.push(uploaded_tex);
    }
    Ok((new_primitives, new_images, new_textures))
}

pub(crate) fn ensure_default_pbr_fallbacks(
    ctx: &mut dyn ContextApi,
    white: &mut Option<(AnyResourceHandle, AnyResourceHandle)>,
    normal: &mut Option<(AnyResourceHandle, AnyResourceHandle)>,
    sampler: &mut Option<AnyResourceHandle>,
    white_label: &str,
    normal_label: &str,
) -> Result<(), String> {
    if white.is_none() {
        *white = Some(make_solid_1x1_texture(
            ctx,
            [255, 255, 255, 255],
            white_label,
        )?);
    }
    if normal.is_none() {
        *normal = Some(make_solid_1x1_texture(
            ctx,
            [128, 128, 255, 255],
            normal_label,
        )?);
    }
    if sampler.is_none() {
        *sampler = Some(make_model3d_sampler(
            ctx,
            Model3dSamplerSpec {
                mipmap_filter: None,
                ..Model3dSamplerSpec::default()
            },
        )?);
    }
    Ok(())
}

pub(crate) fn resolve_pbr_texture<'a>(
    asset: Option<&'a UploadedModelAsset>,
    idx: Option<usize>,
    fallback_view: &'a AnyResourceHandle,
    fallback_sampler: &'a AnyResourceHandle,
) -> (&'a AnyResourceHandle, &'a AnyResourceHandle) {
    if let Some(asset) = asset
        && let Some(t) = idx
            .and_then(|i| asset.textures.get(i))
            .and_then(|o| o.as_ref())
        && let Some(img) = asset.images.get(t.image_index).and_then(|o| o.as_ref())
    {
        (&img.view, &t.sampler)
    } else {
        (fallback_view, fallback_sampler)
    }
}

pub(crate) fn resolve_pbr_texture_set<'a>(
    asset: Option<&'a UploadedModelAsset>,
    indices: [Option<usize>; 5],
    fallback_white: &'a AnyResourceHandle,
    fallback_normal: &'a AnyResourceHandle,
    fallback_sampler: &'a AnyResourceHandle,
) -> [(&'a AnyResourceHandle, &'a AnyResourceHandle); 5] {
    [
        resolve_pbr_texture(asset, indices[0], fallback_white, fallback_sampler),
        resolve_pbr_texture(asset, indices[1], fallback_white, fallback_sampler),
        resolve_pbr_texture(asset, indices[2], fallback_white, fallback_sampler),
        resolve_pbr_texture(asset, indices[3], fallback_normal, fallback_sampler),
        resolve_pbr_texture(asset, indices[4], fallback_white, fallback_sampler),
    ]
}

pub(crate) fn build_color_depth_pass_desc<'a>(
    color_view: &'a AnyResourceHandle,
    msaa_view: Option<&'a AnyResourceHandle>,
    depth_view: &'a AnyResourceHandle,
    clear_color: ClearColor,
    label: &'a str,
) -> RenderPassDesc<'a> {
    let mut pass_desc = RenderPassDesc {
        colorCount: 1,
        depthStencil: DepthStencilAttachment {
            view: Some(depth_view),
            depthLoadOp: LoadOp::clear,
            depthStoreOp: StoreOp::discard,
            depthClearValue: 1.0,
            stencilLoadOp: LoadOp::clear,
            stencilStoreOp: StoreOp::discard,
            stencilClearValue: 0,
        },
        label: Some(label),
        ..RenderPassDesc::default()
    };
    pass_desc.colorAttachments[0] = ColorAttachment {
        view: Some(msaa_view.unwrap_or(color_view)),
        resolveTarget: msaa_view.map(|_| color_view),
        loadOp: LoadOp::clear,
        storeOp: if msaa_view.is_some() {
            StoreOp::discard
        } else {
            StoreOp::store
        },
        clearColor: clear_color,
    };
    pass_desc
}

pub(crate) fn pbr_vertex_attributes() -> [VertexAttribute; 5] {
    [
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
    ]
}

/// Decodes the built-in `model3d_pbr.rstb` artifact. Native Metal/Vulkan
/// provenance is granted ONLY when `rstb_bytes` matches the exact embedded
/// `BUILTIN_MODEL3D_PBR_SHA256` digest.
pub fn decode_builtin_pbr_artifact(
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
) -> Result<GpuCanvasShaderArtifact, String> {
    decode_builtin_verified_artifact(
        MODEL3D_SHADER_ASSET_ID,
        rstb_bytes,
        &[
            BUILTIN_MODEL3D_PBR_SHA256,
            BUILTIN_MODEL3D_PBR_APPLE_METAL_SHA256,
            BUILTIN_MODEL3D_PBR_ANDROID_VULKAN_SHA256,
        ],
        profile,
    )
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

/// Maximum anisotropic filtering tap count enabled on trilinear 3D texture
/// samplers (`Linear` min/mag/mipmap) when supported by the active ORE backend.
pub(crate) const MODEL3D_TRILINEAR_MAX_ANISOTROPY: u32 = 8;

fn sampler_desc_for_spec(
    spec: Model3dSamplerSpec,
    anisotropic_filtering: bool,
) -> SamplerDesc<'static> {
    let (mipmap_filter, max_lod) = match spec.mipmap_filter {
        Some(filter) => (map_filter_mode(filter), 32.0),
        None => (Filter::nearest, 0.0),
    };
    // Metal/WebGPU require all three filters to be Linear whenever maxAnisotropy > 1.
    let is_trilinear = spec.min_filter == Model3dFilterMode::Linear
        && spec.mag_filter == Model3dFilterMode::Linear
        && spec.mipmap_filter == Some(Model3dFilterMode::Linear);
    let max_anisotropy = if anisotropic_filtering && is_trilinear {
        MODEL3D_TRILINEAR_MAX_ANISOTROPY
    } else {
        1
    };
    SamplerDesc {
        minFilter: map_filter_mode(spec.min_filter),
        magFilter: map_filter_mode(spec.mag_filter),
        mipmapFilter: mipmap_filter,
        wrapU: map_wrap_mode(spec.wrap_u),
        wrapV: map_wrap_mode(spec.wrap_v),
        maxLod: max_lod,
        maxAnisotropy: max_anisotropy,
        ..SamplerDesc::default()
    }
}

pub(crate) fn make_model3d_sampler(
    ctx: &mut dyn ContextApi,
    spec: Model3dSamplerSpec,
) -> Result<AnyResourceHandle, String> {
    ctx.clearLastError();
    let allow_anisotropy = !ctx.featuresKnown() || ctx.features().anisotropicFiltering;
    let desc = sampler_desc_for_spec(spec, allow_anisotropy);
    ctx.makeSampler(&desc)
        .ok_or_else(|| format!("model3d sampler failed: {}", ctx.lastError()))
}

fn sort_pass_draw_indices(draws: &[Model3dPassDraw<'_>]) -> Vec<usize> {
    let mut ordered: Vec<usize> = (0..draws.len()).collect();
    crate::compact_sort::sort_by(&mut ordered, |&a, &b| {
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
    let mut interner = SliceSlotInterner::new();
    let mut draw_slots: Vec<Option<usize>> = Vec::with_capacity(ordered_indices.len());
    for &draw_idx in ordered_indices {
        let slot = if let Some(dyn_bytes) = draws[draw_idx].dynamic_vertex_bytes
            && !dyn_bytes.is_empty()
        {
            Some(interner.intern(dyn_bytes))
        } else {
            None
        };
        draw_slots.push(slot);
    }
    (interner.into_unique(), draw_slots)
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
        .ok_or_else(|| format!("{label} texture failed: {}", ctx.lastError()))?;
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
    .map_err(|e| format!("{label} texture upload failed: {e:?}"))?;
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            mipCount: 1,
            ..TextureViewDesc::default()
        })
        .ok_or_else(|| format!("{label} texture view failed: {}", ctx.lastError()))?;
    Ok((tex, view))
}

/// Allocates or reuses a resident (non-transient) single-sample `depth32float`
/// target (used by directional shadow passes).
pub(crate) fn ensure_depth_target(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<RetainedDepthTarget>,
    width: u32,
    height: u32,
) -> Result<(), String> {
    ensure_depth_target_msaa_with_transient(ctx, slot, width, height, 1, false)
}

/// Allocates or reuses a single-pass transient `depth32float` target for
/// `<model3d>` / `<scene3d>` main passes (`LoadOp::clear` + `StoreOp::discard`,
/// never sampled). Uses tile-only `MTLStorageMode::Memoryless` on Apple TBDR
/// GPUs and falls back to `Private` on non-TBDR backends.
pub(crate) fn ensure_depth_target_msaa(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<RetainedDepthTarget>,
    width: u32,
    height: u32,
    sample_count: u32,
) -> Result<(), String> {
    ensure_depth_target_msaa_with_transient(ctx, slot, width, height, sample_count, true)
}

fn ensure_depth_target_msaa_with_transient(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<RetainedDepthTarget>,
    width: u32,
    height: u32,
    sample_count: u32,
    transient: bool,
) -> Result<(), String> {
    let samples = sample_count.max(1);
    if slot.as_ref().is_some_and(|d| {
        d.width == width
            && d.height == height
            && d.sample_count == samples
            && d.transient == transient
    }) {
        return Ok(());
    }
    let (tex, view) = make_render_target_texture_and_view(
        ctx,
        width,
        height,
        TextureFormat::depth32float,
        samples,
        TextureAspect::depthOnly,
        transient,
        "nux.model3d.depth",
        "model3d depth texture",
        "model3d depth view",
    )?;
    *slot = Some(RetainedDepthTarget {
        _texture: tex,
        view,
        width,
        height,
        sample_count: samples,
        transient,
    });
    Ok(())
}

/// Allocates or reuses a single-pass transient MSAA color attachment resolved
/// via `MultisampleResolve` (`LoadOp::clear` + `StoreOp::discard`, never
/// sampled). Uses tile-only `MTLStorageMode::Memoryless` on Apple TBDR GPUs.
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
    let (tex, view) = make_render_target_texture_and_view(
        ctx,
        width,
        height,
        format,
        samples,
        TextureAspect::all,
        true,
        label,
        &format!("{label} texture"),
        &format!("{label} view"),
    )?;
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
    let attrs = pbr_vertex_attributes();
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

    let mut variants = Vec::with_capacity(8);
    for idx in 0..8usize {
        let alpha_blend = (idx & 4) != 0;
        let double_sided = (idx & 2) != 0;
        let winding = if (idx & 1) != 0 {
            FaceWinding::clockwise
        } else {
            FaceWinding::counterClockwise
        };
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
        let pipe = ctx
            .makePipeline(&desc, Some(&mut error))
            .ok_or_else(|| format!("model3d PBR pipeline failed: {error}"))?;
        variants.push(pipe);
    }

    Ok(CompiledPbrPipelines {
        _shader: shader,
        group0_layout,
        variants,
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
        let non_mip = sampler_desc_for_spec(
            Model3dSamplerSpec {
                wrap_u: Model3dAddressMode::ClampToEdge,
                wrap_v: Model3dAddressMode::MirroredRepeat,
                min_filter: Model3dFilterMode::Nearest,
                mag_filter: Model3dFilterMode::Linear,
                mipmap_filter: None,
            },
            true,
        );
        assert!(matches!(non_mip.minFilter, Filter::nearest));
        assert!(matches!(non_mip.magFilter, Filter::linear));
        assert!(matches!(non_mip.mipmapFilter, Filter::nearest));
        assert_eq!(non_mip.maxLod, 0.0);
        assert_eq!(non_mip.maxAnisotropy, 1);
        assert!(matches!(non_mip.wrapU, WrapMode::clampToEdge));
        assert!(matches!(non_mip.wrapV, WrapMode::mirrorRepeat));

        let linear_non_mip = sampler_desc_for_spec(
            Model3dSamplerSpec {
                min_filter: Model3dFilterMode::Linear,
                mag_filter: Model3dFilterMode::Linear,
                mipmap_filter: None,
                ..Model3dSamplerSpec::default()
            },
            true,
        );
        assert_eq!(linear_non_mip.maxLod, 0.0);
        assert_eq!(
            linear_non_mip.maxAnisotropy, 1,
            "non-mipmapped linear samplers map mipmapFilter=Nearest and must stay at 1x"
        );

        let trilinear_spec = Model3dSamplerSpec {
            wrap_u: Model3dAddressMode::Repeat,
            wrap_v: Model3dAddressMode::Repeat,
            min_filter: Model3dFilterMode::Linear,
            mag_filter: Model3dFilterMode::Linear,
            mipmap_filter: Some(Model3dFilterMode::Linear),
        };
        let trilinear = sampler_desc_for_spec(trilinear_spec, true);
        assert!(matches!(trilinear.minFilter, Filter::linear));
        assert!(matches!(trilinear.magFilter, Filter::linear));
        assert!(matches!(trilinear.mipmapFilter, Filter::linear));
        assert_eq!(trilinear.maxLod, 32.0);
        assert_eq!(trilinear.maxAnisotropy, MODEL3D_TRILINEAR_MAX_ANISOTROPY);
        assert_eq!(trilinear.maxAnisotropy, 8);
        let mut guard_err = String::new();
        assert!(
            nux_ore_metal::script_guards::validateSamplerDesc(
                None,
                &trilinear,
                Some(&mut guard_err)
            ),
            "trilinear 8x sampler must satisfy ORE sampler guards: {guard_err}"
        );

        let trilinear_no_aniso = sampler_desc_for_spec(trilinear_spec, false);
        assert_eq!(
            trilinear_no_aniso.maxAnisotropy, 1,
            "trilinear sampler must degrade to 1x when backend lacks anisotropicFiltering"
        );

        let nearest_mip_linear = sampler_desc_for_spec(
            Model3dSamplerSpec {
                min_filter: Model3dFilterMode::Nearest,
                mag_filter: Model3dFilterMode::Nearest,
                mipmap_filter: Some(Model3dFilterMode::Linear),
                ..Model3dSamplerSpec::default()
            },
            true,
        );
        assert!(matches!(nearest_mip_linear.minFilter, Filter::nearest));
        assert!(matches!(nearest_mip_linear.mipmapFilter, Filter::linear));
        assert_eq!(nearest_mip_linear.maxLod, 32.0);
        assert_eq!(nearest_mip_linear.maxAnisotropy, 1);

        let linear_mip_nearest = sampler_desc_for_spec(
            Model3dSamplerSpec {
                min_filter: Model3dFilterMode::Linear,
                mag_filter: Model3dFilterMode::Linear,
                mipmap_filter: Some(Model3dFilterMode::Nearest),
                ..Model3dSamplerSpec::default()
            },
            true,
        );
        assert!(matches!(linear_mip_nearest.minFilter, Filter::linear));
        assert!(matches!(linear_mip_nearest.mipmapFilter, Filter::nearest));
        assert_eq!(linear_mip_nearest.maxLod, 32.0);
        assert_eq!(linear_mip_nearest.maxAnisotropy, 1);

        for mixed in [
            Model3dSamplerSpec {
                min_filter: Model3dFilterMode::Linear,
                mag_filter: Model3dFilterMode::Nearest,
                mipmap_filter: Some(Model3dFilterMode::Linear),
                ..Model3dSamplerSpec::default()
            },
            Model3dSamplerSpec {
                min_filter: Model3dFilterMode::Nearest,
                mag_filter: Model3dFilterMode::Linear,
                mipmap_filter: Some(Model3dFilterMode::Linear),
                ..Model3dSamplerSpec::default()
            },
        ] {
            let desc = sampler_desc_for_spec(mixed, true);
            assert_eq!(
                desc.maxAnisotropy, 1,
                "mixed nearest/linear sampler must keep maxAnisotropy=1 for WebGPU/Metal legality"
            );
            assert!(nux_ore_metal::script_guards::validateSamplerDesc(
                None, &desc, None
            ));
        }
    }

    #[test]
    fn make_model3d_sampler_respects_context_anisotropy_feature_flag() {
        use nux_ore_metal::context::{Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredSampler;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
            SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::ffi::c_void;

        struct RecordingSamplerContext {
            base: Context,
            features_known: bool,
            recorded_max_anisotropy: Vec<u32>,
        }

        impl RecordingSamplerContext {
            fn new(features_known: bool, anisotropic_filtering: bool) -> Self {
                let mut features = Features::default();
                features.anisotropicFiltering = anisotropic_filtering;
                Self {
                    base: nux_ore_metal::new_context_backend_base(features, None),
                    features_known,
                    recorded_max_anisotropy: Vec::new(),
                }
            }
        }

        impl ContextApi for RecordingSamplerContext {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn featuresKnown(&self) -> bool {
                self.features_known
            }
            fn features(&self) -> Features {
                self.base.features()
            }
            fn lastError(&self) -> String {
                self.base.lastError()
            }
            fn clearLastError(&self) {
                self.base.clearLastError();
            }
            fn setLastError(&self, message: &str) {
                self.base.setLastError(message);
            }
            fn makeBuffer(&mut self, _: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTexture(&mut self, _: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTextureViewImpl(
                &mut self,
                _: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makeSampler(&mut self, desc: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let mut guard_err = String::new();
                assert!(
                    nux_ore_metal::script_guards::validateSamplerDesc(
                        Some(self),
                        desc,
                        Some(&mut guard_err)
                    ),
                    "sampler failed ORE guard: {guard_err}"
                );
                self.recorded_max_anisotropy.push(desc.maxAnisotropy);
                Some(ResourceHandle::new(None, DeferredSampler::new(0, 0, None, None)).erase())
            }
            fn makeShaderModule(&mut self, _: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeBindGroupLayout(
                &mut self,
                _: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makePipeline(
                &mut self,
                _: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn makeBindGroup(&mut self, _: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                None
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::msl
            }
            fn canvasTargetFormat(&self) -> TextureFormat {
                TextureFormat::bgra8unorm
            }
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                None
            }
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
        }

        let trilinear = Model3dSamplerSpec::default();
        let nearest = Model3dSamplerSpec {
            min_filter: Model3dFilterMode::Nearest,
            mag_filter: Model3dFilterMode::Nearest,
            mipmap_filter: None,
            ..Model3dSamplerSpec::default()
        };

        // Backend with known anisotropicFiltering=true enables 8x on trilinear only.
        let mut supported = RecordingSamplerContext::new(true, true);
        assert!(make_model3d_sampler(&mut supported, trilinear).is_ok());
        assert!(make_model3d_sampler(&mut supported, nearest).is_ok());
        assert_eq!(supported.recorded_max_anisotropy, vec![8, 1]);

        // Backend with known anisotropicFiltering=false stays at 1x on trilinear too.
        let mut unsupported = RecordingSamplerContext::new(true, false);
        assert!(make_model3d_sampler(&mut unsupported, trilinear).is_ok());
        assert!(make_model3d_sampler(&mut unsupported, nearest).is_ok());
        assert_eq!(unsupported.recorded_max_anisotropy, vec![1, 1]);

        // Deferred pre-replay context (!featuresKnown) records 8x for trilinear;
        // each concrete replay backend clamps/gates anisotropy safely.
        let mut deferred = RecordingSamplerContext::new(false, false);
        assert!(make_model3d_sampler(&mut deferred, trilinear).is_ok());
        assert!(make_model3d_sampler(&mut deferred, nearest).is_ok());
        assert_eq!(deferred.recorded_max_anisotropy, vec![8, 1]);
    }

    #[test]
    fn builtin_pbr_shaders_compile_specular_aa_and_preserve_monotonic_ggx() {
        // Verify both built-in PBR shader artifacts emit Tokuyoshi & Kaplanyan
        // specular AA + rough-surface Fresnel across WGSL, MSL, and GLSL.
        for (name, raw, is_scene3d) in [
            ("model3d_pbr.rstb", nux_model3d::RAW_MODEL3D_PBR_RSTB, false),
            ("scene3d_pbr.rstb", nux_model3d::RAW_SCENE3D_PBR_RSTB, true),
        ] {
            for (profile, expected_deriv) in [
                (GpuCanvasShaderProfile::WebGpu, "dpdx"),
                (GpuCanvasShaderProfile::WebGl2, "dFdx"),
                (GpuCanvasShaderProfile::TrustedAppleMetal, "dfdx"),
            ] {
                let art = if is_scene3d {
                    crate::scene3d_runner::decode_builtin_scene3d_pbr_artifact(raw, profile)
                } else {
                    decode_builtin_pbr_artifact(raw, profile)
                }
                .unwrap_or_else(|e| panic!("{name} failed to decode on {profile:?}: {e}"));
                let src = match &art {
                    GpuCanvasShaderArtifact::WebGpu(shader) => shader.source.as_str(),
                    GpuCanvasShaderArtifact::WebGl2(shader) => {
                        let frag_idx = shader
                            .entries
                            .iter()
                            .position(|e| e.stage == GpuCanvasShaderStage::Fragment)
                            .expect("WebGL2 PBR shader must include fragment entry");
                        shader
                            .source_for_entry(frag_idx)
                            .expect("WebGL2 PBR fragment source")
                    }
                    GpuCanvasShaderArtifact::TrustedAppleMetal(shader) => shader.source(),
                    GpuCanvasShaderArtifact::TrustedVulkanSpirV(_) => unreachable!(),
                };
                assert!(
                    src.contains("filter_roughness"),
                    "{name} {profile:?} missing filter_roughness"
                );
                assert!(
                    src.contains("schlick_fresnel_roughness"),
                    "{name} {profile:?} missing schlick_fresnel_roughness"
                );
                assert!(
                    src.contains(expected_deriv),
                    "{name} {profile:?} missing screen-space derivative `{expected_deriv}`"
                );
                if profile == GpuCanvasShaderProfile::WebGpu {
                    // Assert the exact WGSL math bodies baked into the artifact so reverting
                    // the monotonic GGX denominator, alpha^2 specular AA kernel, tangent-frame
                    // gating, or rough-surface Fresnel immediately fails this test.
                    let expected_ggx = "\
fn ggx_distribution(ndoth: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let d = (ndoth * ndoth) * (a2 - 1.0) + 1.0;
    return a2 / max(3.14159265 * d * d, 1e-12);
}";
                    let expected_filter = "\
fn filter_roughness(
    base_roughness: f32,
    dndu: vec3<f32>,
    dndv: vec3<f32>,
    dmn_du: vec3<f32>,
    dmn_dv: vec3<f32>,
    normal_map_applied: bool,
) -> f32 {
    let geom_var = dot(dndu, dndu) + dot(dndv, dndv);
    let map_var = select(0.0, dot(dmn_du, dmn_du) + dot(dmn_dv, dmn_dv), normal_map_applied);
    let variance = max(0.15 * (geom_var + map_var), 0.0);
    let kernel_roughness2 = clamp(2.0 * variance, 0.0, 0.18);
    let r = clamp(base_roughness, 0.05, 1.0);
    let alpha = r * r;
    let filtered_alpha2 = clamp(alpha * alpha + kernel_roughness2, 6.25e-6, 1.0);
    return sqrt(sqrt(filtered_alpha2));
}";
                    let expected_fresnel_rough = "\
fn schlick_fresnel_roughness(cos_theta: f32, f0: vec3<f32>, roughness: f32) -> vec3<f32> {
    let t = clamp(1.0 - cos_theta, 0.0, 1.0);
    let t2 = t * t;
    let f90 = max(vec3<f32>(1.0 - roughness), f0);
    return f0 + (f90 - f0) * (t2 * t2 * t);
}";
                    assert!(
                        src.contains(expected_ggx),
                        "{name} WGSL ggx_distribution diverged from monotonic formula"
                    );
                    assert!(
                        src.contains(expected_filter),
                        "{name} WGSL filter_roughness diverged from expected Tokuyoshi-Kaplanyan implementation"
                    );
                    assert!(
                        src.contains(expected_fresnel_rough),
                        "{name} WGSL schlick_fresnel_roughness diverged from expected implementation"
                    );
                    assert!(
                        src.contains("let normal_map_applied = perturbed.w > 0.5;"),
                        "{name} WGSL must gate normal-map variance on tangent-frame validity"
                    );
                    let geom_deriv_pos = src
                        .rfind("dpdy(n_geom_sided)")
                        .expect("WGSL must compute dpdy(n_geom_sided)");
                    let map_deriv_pos = src
                        .rfind("dpdy(map_n)")
                        .expect("WGSL must compute dpdy(map_n)");
                    let discard_pos = src.find("discard;").expect("WGSL must retain mask discard");
                    let perturb_call_pos = src
                        .rfind("perturb_normal(")
                        .expect("WGSL must call perturb_normal in fs_main");
                    assert!(
                        geom_deriv_pos < discard_pos && map_deriv_pos < discard_pos,
                        "{name} WGSL must compute normal derivatives in uniform control flow before discard"
                    );
                    assert!(
                        geom_deriv_pos < perturb_call_pos && map_deriv_pos < perturb_call_pos,
                        "{name} WGSL must compute first-order normal derivatives before perturb_normal (no higher-order derivatives)"
                    );
                }
            }
            let spv = if is_scene3d {
                crate::scene3d_runner::decode_builtin_scene3d_pbr_artifact(
                    raw,
                    GpuCanvasShaderProfile::TrustedVulkanSpirV,
                )
            } else {
                decode_builtin_pbr_artifact(raw, GpuCanvasShaderProfile::TrustedVulkanSpirV)
            }
            .unwrap_or_else(|e| panic!("{name} failed to decode Vulkan SPIR-V: {e}"));
            match spv {
                GpuCanvasShaderArtifact::TrustedVulkanSpirV(shader) => {
                    assert!(!shader.code().is_empty(), "{name} SPIR-V must be non-empty");
                }
                other => panic!("expected TrustedVulkanSpirV, got {other:?}"),
            }
        }

        // Verify numerical properties of the exact WGSL formulas locked above.
        let filter_roughness = |base_r: f32,
                                dndu: [f32; 3],
                                dndv: [f32; 3],
                                dmn_du: [f32; 3],
                                dmn_dv: [f32; 3],
                                normal_map_applied: bool|
         -> f32 {
            let dot = |a: [f32; 3]| a[0] * a[0] + a[1] * a[1] + a[2] * a[2];
            let geom_var = dot(dndu) + dot(dndv);
            let map_var = if normal_map_applied {
                dot(dmn_du) + dot(dmn_dv)
            } else {
                0.0
            };
            let variance = (0.15f32 * (geom_var + map_var)).max(0.0);
            let kernel_roughness2 = (2.0f32 * variance).clamp(0.0, 0.18);
            let r = base_r.clamp(0.05, 1.0);
            let alpha = r * r;
            let filtered_alpha2 = (alpha * alpha + kernel_roughness2).clamp(6.25e-6, 1.0);
            filtered_alpha2.sqrt().sqrt()
        };
        let ggx_peak = |r: f32| -> f32 {
            let a = r * r;
            let a2 = a * a;
            a2 / (std::f32::consts::PI * a2 * a2).max(1e-12)
        };

        // 1. Flat surface (zero normal & normal-map derivatives) leaves roughness unchanged,
        //    and degenerate tangent frames (`normal_map_applied = false`) ignore map variance.
        for r in [0.05f32, 0.06, 0.14, 0.35, 0.70, 1.0] {
            let out = filter_roughness(r, [0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3], true);
            assert!(
                (out - r).abs() < 1e-6,
                "flat surface roughness {r} drifted to {out}"
            );
            let out_unapplied =
                filter_roughness(r, [0.0; 3], [0.0; 3], [1.0, 0.0, 0.0], [0.0; 3], false);
            assert!(
                (out_unapplied - r).abs() < 1e-6,
                "degenerate tangent frame must ignore normal-map variance: {r} -> {out_unapplied}"
            );
        }

        // 2. Peak GGX strictly decreases as roughness increases across [0.05, 1.0].
        let mut prev_peak = f32::INFINITY;
        for step in 5..=100 {
            let r = (step as f32) * 0.01;
            let peak = ggx_peak(r);
            assert!(peak.is_finite() && peak > 0.0);
            assert!(
                peak < prev_peak,
                "ggx_distribution peak must decrease monotonically: r={r}, peak={peak}, prev={prev_peak}"
            );
            prev_peak = peak;
        }

        // 3. Sub-pixel normal or applied normal-map spikes on glossy surfaces (r=0.06) are crushed
        //    by >4000x and kernel variance saturates cleanly at 0.18 with no NaN.
        let r_flat = filter_roughness(0.06, [0.0; 3], [0.0; 3], [0.0; 3], [0.0; 3], true);
        let r_spike = filter_roughness(0.06, [0.5, 0.0, 0.0], [0.0; 3], [0.0; 3], [0.0; 3], true);
        let r_map_spike =
            filter_roughness(0.06, [0.0; 3], [0.0; 3], [0.5, 0.0, 0.0], [0.0; 3], true);
        let r_seam = filter_roughness(
            0.06,
            [1.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0; 3],
            [0.0; 3],
            true,
        );
        let r_huge = filter_roughness(
            0.06,
            [100.0, 0.0, 0.0],
            [0.0, 100.0, 0.0],
            [100.0, 0.0, 0.0],
            [0.0, 100.0, 0.0],
            true,
        );
        assert!(r_spike > 0.50 && r_spike < 0.55, "r_spike={r_spike}");
        assert!(
            (r_spike - r_map_spike).abs() < 1e-6,
            "tangent-space normal-map variance must filter identically to geometric variance"
        );
        assert!(r_seam > 0.64 && r_seam < 0.66, "r_seam={r_seam}");
        assert!(
            (r_seam - r_huge).abs() < 1e-6,
            "variance kernel must clamp at 0.18"
        );
        assert!(
            ggx_peak(r_flat) / ggx_peak(r_spike) > 4000.0,
            "specular AA must crush sub-pixel GGX firefly spikes"
        );

        // 4. Matte surfaces (r=0.70) barely change under normal curvature.
        let r_matte_curved =
            filter_roughness(0.70, [0.1, 0.0, 0.0], [0.0; 3], [0.0; 3], [0.0; 3], true);
        assert!(
            (r_matte_curved - 0.70).abs() < 0.003,
            "matte surface shifted too much: {r_matte_curved}"
        );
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

    #[test]
    fn execute_pass_mixed_grow_shrink_tail_does_not_panic() {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, RawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderImageSizeState,
            RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::context::{Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBuffer, DeferredSampler, DeferredTexture,
            DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
            SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::ffi::c_void;

        #[derive(Clone)]
        struct StubRenderImage {
            size_state: RenderImageSizeState,
            identity: Rc<()>,
            width: u32,
            height: u32,
        }

        impl RenderImage for StubRenderImage {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size_state
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(self.clone())
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.identity) as usize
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

        struct StubRenderCanvas {
            width: u32,
            height: u32,
            image: Rc<dyn RenderImage>,
        }

        impl RenderCanvas for StubRenderCanvas {
            fn width(&self) -> u32 {
                self.width
            }
            fn height(&self) -> u32 {
                self.height
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.image)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
        }

        struct StubOreContext {
            base: Context,
        }

        impl StubOreContext {
            fn new() -> Self {
                Self {
                    base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                }
            }
        }

        impl ContextApi for StubOreContext {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn features(&self) -> Features {
                self.base.features()
            }
            fn lastError(&self) -> String {
                self.base.lastError()
            }
            fn clearLastError(&self) {
                self.base.clearLastError();
            }
            fn setLastError(&self, message: &str) {
                self.base.setLastError(message);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        DeferredBuffer::new(0, 0, None, None, desc.size, desc.usage),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(0, 0, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(0, 0, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                Some(ResourceHandle::new(None, DeferredSampler::new(0, 0, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut module = nux_ore_metal::new_shader_module_backend_base();
                module.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, module).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                _: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new(None, nux_ore_metal::new_bind_group_layout_backend_base())
                        .erase(),
                )
            }
            fn makePipeline(
                &mut self,
                desc: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                let base = nux_ore_metal::new_pipeline_backend_base_without_manager(desc)?;
                Some(ResourceHandle::new(None, base).erase())
            }
            fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(0, 0, None, None, desc))
                        .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                None
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            0,
                            0,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
        }

        struct StubOreFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }

        impl Factory for StubOreFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                Ok(Box::new(StubRenderCanvas {
                    width,
                    height,
                    image: Rc::new(StubRenderImage {
                        size_state: RenderImageSizeState::default(),
                        identity: Rc::new(()),
                        width,
                        height,
                    }),
                }))
            }
            fn make_render_buffer(
                &mut self,
                buffer_type: RenderBufferType,
                flags: RenderBufferFlags,
                size_in_bytes: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner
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
                self.inner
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
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(
                &mut self,
                raw_path: RawPath,
                fill_rule: FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(raw_path, fill_rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                data: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(data)
            }
        }

        let ore: OreContextHandle = Rc::new(RefCell::new(StubOreContext::new()));
        let mut factory = StubOreFactory {
            inner: NullFactory::new(),
            ore,
        };
        let mut cache = Model3dGpuCache::new();
        let mut state = Model3dSurfaceState::default();

        let vb = [0u8; MODEL3D_VERTEX_STRIDE as usize * 3];
        let ib = [0u8; 12];
        let prim = || Model3dMeshPrimitiveData {
            vertex_bytes: &vb,
            index_bytes: &ib,
            index_count: 3,
            deform: None,
        };
        let px = [255u8, 128, 64, 255];
        let img = || Model3dImageData {
            width: 1,
            height: 1,
            rgba_pixels: &px,
        };
        let tex = |image_index: usize| Model3dTextureData {
            image_index,
            sampler: Model3dSamplerSpec::default(),
        };
        let ubo = [0u8; MODEL3D_UBO_BYTE_SIZE];
        let draws = [Model3dPassDraw {
            primitive_index: 0,
            ubo_bytes: &ubo,
            alpha_blend: false,
            double_sided: false,
            mirrored: false,
            sort_depth: 0.0,
            dynamic_vertex_bytes: None,
            base_color_texture: Some(0),
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
        }];
        let asset_id = 77;
        let pbr = nux_model3d::RAW_MODEL3D_PBR_RSTB;

        let run_pass = |cache: &mut Model3dGpuCache,
                        factory: &mut StubOreFactory,
                        state: &mut Model3dSurfaceState,
                        primitives: &[Model3dMeshPrimitiveData<'_>],
                        images: &[Model3dImageData<'_>],
                        textures: &[Model3dTextureData]| {
            let params = Model3dPassParams {
                asset_id,
                pbr_shader_rstb: pbr,
                primitives,
                images,
                textures,
                draws: &draws,
                width: 8,
                height: 8,
            };
            let res = cache.execute_pass(factory, state, &params);
            assert!(
                matches!(res, Ok(Some(_))),
                "execute_pass should succeed: {:?}",
                res.err()
            );
            let map = cache.uploaded_assets.0.borrow();
            let entry = map.get(&asset_id);
            assert!(entry.is_some(), "cached asset entry must exist");
            entry.map_or((0, 0, 0, 0), |e| {
                (
                    e.primitives.len(),
                    e.images.len(),
                    e.textures.len(),
                    e.gpu_bytes,
                )
            })
        };

        let prim_bytes = (vb.len() + ib.len()) as u64;
        let img_bytes = px.len() as u64;

        // Seed cache with 2 primitives, 2 images, 2 textures.
        let p2 = [prim(), prim()];
        let i2 = [img(), img()];
        let t2 = [tex(0), tex(1)];
        assert_eq!(
            run_pass(&mut cache, &mut factory, &mut state, &p2, &i2, &t2),
            (2, 2, 2, prim_bytes * 2 + img_bytes * 2)
        );

        // Grow images (2 -> 3) while primitives (2 -> 1) and textures (2 -> 1) shrink.
        // Retained primitives must stay counted in `gpu_bytes`.
        let p1 = [prim()];
        let i3 = [img(), img(), img()];
        let t1 = [tex(0)];
        assert_eq!(
            run_pass(&mut cache, &mut factory, &mut state, &p1, &i3, &t1),
            (2, 3, 2, prim_bytes * 2 + img_bytes * 3)
        );

        // Grow primitives (2 -> 3) while images (3 -> 1) and textures (2 -> 0) shrink.
        // Retained images must stay counted in `gpu_bytes`.
        let p3 = [prim(), prim(), prim()];
        let i1 = [img()];
        assert_eq!(
            run_pass(&mut cache, &mut factory, &mut state, &p3, &i1, &[]),
            (3, 3, 2, prim_bytes * 3 + img_bytes * 3)
        );

        // Grow textures (2 -> 3) while primitives (3 -> 1) and images (3 -> 1) shrink.
        // Retained primitives and images must stay counted in `gpu_bytes`.
        let t3 = [tex(0), tex(1), tex(2)];
        assert_eq!(
            run_pass(&mut cache, &mut factory, &mut state, &p1, &i1, &t3),
            (3, 3, 3, prim_bytes * 3 + img_bytes * 3)
        );

        // Every uploaded slot across primitives, images, and textures must be populated.
        {
            let map = cache.uploaded_assets.0.borrow();
            assert!(map.get(&asset_id).is_some_and(|uploaded| {
                uploaded.primitives.iter().all(Option::is_some)
                    && uploaded.images.iter().all(Option::is_some)
                    && uploaded.textures.iter().all(Option::is_some)
            }));
        }

        // Shrinking primitives must not allow a new image tail to bypass the
        // single-asset GPU cache limit when retained allocations are already at cap.
        if let Some(entry) = cache.uploaded_assets.0.borrow_mut().get_mut(&asset_id) {
            entry.gpu_bytes = MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES;
        }
        let i4 = [img(), img(), img(), img()];
        let over_budget_params = Model3dPassParams {
            asset_id,
            pbr_shader_rstb: pbr,
            primitives: &p1,
            images: &i4,
            textures: &t1,
            draws: &draws,
            width: 8,
            height: 8,
        };
        let over_budget = cache.execute_pass(&mut factory, &mut state, &over_budget_params);
        assert!(
            matches!(&over_budget, Err(msg) if msg.contains("budget exceeded")),
            "mixed shrink/grow tail exceeding single-asset cap must fail budget check"
        );
        let map = cache.uploaded_assets.0.borrow();
        assert!(map.get(&asset_id).is_some_and(|uploaded| {
            uploaded.primitives.len() == 3
                && uploaded.images.len() == 3
                && uploaded.textures.len() == 3
                && uploaded.gpu_bytes == MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES
        }));
    }

    #[test]
    fn select_model3d_sample_count_respects_memoryless_and_non_tbdr_pixel_cap() {
        // Non-TBDR (Private transient targets): drops to 1x above MODEL3D_MSAA_MAX_PIXELS.
        assert_eq!(select_model3d_sample_count(4, false, 1024, 1024), 4);
        assert_eq!(select_model3d_sample_count(4, false, 1320, 2868), 1);
        assert_eq!(select_model3d_sample_count(4, false, 2048, 2048), 1);

        // Apple TBDR (Memoryless transient targets): keeps 4x MSAA even above MODEL3D_MSAA_MAX_PIXELS.
        assert_eq!(select_model3d_sample_count(4, true, 1320, 2868), 4);
        assert_eq!(select_model3d_sample_count(4, true, 2048, 2048), 4);

        // Devices without 4x MSAA support stay at 1x regardless of memoryless support.
        assert_eq!(select_model3d_sample_count(1, true, 1024, 1024), 1);
        assert_eq!(select_model3d_sample_count(2, true, 1024, 1024), 1);
    }
}
