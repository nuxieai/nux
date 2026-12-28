//! ORE GPU executor for `<scene3d>` multi-object procedural 3D rendering.
//!
//! Runs directly on the active [`OreContextHandle`] exposed by [`Factory::ore`]
//! across WebGPU, WebGL2, Apple Metal, and Android Vulkan SPIR-V — zero `wgpu`
//! dependency, zero `unsafe`. Supports:
//! - Built-in 4-backend glTF 2.0 PBR (`scene3d_pbr.rstb`) with 4 dynamic lights
//!   and 24-bit RGBA8 directional shadow map 2x2 PCF (`scene3d_shadow.rstb`)
//! - Custom `Material3D` WGSL hooks (`NXIF` v3) with Group 1 uniform + texture inputs
//! - GPU hardware instancing (`VertexStepMode::instance`, 80-byte stride,
//!   `vs_main_instanced`) for up to 16,384 instances
//! - Cached procedural meshes keyed by `(mesh_id, revision)`
//! - Graceful fallback to built-in PBR on invalid custom material artifacts
//! - Clean `Ok(None)` return on headless/recording factories (`factory.ore().is_none()`)

use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Weak as SyncWeak};

use crate::compact_hash_map::{CompactU64HashMap, CompactU64HashSet, SliceSlotInterner};

use nux_ore_metal::bind_group_layout::{bindingMapForEntries, makeBindGroupLayoutFromBindingMap};
use nux_ore_metal::context::{
    ContextApi, ShaderPrewarmPipelineHint, ShaderPrewarmVertexBufferHint,
};
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nux_ore_metal::types::{
    BindingKind, BlendFactor, BlendOp, BlendState, BufferDesc, BufferUsage, ClearColor,
    ColorTargetState, ColorWriteMask, CompareFunction, CullMode, DepthStencilState, FaceWinding,
    IndexFormat, PipelineDesc, PrimitiveTopology, SampEntry, TexEntry, TextureAspect,
    TextureFormat, UBOEntry, VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::model3d_runner::{
    MAX_SHARED_MODEL3D_GPU_CACHE_BYTES, MODEL3D_MSAA_SAMPLES, Model3dAddressMode,
    Model3dAssetEvictionObserver, Model3dFilterMode, Model3dImageData, Model3dMeshPrimitiveData,
    Model3dSamplerSpec, Model3dTextureData, RetainedDepthTarget, RetainedMsaaColorTarget,
    SharedModel3dAssetCache, UploadedModelAsset, build_color_depth_pass_desc,
    decode_builtin_verified_artifact, ensure_default_pbr_fallbacks, ensure_depth_target,
    ensure_depth_target_msaa, ensure_msaa_color_target, estimate_model_asset_gpu_bytes,
    estimate_primitive_deform_gpu_bytes, make_model3d_sampler, make_zero_rgba32f_fallback_texture,
    ore_confirmed_max_samples, ore_supports_memoryless_render_targets, pbr_vertex_attributes,
    resolve_pbr_texture, resolve_pbr_texture_set, shared_model3d_cache_limit,
    upload_model_asset_slices, upload_primitive_deform_into_asset, upload_rgba_texture_with_mipmaps,
};
use crate::nxif::ShaderInterface;
use crate::shader_hook_runner::{
    RetainedTarget, ShaderHookTextureBinding, bucketed_buffer_capacity, decode_hook_artifact,
    ensure_retained_target, ensure_sized_ore_buffer_with_max_capacity, make_ore_bind_group,
    make_ore_buffer, make_ore_buffer_with_capacity, make_render_target_texture_and_view,
    wrap_image_for_sampling,
};
use crate::{
    DeferredFrameCommitToken, Factory, GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection,
    GpuCanvasShaderProfile, GpuCanvasShaderProvenance, GpuCanvasShaderStage, OreContextHandle,
    RenderCanvasHandle, RenderImage, WeakOreContextHandle, weak_ore_matches,
};

const SCENE3D_LABEL: &str = "nuxie.scene3d.pbr";
const SCENE3D_SHADOW_LABEL: &str = "nuxie.scene3d.shadow";
const SCENE3D_PBR_SHADER_ASSET_ID: u32 = u32::MAX - 2;
const SCENE3D_SHADOW_SHADER_ASSET_ID: u32 = u32::MAX - 3;

/// Locked Group 0 `NuxScene3d` UBO byte size (45 x `vec4<f32>` = 720 bytes).
pub const SCENE3D_UBO_BYTE_SIZE: usize = 720;
/// Locked shadow-pass `ShadowGlobals` UBO byte size (`2 * mat4x4 + 3 * vec4` = 176 bytes).
pub const SCENE3D_SHADOW_UBO_BYTE_SIZE: usize = 176;
/// Locked Group 0 `NuxDeform3d` GPU deformation UBO byte size
/// (`vec4<u32>` + `64 * vec4<f32>` active morphs + `128 * 3 * vec4<f32>` joints = 7,184 bytes).
pub const SCENE3D_DEFORM_UBO_BYTE_SIZE: usize = 7184;
/// Minimum dynamic uniform buffer offset alignment in bytes (WebGPU / Vulkan / Metal floor).
pub const SCENE3D_MIN_DYNAMIC_UBO_ALIGNMENT: u32 = 256;
/// Triple-buffered ring depth so frame `N+1` / `N+2` never overwrite a UBO slab
/// that may still be in flight on the GPU for frame `N`.
pub const SCENE3D_UBO_RING_SLOTS: usize = 3;
/// Worst-case native backing multiplier per ring-buffered dynamic UBO slab chunk.
/// Metal, Vulkan, and WebGPU `Buffer::update` orphan after bind and exclude
/// `m_currentIndex` when scanning for a completed reusable backing, so each
/// steady-state ring chunk retains up to 2 native GPU backings (`2x` capacity).
pub const SCENE3D_UBO_NATIVE_BACKING_MULTIPLIER: u64 = 2;
/// Maximum byte capacity of a single dynamic UBO slab chunk (1 MiB).
/// Scenes exceeding 1 MiB of packed per-draw UBOs spill cleanly across bounded
/// chunks instead of reallocating one monolithic GPU buffer.
const SCENE3D_UBO_SLAB_MAX_CHUNK_BYTES: u32 = 1024 * 1024;
/// Minimum initial chunk capacity for a non-empty dynamic UBO slab (4 KiB).
const SCENE3D_UBO_SLAB_MIN_CHUNK_BYTES: u32 = 4096;
/// Dynamic UBO binding indices opted in on Scene3D Group 0 layouts (`0` = frame/draw UBO, `13` = deform UBO).
const SCENE3D_GROUP0_DYNAMIC_UBO_BINDINGS: &[u32] = &[0, 13];
/// Dynamic UBO binding index opted in on Scene3D Group 1 layouts (`0` = custom Material3D `Inputs` UBO).
const SCENE3D_GROUP1_DYNAMIC_UBO_BINDINGS: &[u32] = &[0];
/// Locked Slot 0 interleaved `PbrVertex` stride (56 bytes).
pub const SCENE3D_VERTEX_STRIDE: u32 = 56;
/// Locked Slot 1 per-instance `InstanceData` stride (5 x `vec4<f32>` = 80 bytes).
pub const SCENE3D_INSTANCE_STRIDE: u32 = 80;
/// Locked Slot 1 per-vertex `SkinIn` stride (`joints: uint16x4` + `weights: float4` = 24 bytes).
pub const SCENE3D_SKIN_STRIDE: u32 = 24;
/// Directional shadow map resolution (square 1024x1024 RGBA8 + Depth32F = 8 MiB).
pub const SCENE3D_SHADOW_MAP_SIZE: u32 = 1024;
/// Per-axis offscreen render target clamp (2048x2048).
pub const MAX_SCENE3D_TARGET_DIMENSION: u32 = 2048;
/// Unified GPU render-target, buffer, and UBO memory cap per `<scene3d>` instance (64 MiB).
pub const MAX_SCENE3D_AGGREGATE_GPU_BYTES: u64 = 64 * 1024 * 1024;
/// Hard per-frame draw-packet cap bounding CPU packet allocation and per-draw UBOs.
pub const MAX_SCENE3D_DRAWS_PER_FRAME: usize = 4096;
/// Hard per-pass aggregate submitted index budget across all draws and instances
/// (matches `nux_model3d::MAX_SUBMITTED_INDICES` = 12M indices / 4M triangles).
pub const MAX_SCENE3D_SUBMITTED_INDICES_PER_PASS: u64 = 12_000_000;
/// Hard per-frame aggregate submitted index budget across shadow + main passes.
pub const MAX_SCENE3D_SUBMITTED_INDICES_PER_FRAME: u64 = 24_000_000;

/// SHA-256 of repository-embedded `crates/nux-model3d/shaders/scene3d_pbr.rstb`
/// (4-backend `All`, iOS `AppleMetal`, and Android `AndroidVulkan` canonical slices).
const BUILTIN_SCENE3D_PBR_SHA256: [u8; 32] = [
    0x6f, 0xc6, 0xcb, 0xef, 0x43, 0x99, 0xf8, 0x39, 0x17, 0x30, 0x25, 0x66, 0xa5, 0x45, 0xe3, 0xb6,
    0x8e, 0xb1, 0x03, 0x28, 0xde, 0x45, 0xe8, 0x2c, 0x8d, 0x4e, 0xaf, 0x87, 0x6b, 0xb2, 0xf6, 0x16,
];
const BUILTIN_SCENE3D_PBR_APPLE_METAL_SHA256: [u8; 32] = [
    0x7e, 0xa4, 0xee, 0x13, 0x46, 0x28, 0xf1, 0x7e, 0x23, 0xea, 0x2a, 0x3b, 0x9f, 0x05, 0xe3, 0x6d,
    0x47, 0x9b, 0xec, 0x48, 0x60, 0xb7, 0xec, 0xb8, 0x85, 0xe4, 0x9f, 0xa5, 0x47, 0x32, 0x5f, 0xd6,
];
const BUILTIN_SCENE3D_PBR_ANDROID_VULKAN_SHA256: [u8; 32] = [
    0xde, 0xec, 0xee, 0xcb, 0x9f, 0x54, 0x75, 0xe6, 0x53, 0x22, 0x64, 0x4b, 0x4f, 0x06, 0x09, 0xd4,
    0x84, 0xef, 0x46, 0x4e, 0x0e, 0xb3, 0x9c, 0xd5, 0xc9, 0x9b, 0x34, 0xf8, 0xc5, 0x81, 0xd5, 0x48,
];

/// SHA-256 of repository-embedded `crates/nux-model3d/shaders/scene3d_shadow.rstb`
/// (4-backend `All`, iOS `AppleMetal`, and Android `AndroidVulkan` canonical slices).
const BUILTIN_SCENE3D_SHADOW_SHA256: [u8; 32] = [
    0x37, 0x6b, 0xf6, 0xea, 0xb4, 0x88, 0x3c, 0xbf, 0x6f, 0x25, 0xd4, 0xbe, 0x28, 0x73, 0x4b, 0x4f,
    0x10, 0x60, 0xd2, 0x63, 0xdd, 0x86, 0x20, 0x8d, 0x19, 0x31, 0x11, 0x23, 0x9c, 0xb2, 0x8b, 0xea,
];
const BUILTIN_SCENE3D_SHADOW_APPLE_METAL_SHA256: [u8; 32] = [
    0x5f, 0x79, 0xc8, 0x87, 0x02, 0xaa, 0x0a, 0xa3, 0xee, 0xb9, 0xb9, 0x55, 0xdc, 0x15, 0x56, 0x29,
    0x71, 0xad, 0x9d, 0x2d, 0x7f, 0x4f, 0x36, 0xb6, 0xaa, 0x21, 0x63, 0x19, 0xb5, 0x73, 0xa3, 0x62,
];
const BUILTIN_SCENE3D_SHADOW_ANDROID_VULKAN_SHA256: [u8; 32] = [
    0xd2, 0x4c, 0x22, 0x8f, 0x54, 0x56, 0x97, 0xa5, 0xba, 0x16, 0xbf, 0x28, 0x81, 0xcc, 0x3b, 0x26,
    0x23, 0xb4, 0x70, 0xee, 0x68, 0xa5, 0x01, 0xd8, 0xc9, 0x5a, 0x10, 0xd6, 0xc3, 0x97, 0x8a, 0xa9,
];

/// Geometry source for one `<scene3d>` draw submission.
pub enum Scene3dGeometryRef<'a> {
    ModelPrimitive {
        asset_id: u32,
        primitive_index: usize,
        dynamic_vertex_bytes: Option<&'a [u8]>,
        /// Optional monotonic cache revision for `dynamic_vertex_bytes`; when
        /// unchanged across frames, the runner skips re-uploading the GPU VB.
        dynamic_vertex_revision: Option<u64>,
        /// Optional packed `NuxDeform3d` UBO enabling GPU vertex-shader skeletal
        /// skinning and morph-target deformation (`vs_main_deformed`) with zero
        /// per-frame CPU vertex baking or vertex-buffer re-uploads.
        deform_ubo_bytes: Option<&'a [u8; SCENE3D_DEFORM_UBO_BYTE_SIZE]>,
    },
    ProceduralMesh {
        mesh_id: u64,
        revision: u64,
        vertex_bytes: &'a [u8],
        index_bytes: &'a [u8],
        index_count: u32,
    },
}

/// Custom `Material3D` (`NXIF` v3) shader binding for one `<scene3d>` draw.
pub struct Scene3dMaterialShader<'a> {
    pub asset_id: u32,
    pub artifact_bytes: &'a [u8],
    pub provenance: Option<GpuCanvasShaderProvenance>,
    pub interface: &'a ShaderInterface,
    pub inputs_ubo: &'a [u8],
    pub user_textures: &'a [ShaderHookTextureBinding<'a>],
    /// Whether Group 1 bind groups may cache wrapped `user_textures` across
    /// frames. Disabled (`false`) when any bound texture is a live video frame
    /// whose underlying GPU texture can mutate in-place under a reused identity.
    pub allow_user_texture_cache: bool,
}

/// One draw submission within a `<scene3d>` render pass.
/// Color-blending mode for a single `<scene3d>` draw submission.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Scene3dBlendMode {
    #[default]
    Opaque,
    AlphaBlend,
    Additive,
}

impl Scene3dBlendMode {
    #[inline]
    pub const fn from_alpha_mode(alpha_mode: u8) -> Self {
        match alpha_mode {
            crate::nxif::Material3dFlags::ALPHA_BLEND => Self::AlphaBlend,
            crate::nxif::Material3dFlags::ALPHA_ADD => Self::Additive,
            _ => Self::Opaque,
        }
    }

    #[inline]
    pub const fn is_transparent(self) -> bool {
        !matches!(self, Self::Opaque)
    }
}

fn scene3d_blend_state(blend_mode: Scene3dBlendMode) -> BlendState {
    match blend_mode {
        Scene3dBlendMode::Additive => BlendState {
            srcColor: BlendFactor::srcAlpha,
            dstColor: BlendFactor::one,
            colorOp: BlendOp::add,
            // Preserve destination alpha so additive light/particles over a
            // transparent <scene3d> stay purely additive under premultiplied SrcOver.
            srcAlpha: BlendFactor::zero,
            dstAlpha: BlendFactor::one,
            alphaOp: BlendOp::add,
        },
        Scene3dBlendMode::Opaque | Scene3dBlendMode::AlphaBlend => BlendState {
            srcColor: BlendFactor::srcAlpha,
            dstColor: BlendFactor::oneMinusSrcAlpha,
            colorOp: BlendOp::add,
            srcAlpha: BlendFactor::one,
            dstAlpha: BlendFactor::oneMinusSrcAlpha,
            alphaOp: BlendOp::add,
        },
    }
}

pub struct Scene3dPassDraw<'a> {
    pub geometry: Scene3dGeometryRef<'a>,
    pub ubo_bytes: &'a [u8; SCENE3D_UBO_BYTE_SIZE],
    pub shadow_ubo_bytes: &'a [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE],
    pub blend_mode: Scene3dBlendMode,
    pub double_sided: bool,
    pub mirrored: bool,
    pub cast_shadow: bool,
    /// Positive view-space Z depth (`-view_z`; larger = farther from camera).
    pub sort_depth: f32,
    /// Optional tightly-packed 80-byte per-instance stream (`instance_count * 80` bytes).
    pub instance_bytes: Option<&'a [u8]>,
    /// Optional stable `(batch_id, revision)` key enabling GPU instance-buffer reuse
    /// across frames without re-uploading unchanged instance streams.
    /// `None` for camera-sorted / split / transient instance streams.
    pub instance_cache_key: Option<(u64, u64)>,
    pub instance_count: u32,
    pub custom_material: Option<Scene3dMaterialShader<'a>>,
    pub texture_asset_id: Option<u32>,
    pub base_color_texture: Option<usize>,
    pub metallic_roughness_texture: Option<usize>,
    pub emissive_texture: Option<usize>,
    pub normal_texture: Option<usize>,
    pub occlusion_texture: Option<usize>,
    pub use_contact_shadow_texture: bool,
}

/// Borrowed upload descriptor for one glTF asset referenced in a `<scene3d>` pass.
pub struct Scene3dAssetUpload<'a> {
    pub asset_id: u32,
    pub primitives: &'a [Model3dMeshPrimitiveData<'a>],
    pub images: &'a [Model3dImageData<'a>],
    pub textures: &'a [Model3dTextureData],
}

/// Inputs for executing one `<scene3d>` pass (optional shadow map + main PBR pass) on ORE.
pub struct Scene3dPassParams<'a> {
    pub pbr_shader_rstb: &'a [u8],
    pub shadow_shader_rstb: &'a [u8],
    pub assets: &'a [Scene3dAssetUpload<'a>],
    pub draws: &'a [Scene3dPassDraw<'a>],
    pub width: u32,
    pub height: u32,
    pub clear_color: [f32; 4],
    pub directional_shadow: bool,
    pub contact_shadow_image: Option<Model3dImageData<'a>>,
    /// Requested hardware MSAA sample count (`1` or `4`), clamped to the device's
    /// confirmed `maxSamples` capability.
    pub sample_count: u32,
}

/// Returns `true` if `artifact_bytes` decodes as a valid shader artifact that
/// defines a `vs_main_instanced` vertex entry point on at least one profile.
/// Returns `false` for empty, malformed, or non-instanced shader artifacts.
pub fn material3d_artifact_supports_instancing(
    artifact_bytes: &[u8],
    provenance: Option<&GpuCanvasShaderProvenance>,
) -> bool {
    material3d_artifact_has_vertex_entry(artifact_bytes, provenance, "vs_main_instanced")
}

/// Returns `true` if `artifact_bytes` decodes as a valid shader artifact that
/// defines a `vs_main_deformed` vertex entry point (GPU skeletal skinning +
/// morph targets) on at least one profile.
pub fn material3d_artifact_supports_deformation(
    artifact_bytes: &[u8],
    provenance: Option<&GpuCanvasShaderProvenance>,
) -> bool {
    material3d_artifact_has_vertex_entry(artifact_bytes, provenance, "vs_main_deformed")
}

fn material3d_artifact_has_vertex_entry(
    artifact_bytes: &[u8],
    provenance: Option<&GpuCanvasShaderProvenance>,
    entry_name: &str,
) -> bool {
    if artifact_bytes.is_empty() {
        return false;
    }
    let profiles = [
        GpuCanvasShaderProfile::WebGpu,
        GpuCanvasShaderProfile::WebGl2,
        GpuCanvasShaderProfile::TrustedAppleMetal,
        GpuCanvasShaderProfile::TrustedVulkanSpirV,
    ];
    profiles.iter().any(|&profile| {
        decode_hook_artifact(0, artifact_bytes, provenance.cloned(), profile).is_ok_and(|art| {
            art.entries().iter().any(|e| {
                e.stage == GpuCanvasShaderStage::Vertex && e.logical_entry_point == entry_name
            })
        })
    })
}

/// Estimates aggregate render-target GPU bytes for a `<scene3d>` surface.
/// Preferred hardware MSAA sample count for `<scene3d>` main passes when
/// supported by the active ORE device and within the 64 MiB per-scene GPU budget.
pub const SCENE3D_MSAA_SAMPLES: u32 = MODEL3D_MSAA_SAMPLES;

pub fn estimate_scene3d_target_bytes(width: u32, height: u32, directional_shadow: bool) -> u64 {
    estimate_scene3d_target_bytes_with_samples(width, height, directional_shadow, 1)
}

pub fn estimate_scene3d_target_bytes_with_samples(
    width: u32,
    height: u32,
    directional_shadow: bool,
    sample_count: u32,
) -> u64 {
    estimate_scene3d_resident_target_bytes(width, height, directional_shadow, sample_count, false)
}

/// Estimates resident GPU memory for `<scene3d>` render targets.
///
/// When `memoryless_transient` is `true` (Apple TBDR GPUs reporting
/// `Features::memorylessRenderTargets`), the single-pass main `msaa_color` and
/// `depth` attachments reside solely in tile memory (`MTLStorageMode::Memoryless`,
/// 0 bytes resident RAM), so only the resolved single-sample RGBA8 color canvas
/// (`4 B/px`) plus any resident directional shadow map targets (`8 MiB`) are
/// charged against [`MAX_SCENE3D_AGGREGATE_GPU_BYTES`].
pub fn estimate_scene3d_resident_target_bytes(
    width: u32,
    height: u32,
    directional_shadow: bool,
    sample_count: u32,
    memoryless_transient: bool,
) -> u64 {
    let samples = u64::from(sample_count.max(1));
    let px = u64::from(width.min(MAX_SCENE3D_TARGET_DIMENSION))
        .saturating_mul(u64::from(height.min(MAX_SCENE3D_TARGET_DIMENSION)));
    // Single-sample resolved RGBA8 color canvas is always resident (4 bytes/px).
    // Main-pass MSAA color (4*samples B/px when samples > 1) and D32F depth
    // (4*samples B/px) consume resident RAM only when the backend does not
    // support memoryless transient render targets.
    let main_bytes = if memoryless_transient {
        px.saturating_mul(4)
    } else {
        let color_bytes = if samples > 1 {
            px.saturating_mul(4u64.saturating_mul(samples.saturating_add(1)))
        } else {
            px.saturating_mul(4)
        };
        let depth_bytes = px.saturating_mul(4u64.saturating_mul(samples));
        color_bytes.saturating_add(depth_bytes)
    };
    let shadow_bytes = if directional_shadow {
        let spx =
            u64::from(SCENE3D_SHADOW_MAP_SIZE).saturating_mul(u64::from(SCENE3D_SHADOW_MAP_SIZE));
        // Shadow RGBA8 depth-pack color (4 bytes) + D32F depth (4 bytes) = 8 bytes/px.
        // Both stay resident Private targets (shadow_color is sampled in Pass 1).
        spx.saturating_mul(8)
    } else {
        0
    };
    main_bytes.saturating_add(shadow_bytes)
}

fn select_scene3d_sample_count(
    max_samples: u32,
    memoryless_transient: bool,
    width: u32,
    height: u32,
    directional_shadow: bool,
    reserved_non_target_bytes: u64,
) -> u32 {
    if max_samples >= SCENE3D_MSAA_SAMPLES {
        let target_bytes_msaa = estimate_scene3d_resident_target_bytes(
            width,
            height,
            directional_shadow,
            SCENE3D_MSAA_SAMPLES,
            memoryless_transient,
        );
        if target_bytes_msaa.saturating_add(reserved_non_target_bytes)
            <= MAX_SCENE3D_AGGREGATE_GPU_BYTES
        {
            return SCENE3D_MSAA_SAMPLES;
        }
    }
    1
}

struct UploadedProceduralMesh {
    revision: u64,
    vertex_buffer: AnyResourceHandle,
    vertex_capacity: u32,
    index_buffer: AnyResourceHandle,
    index_capacity: u32,
    index_count: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scene3dVertexMode {
    Single,
    Instanced,
    Deformed,
}

struct PipelineVariantSet {
    group0_layout: AnyResourceHandle,
    group1_layout: Option<AnyResourceHandle>,
    vs_mod: AnyResourceHandle,
    vs_entry: String,
    fs_mod: AnyResourceHandle,
    fs_entry: String,
    format: TextureFormat,
    sample_count: u32,
    vertex_mode: Scene3dVertexMode,
    label: String,
    /// Lazily compiled `(blend_mode, double_sided, mirrored)` permutations
    /// indexed by [`Self::variant_index`]. Keeping all 12 slots on-demand
    /// avoids 16+ synchronous pipeline compiles on first Scene3D mount.
    variants: [Option<AnyResourceHandle>; 12],
}

impl PipelineVariantSet {
    #[inline]
    fn variant_index(blend_mode: Scene3dBlendMode, double_sided: bool, mirrored: bool) -> usize {
        let blend_idx = match blend_mode {
            Scene3dBlendMode::Opaque => 0,
            Scene3dBlendMode::AlphaBlend => 1,
            Scene3dBlendMode::Additive => 2,
        };
        blend_idx * 4 + usize::from(double_sided) * 2 + usize::from(mirrored)
    }

    fn ensure_variant(
        &mut self,
        ctx: &mut dyn ContextApi,
        blend_mode: Scene3dBlendMode,
        double_sided: bool,
        mirrored: bool,
    ) -> Result<(), String> {
        let idx = Self::variant_index(blend_mode, double_sided, mirrored);
        if self.variants[idx].is_some() {
            return Ok(());
        }
        let winding = if mirrored {
            FaceWinding::clockwise
        } else {
            FaceWinding::counterClockwise
        };
        let pipe = build_single_color_pipeline(
            ctx,
            &self.vs_mod,
            &self.vs_entry,
            &self.fs_mod,
            &self.fs_entry,
            &self.group0_layout,
            self.group1_layout.as_ref(),
            self.format,
            self.sample_count,
            self.vertex_mode,
            &self.label,
            blend_mode,
            double_sided,
            winding,
        )?;
        self.variants[idx] = Some(pipe);
        Ok(())
    }

    fn pipeline_for(
        &self,
        blend_mode: Scene3dBlendMode,
        double_sided: bool,
        mirrored: bool,
    ) -> Option<&AnyResourceHandle> {
        self.variants[Self::variant_index(blend_mode, double_sided, mirrored)].as_ref()
    }
}

struct CompiledScene3dPipelines {
    _shader: ExactGpuCanvasShaderOccurrence,
    non_instanced: PipelineVariantSet,
    instanced: Option<PipelineVariantSet>,
    deformed: Option<PipelineVariantSet>,
}

impl CompiledScene3dPipelines {
    fn variants(&self, mode: Scene3dVertexMode) -> &PipelineVariantSet {
        match mode {
            Scene3dVertexMode::Instanced => self.instanced.as_ref().unwrap_or(&self.non_instanced),
            Scene3dVertexMode::Deformed => self.deformed.as_ref().unwrap_or(&self.non_instanced),
            Scene3dVertexMode::Single => &self.non_instanced,
        }
    }

    fn variants_mut(&mut self, mode: Scene3dVertexMode) -> &mut PipelineVariantSet {
        match mode {
            Scene3dVertexMode::Instanced => {
                if let Some(ref mut set) = self.instanced {
                    set
                } else {
                    &mut self.non_instanced
                }
            }
            Scene3dVertexMode::Deformed => {
                if let Some(ref mut set) = self.deformed {
                    set
                } else {
                    &mut self.non_instanced
                }
            }
            Scene3dVertexMode::Single => &mut self.non_instanced,
        }
    }
}

struct ShadowVariantSet {
    group0_layout: AnyResourceHandle,
    vs_mod: AnyResourceHandle,
    vs_entry: String,
    fs_mod: AnyResourceHandle,
    fs_entry: String,
    vertex_mode: Scene3dVertexMode,
    /// Lazily compiled `(double_sided, mirrored)` shadow permutations indexed
    /// by [`Self::variant_index`].
    variants: [Option<AnyResourceHandle>; 4],
}

impl ShadowVariantSet {
    #[inline]
    fn variant_index(double_sided: bool, mirrored: bool) -> usize {
        usize::from(double_sided) * 2 + usize::from(mirrored)
    }

    fn ensure_variant(
        &mut self,
        ctx: &mut dyn ContextApi,
        double_sided: bool,
        mirrored: bool,
    ) -> Result<(), String> {
        let idx = Self::variant_index(double_sided, mirrored);
        if self.variants[idx].is_some() {
            return Ok(());
        }
        let winding = if mirrored {
            FaceWinding::clockwise
        } else {
            FaceWinding::counterClockwise
        };
        let pipe = build_single_shadow_pipeline(
            ctx,
            &self.vs_mod,
            &self.vs_entry,
            &self.fs_mod,
            &self.fs_entry,
            &self.group0_layout,
            self.vertex_mode,
            double_sided,
            winding,
        )?;
        self.variants[idx] = Some(pipe);
        Ok(())
    }

    fn pipeline_for(&self, double_sided: bool, mirrored: bool) -> Option<&AnyResourceHandle> {
        self.variants[Self::variant_index(double_sided, mirrored)].as_ref()
    }
}

struct CompiledShadowPipelines {
    _shader: ExactGpuCanvasShaderOccurrence,
    non_instanced: ShadowVariantSet,
    instanced: Option<ShadowVariantSet>,
    deformed: Option<ShadowVariantSet>,
}

impl CompiledShadowPipelines {
    fn variants(&self, mode: Scene3dVertexMode) -> &ShadowVariantSet {
        match mode {
            Scene3dVertexMode::Instanced => self.instanced.as_ref().unwrap_or(&self.non_instanced),
            Scene3dVertexMode::Deformed => self.deformed.as_ref().unwrap_or(&self.non_instanced),
            Scene3dVertexMode::Single => &self.non_instanced,
        }
    }

    fn variants_mut(&mut self, mode: Scene3dVertexMode) -> &mut ShadowVariantSet {
        match mode {
            Scene3dVertexMode::Instanced => {
                if let Some(ref mut set) = self.instanced {
                    set
                } else {
                    &mut self.non_instanced
                }
            }
            Scene3dVertexMode::Deformed => {
                if let Some(ref mut set) = self.deformed {
                    set
                } else {
                    &mut self.non_instanced
                }
            }
            Scene3dVertexMode::Single => &mut self.non_instanced,
        }
    }
}

struct RetainedShadowColorTarget {
    _texture: AnyResourceHandle,
    view: AnyResourceHandle,
}

const MAX_CACHED_BG0_ENTRIES: usize = 512;
const MAX_CACHED_SHADOW_BG_ENTRIES: usize = 256;
const MAX_CACHED_BG1_ENTRIES: usize = 128;
/// Upper bound on cached slab-bound Group 1 `BindGroup` variants per material
/// key (handles up to 16 MiB / 16 chunks per frame across all 3 UBO ring slots).
const MAX_CACHED_BG1_SLABS_PER_MATERIAL_CAP: usize = SCENE3D_UBO_RING_SLOTS * 16;
/// Surface-wide upper bound on total retained Group 1 slab `BindGroup`s across
/// all materials and UBO ring slots (comfortably covers 128 distinct 1-chunk
/// materials x 3 slots = 384, or large multi-chunk materials spanning 3+ chunks).
const MAX_CACHED_BG1_TOTAL_SLABS: usize = 512;
/// Retain idle image-bearing Group 1 entries for 3 full UBO ring cycles so
/// brief 1–2 frame visibility toggles or texture swaps do not evict sibling
/// ring slots, while unmounted materials still release images promptly.
const SCENE3D_BG1_IDLE_IMAGE_FRAMES: u64 = (SCENE3D_UBO_RING_SLOTS as u64) * 3;
const MAX_GROUP1_USER_TEXTURES: usize = 7;

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

fn scene3d_normalize_ubo_alignment(reported: u32) -> u32 {
    let min_align = u64::from(SCENE3D_MIN_DYNAMIC_UBO_ALIGNMENT);
    let r = u64::from(reported.max(1));
    let g = gcd_u64(min_align, r);
    let lcm = (min_align / g).saturating_mul(r);
    u32::try_from(lcm).unwrap_or(u32::MAX)
}

fn scene3d_dynamic_ubo_alignment_for_context(ctx: &dyn ContextApi) -> u32 {
    let reported = if ctx.featuresKnown() {
        ctx.features().minUniformBufferOffsetAlignment
    } else {
        SCENE3D_MIN_DYNAMIC_UBO_ALIGNMENT
    };
    scene3d_normalize_ubo_alignment(reported)
}

/// Rounds a uniform block byte size up to the next multiple of `alignment`
/// (returns `Some(0)` when `byte_size == 0`, `None` on overflow).
#[inline]
pub fn scene3d_aligned_ubo_stride(byte_size: usize, alignment: u32) -> Option<u64> {
    if byte_size == 0 {
        return Some(0);
    }
    let align = u64::from(alignment.max(1));
    let size = byte_size as u64;
    let rem = size % align;
    if rem == 0 {
        Some(size)
    } else {
        size.checked_add(align - rem)
    }
}

#[inline]
fn is_deferred_token_uncommitted(
    prev: Option<&Arc<DeferredFrameCommitToken>>,
    current_token: Option<&Arc<DeferredFrameCommitToken>>,
) -> bool {
    let Some(prev) = prev else {
        return false;
    };
    let same_frame = current_token.is_some_and(|cur| Arc::ptr_eq(prev, cur));
    !same_frame && !prev.is_committed()
}

#[inline]
const fn ubo_slab_budget_bytes(logical_bytes: u64) -> u64 {
    logical_bytes.saturating_mul(SCENE3D_UBO_NATIVE_BACKING_MULTIPLIER)
}

#[inline]
fn ubo_slab_chunk_budget_bytes(
    chunk: &UboSlabChunk,
    will_update: bool,
    deferred_frame_ordinal: u64,
) -> u64 {
    let backend_mult = if will_update {
        chunk.buffer.projectedBackingCountAfterUpdate() as u64
    } else {
        chunk.buffer.nativeBackingCount() as u64
    };
    let deferred_mult = if will_update {
        chunk.projected_deferred_backings_after_update(deferred_frame_ordinal) as u64
    } else {
        chunk.live_deferred_backings() as u64
    };
    let mult = backend_mult
        .max(deferred_mult)
        .max(SCENE3D_UBO_NATIVE_BACKING_MULTIPLIER);
    u64::from(chunk.capacity).saturating_mul(mult)
}

#[inline]
fn align_up_16(size: usize) -> Option<u32> {
    let rem = size % 16;
    let aligned = if rem == 0 {
        size
    } else {
        size.checked_add(16 - rem)?
    };
    u32::try_from(aligned).ok()
}

struct UboSlabChunk {
    buffer: AnyResourceHandle,
    capacity: u32,
    deferred_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    /// Monotonic per-chunk model of native backing pool growth (`m_pool`) on
    /// deferred recording contexts where `DeferredBuffer` cannot inspect the
    /// replay GPU directly. Never shrinks until this chunk is replaced/dropped.
    deferred_backing_frames: Vec<u64>,
    deferred_current_backing: usize,
    deferred_bound_since_update: bool,
}

impl UboSlabChunk {
    fn new(
        buffer: AnyResourceHandle,
        capacity: u32,
        deferred_commit_token: Option<Arc<DeferredFrameCommitToken>>,
        track_deferred_backings: bool,
    ) -> Self {
        Self {
            buffer,
            capacity,
            deferred_commit_token,
            deferred_backing_frames: if track_deferred_backings {
                vec![0]
            } else {
                Vec::new()
            },
            deferred_current_backing: 0,
            deferred_bound_since_update: false,
        }
    }

    #[inline]
    fn live_deferred_backings(&self) -> usize {
        self.deferred_backing_frames.len().max(1)
    }

    fn projected_deferred_backings_after_update(&self, cur_frame_ordinal: u64) -> usize {
        let len = self.deferred_backing_frames.len().max(1);
        if self.deferred_backing_frames.is_empty() || !self.deferred_bound_since_update {
            return len;
        }
        let can_reuse = self
            .deferred_backing_frames
            .iter()
            .enumerate()
            .any(|(i, &bound_ord)| {
                i != self.deferred_current_backing
                    && cur_frame_ordinal.saturating_sub(bound_ord) >= (SCENE3D_UBO_RING_SLOTS as u64)
            });
        if can_reuse { len } else { len + 1 }
    }

    fn record_deferred_update_and_bind(&mut self, cur_frame_ordinal: u64) {
        if self.deferred_backing_frames.is_empty() {
            return;
        }
        if self.deferred_bound_since_update {
            let mut fresh = self.deferred_backing_frames.len();
            for (i, &bound_ord) in self.deferred_backing_frames.iter().enumerate() {
                if i != self.deferred_current_backing
                    && cur_frame_ordinal.saturating_sub(bound_ord) >= (SCENE3D_UBO_RING_SLOTS as u64)
                {
                    fresh = i;
                    break;
                }
            }
            if fresh == self.deferred_backing_frames.len() {
                self.deferred_backing_frames.push(0);
            }
            self.deferred_current_backing = fresh;
        }
        if let Some(slot) = self
            .deferred_backing_frames
            .get_mut(self.deferred_current_backing)
        {
            *slot = cur_frame_ordinal;
        }
        self.deferred_bound_since_update = true;
    }
}

#[derive(Default)]
struct UboSlabFrame {
    chunks: Vec<UboSlabChunk>,
}

impl UboSlabFrame {
    fn retained_bytes(&self) -> u64 {
        self.chunks.iter().fold(0u64, |acc, c| {
            acc.saturating_add(ubo_slab_chunk_budget_bytes(c, false, 0))
        })
    }
}

#[derive(Default)]
struct Scene3dUboSlabRing {
    frames: [UboSlabFrame; SCENE3D_UBO_RING_SLOTS],
    next_frame_index: usize,
    staging: Vec<Vec<u8>>,
    last_frame_token: Option<SyncWeak<DeferredFrameCommitToken>>,
    deferred_frame_ordinal: u64,
}

impl Scene3dUboSlabRing {
    fn clear(&mut self) {
        for frame in &mut self.frames {
            frame.chunks.clear();
        }
        self.next_frame_index = 0;
        self.staging.clear();
        self.staging.shrink_to_fit();
        self.last_frame_token = None;
        self.deferred_frame_ordinal = 0;
    }

    /// Advances the monotonic deferred frame ordinal whenever a new
    /// `deferred_commit_token` arrives, independently of whether the frame
    /// succeeds preflight, so token progression can never stall after a rejection.
    fn observe_deferred_token(
        &mut self,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) -> u64 {
        if let Some(cur) = current_token {
            let same_token = self
                .last_frame_token
                .as_ref()
                .and_then(SyncWeak::upgrade)
                .is_some_and(|prev| Arc::ptr_eq(&prev, cur));
            if !same_token {
                self.deferred_frame_ordinal = self.deferred_frame_ordinal.saturating_add(1);
                self.last_frame_token = Some(Arc::downgrade(cur));
            }
        }
        self.deferred_frame_ordinal
    }

    #[inline]
    fn current_ring_index(&self) -> usize {
        self.next_frame_index % SCENE3D_UBO_RING_SLOTS
    }

    #[inline]
    fn advance_ring(&mut self) {
        self.next_frame_index = (self.next_frame_index + 1) % SCENE3D_UBO_RING_SLOTS;
    }

    #[cfg(test)]
    fn total_chunk_count(&self) -> usize {
        self.frames.iter().map(|f| f.chunks.len()).sum()
    }

    #[cfg(test)]
    fn retained_bytes(&self) -> u64 {
        self.frames
            .iter()
            .fold(0u64, |acc, f| acc.saturating_add(f.retained_bytes()))
    }
}

#[derive(Clone, Copy, Debug)]
struct SlabSlice {
    chunk_idx: usize,
    offset: u32,
    bound_size: u32,
}

struct ChunkPlanCursor {
    alignment: u32,
    chunk_sizes: Vec<u32>,
}

impl ChunkPlanCursor {
    fn new(alignment: u32) -> Self {
        Self {
            alignment,
            chunk_sizes: Vec::new(),
        }
    }

    fn push_slice(&mut self, bound_size: u32) -> Result<SlabSlice, String> {
        let stride_u64 = scene3d_aligned_ubo_stride(bound_size as usize, self.alignment)
            .ok_or_else(|| "scene3d dynamic UBO stride overflow".to_owned())?;
        let stride = u32::try_from(stride_u64)
            .map_err(|_| "scene3d dynamic UBO stride exceeds u32".to_owned())?;
        if self.chunk_sizes.is_empty() {
            self.chunk_sizes.push(0);
        }
        let last_idx = self.chunk_sizes.len() - 1;
        let cur = self.chunk_sizes[last_idx];
        let (chunk_idx, offset) = if cur > 0
            && cur.saturating_add(stride) > SCENE3D_UBO_SLAB_MAX_CHUNK_BYTES
        {
            self.chunk_sizes.push(stride);
            (self.chunk_sizes.len() - 1, 0)
        } else {
            let next = cur
                .checked_add(stride)
                .ok_or_else(|| "scene3d dynamic UBO chunk size overflow".to_owned())?;
            self.chunk_sizes[last_idx] = next;
            (last_idx, cur)
        };
        Ok(SlabSlice {
            chunk_idx,
            offset,
            bound_size,
        })
    }

    fn total_bytes(&self) -> u64 {
        self.chunk_sizes
            .iter()
            .fold(0u64, |acc, &s| acc.saturating_add(u64::from(s)))
    }
}

/// Stable resource identity key combining the handle's pointer address with any
/// deferred ORE `(client_handle, generation)` pair so recycled deferred slots
/// can never collide (zero ABA / zero stale-handle risk).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct OreResourceKey {
    addr: usize,
    deferred_handle: u32,
    deferred_generation: u32,
}

#[inline]
fn ore_resource_key(handle: &AnyResourceHandle) -> OreResourceKey {
    let (deferred_handle, deferred_generation) =
        nux_ore_metal::ore_cmd::ore_deferred_resource::deferredResource(handle)
            .map_or((0, 0), |d| (d.clientHandle(), d.generation()));
    OreResourceKey {
        addr: handle.allocation_identity(),
        deferred_handle,
        deferred_generation,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CachedBg0Key {
    layout: OreResourceKey,
    ubo: OreResourceKey,
    ubo_offset: u32,
    ubo_size: u32,
    deform_ubo: Option<(OreResourceKey, u32, u32)>,
    morph_view: Option<OreResourceKey>,
    views: [OreResourceKey; 6],
    samplers: [OreResourceKey; 6],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct CachedShadowBgKey {
    layout: OreResourceKey,
    ubo: OreResourceKey,
    ubo_offset: u32,
    ubo_size: u32,
    deform_ubo: Option<(OreResourceKey, u32, u32)>,
    morph_view: Option<OreResourceKey>,
    base_view: OreResourceKey,
    base_sampler: OreResourceKey,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedBg1TextureKey {
    binding: u8,
    image_identity: usize,
    deferred_id: Option<u32>,
    deferred_generation: Option<u32>,
    width: u32,
    height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedBg1MaterialKey {
    layout: OreResourceKey,
    fallback_view: OreResourceKey,
    fallback_sampler: OreResourceKey,
    user_textures: [Option<CachedBg1TextureKey>; MAX_GROUP1_USER_TEXTURES],
}

type CachedBg1UboKey = Option<(OreResourceKey, u32, u32)>;

struct CachedBg1SlabBindGroup {
    mat_ubo: CachedBg1UboKey,
    bind_group: AnyResourceHandle,
    deferred_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    last_used_frame: u64,
}

struct CachedBg1Entry {
    key: CachedBg1MaterialKey,
    // Drop in consumer-before-producer order: bind groups -> wrapped views ->
    // retained images so deferred DestroyResource commands release dependents
    // before their underlying image backing.
    slab_bgs: Vec<CachedBg1SlabBindGroup>,
    wrapped_views: Vec<(u8, AnyResourceHandle)>,
    _retained_images: Vec<Rc<dyn RenderImage>>,
    /// Frame commit token of the deferred recording frame that emitted
    /// `WrapCanvasView` / `WrapImageView` for `wrapped_views` (`None` on immediate
    /// contexts or sessionless recorders without a commit token). On later
    /// frames, entries whose view-creation frame never committed are
    /// evicted so unbacked replay textures, skipped frames, or abandoned
    /// frames re-record cleanly instead of pinning unresolved handles.
    views_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    last_used_frame: u64,
}

struct CachedBgMapEntry {
    bind_group: AnyResourceHandle,
    last_used_frame: u64,
    deferred_commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

enum PendingBg1Insert {
    NewMaterial(CachedBg1Entry),
    AttachSlab {
        mat_key: CachedBg1MaterialKey,
        slab_bg: CachedBg1SlabBindGroup,
        frame_seq: u64,
    },
}

fn layout_binding_ubo_info(layout: &AnyResourceHandle, binding: u32) -> Option<(bool, u32)> {
    let base = layout.bindGroupLayoutBase()?;
    let entry = base.findEntry(binding)?;
    if entry.kind == BindingKind::uniformBuffer {
        Some((entry.hasDynamicOffset, entry.minBindingSize))
    } else {
        None
    }
}

fn layout_binding0_ubo_info(layout: &AnyResourceHandle) -> Option<(bool, u32)> {
    layout_binding_ubo_info(layout, 0)
}

fn collect_layout_user_textures<'a>(
    layout1: &AnyResourceHandle,
    user_textures: &'a [ShaderHookTextureBinding<'a>],
) -> (
    [Option<&'a ShaderHookTextureBinding<'a>>; MAX_GROUP1_USER_TEXTURES],
    usize,
) {
    let mut active = [None; MAX_GROUP1_USER_TEXTURES];
    if user_textures.is_empty() {
        return (active, 0);
    }
    let Some(base) = layout1.bindGroupLayoutBase() else {
        return (active, 0);
    };
    let mut count = 0usize;
    for entry in base.entries() {
        if entry.kind == BindingKind::sampledTexture && (1..=7).contains(&entry.binding) {
            let b = entry.binding as u8;
            let idx = usize::from(b - 1);
            if active[idx].is_some() {
                continue;
            }
            if let Some(tex) = user_textures.iter().find(|t| t.binding == b) {
                active[idx] = Some(tex);
                count += 1;
            }
        }
    }
    (active, count)
}

fn lookup_or_touch_bg_map<K: Eq + std::hash::Hash>(
    map: &mut HashMap<K, CachedBgMapEntry>,
    key: &K,
    frame_seq: u64,
) -> Option<AnyResourceHandle> {
    let entry = map.get_mut(key)?;
    entry.last_used_frame = frame_seq;
    Some(entry.bind_group.clone())
}

fn insert_bg_map<K: Eq + std::hash::Hash + Copy>(
    map: &mut HashMap<K, CachedBgMapEntry>,
    key: K,
    bg: AnyResourceHandle,
    frame_seq: u64,
    deferred_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    max_entries: usize,
) {
    if map.len() >= max_entries
        && !map.contains_key(&key)
        && let Some(oldest_key) = map
            .iter()
            .min_by_key(|(_, entry)| entry.last_used_frame)
            .map(|(k, _)| *k)
    {
        map.remove(&oldest_key);
    }
    map.insert(
        key,
        CachedBgMapEntry {
            bind_group: bg,
            last_used_frame: frame_seq,
            deferred_commit_token,
        },
    );
}

fn upsert_cached_bg1_slab(
    slab_bgs: &mut Vec<CachedBg1SlabBindGroup>,
    slab_bg: CachedBg1SlabBindGroup,
    per_material_slab_cap: usize,
) {
    if let Some(existing) = slab_bgs.iter_mut().find(|s| s.mat_ubo == slab_bg.mat_ubo) {
        *existing = slab_bg;
        return;
    }
    let cap = per_material_slab_cap.max(1);
    while slab_bgs.len() >= cap {
        let Some((oldest_idx, _)) = slab_bgs
            .iter()
            .enumerate()
            .min_by_key(|(_, s)| s.last_used_frame)
        else {
            break;
        };
        slab_bgs.swap_remove(oldest_idx);
    }
    slab_bgs.push(slab_bg);
}

fn enforce_bg1_total_slab_budget(entries: &mut Vec<CachedBg1Entry>, max_total: usize) {
    let mut total: usize = entries.iter().map(|e| e.slab_bgs.len()).sum();
    while total > max_total {
        let victim = entries
            .iter()
            .enumerate()
            .flat_map(|(ei, e)| {
                e.slab_bgs
                    .iter()
                    .enumerate()
                    .map(move |(si, sb)| (sb.last_used_frame, e.last_used_frame, ei, si))
            })
            .min_by_key(|&(sb_frame, mat_frame, ei, _)| {
                (sb_frame, mat_frame, std::cmp::Reverse(ei))
            });
        let Some((_, _, ei, si)) = victim else {
            break;
        };
        entries[ei].slab_bgs.swap_remove(si);
        if entries[ei].slab_bgs.is_empty() {
            entries.remove(ei);
        }
        total = total.saturating_sub(1);
    }
}

fn insert_cached_bg1(
    entries: &mut Vec<CachedBg1Entry>,
    entry: CachedBg1Entry,
    per_material_slab_cap: usize,
) {
    if let Some(pos) = entries.iter().position(|e| e.key == entry.key) {
        entries[pos].last_used_frame = entry.last_used_frame;
        for sb in entry.slab_bgs {
            upsert_cached_bg1_slab(&mut entries[pos].slab_bgs, sb, per_material_slab_cap);
        }
        if pos != 0 {
            entries[..=pos].rotate_right(1);
        }
        enforce_bg1_total_slab_budget(entries, MAX_CACHED_BG1_TOTAL_SLABS);
        return;
    }
    while entries.len() >= MAX_CACHED_BG1_ENTRIES {
        entries.pop();
    }
    entries.insert(0, entry);
    enforce_bg1_total_slab_budget(entries, MAX_CACHED_BG1_TOTAL_SLABS);
}

fn attach_cached_bg1_slab(
    entries: &mut Vec<CachedBg1Entry>,
    mat_key: CachedBg1MaterialKey,
    slab_bg: CachedBg1SlabBindGroup,
    frame_seq: u64,
    per_material_slab_cap: usize,
) {
    if let Some(pos) = entries.iter().position(|e| e.key == mat_key) {
        entries[pos].last_used_frame = frame_seq;
        upsert_cached_bg1_slab(&mut entries[pos].slab_bgs, slab_bg, per_material_slab_cap);
        if pos != 0 {
            entries[..=pos].rotate_right(1);
        }
        enforce_bg1_total_slab_budget(entries, MAX_CACHED_BG1_TOTAL_SLABS);
    }
}

#[derive(Default)]
struct SurfaceModelBindGroupCache {
    cached_bg0: HashMap<CachedBg0Key, CachedBgMapEntry>,
    cached_shadow_bgs: HashMap<CachedShadowBgKey, CachedBgMapEntry>,
}

#[derive(Default)]
struct SurfaceModelBindGroupCacheCell(RefCell<SurfaceModelBindGroupCache>);

impl Model3dAssetEvictionObserver for SurfaceModelBindGroupCacheCell {
    fn on_shared_model_assets_evicted(&self) {
        if let Ok(mut cache) = self.0.try_borrow_mut() {
            cache.cached_bg0.clear();
            cache.cached_shadow_bgs.clear();
        }
    }
}

struct DynamicVertexSlot {
    buffer: AnyResourceHandle,
    capacity: u32,
    revision: Option<u64>,
    alloc_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    update_commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

/// Per-`<scene3d>` instance retained GPU targets and per-draw buffer pools.
#[derive(Default)]
pub struct Scene3dSurfaceState {
    color: Option<RetainedTarget>,
    msaa_color: Option<RetainedMsaaColorTarget>,
    depth: Option<RetainedDepthTarget>,
    shadow_color: Option<RetainedShadowColorTarget>,
    shadow_depth: Option<RetainedDepthTarget>,
    procedural_meshes: CompactU64HashMap<u64, UploadedProceduralMesh>,
    ubo_slab_ring: Scene3dUboSlabRing,
    dynamic_vbs: Vec<Option<DynamicVertexSlot>>,
    instance_vbs: Vec<Option<(AnyResourceHandle, u32)>>,
    cached_instance_vbs: CompactU64HashMap<u64, (AnyResourceHandle, u32, u64)>,
    /// Shared zero-filled `SkinIn` (24 B/vert) vertex buffer bound to Slot 1 for
    /// morph-only GPU-deformed draws that carry no `JOINTS_0`/`WEIGHTS_0` stream.
    dummy_skin_vb: Option<(
        AnyResourceHandle,
        u32,
        Option<Arc<DeferredFrameCommitToken>>,
    )>,
    bg_cache_ore: Option<WeakOreContextHandle>,
    bg_cache_generation: u64,
    bg_cache_assets_generation: u64,
    bg_cache_assets_ptr: usize,
    model_bg_cache: Rc<SurfaceModelBindGroupCacheCell>,
    cached_bg1: Vec<CachedBg1Entry>,
    frame_seq: u64,
    last_sample_count: Option<u32>,
    last_confirmed_max_samples: Option<u32>,
    last_memoryless_targets: Option<bool>,
}

impl Scene3dSurfaceState {
    fn clear_bind_group_caches(&mut self) {
        let mut model_bgs = self.model_bg_cache.0.borrow_mut();
        model_bgs.cached_bg0.clear();
        model_bgs.cached_shadow_bgs.clear();
        drop(model_bgs);
        self.cached_bg1.clear();
    }

    fn prune_bind_groups_for_ubo(&mut self, dead_ubo: OreResourceKey) {
        let mut model_bgs = self.model_bg_cache.0.borrow_mut();
        model_bgs
            .cached_bg0
            .retain(|k, _| k.ubo != dead_ubo && k.deform_ubo.map(|(u, _, _)| u) != Some(dead_ubo));
        model_bgs
            .cached_shadow_bgs
            .retain(|k, _| k.ubo != dead_ubo && k.deform_ubo.map(|(u, _, _)| u) != Some(dead_ubo));
        drop(model_bgs);
        for entry in &mut self.cached_bg1 {
            entry
                .slab_bgs
                .retain(|sb| sb.mat_ubo.map(|(k, _, _)| k) != Some(dead_ubo));
        }
        self.cached_bg1.retain(|e| !e.slab_bgs.is_empty());
    }

    /// Evicts any UBO slab chunks and cached BindGroups created in a prior
    /// deferred recording frame whose `deferred_commit_token` never committed
    /// (e.g. an abandoned or skipped frame during ring warmup), releasing
    /// consumer BindGroups before dropping slab buffers.
    fn evict_uncommitted_deferred_resources(
        &mut self,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) {
        {
            let mut model_bgs = self.model_bg_cache.0.borrow_mut();
            model_bgs.cached_bg0.retain(|_, entry| {
                !is_deferred_token_uncommitted(
                    entry.deferred_commit_token.as_ref(),
                    current_token,
                )
            });
            model_bgs.cached_shadow_bgs.retain(|_, entry| {
                !is_deferred_token_uncommitted(
                    entry.deferred_commit_token.as_ref(),
                    current_token,
                )
            });
        }
        self.cached_bg1.retain_mut(|entry| {
            if is_deferred_token_uncommitted(entry.views_commit_token.as_ref(), current_token) {
                return false;
            }
            entry.slab_bgs.retain(|sb| {
                !is_deferred_token_uncommitted(sb.deferred_commit_token.as_ref(), current_token)
            });
            !entry.slab_bgs.is_empty()
        });
        for slot in 0..SCENE3D_UBO_RING_SLOTS {
            let first_bad = self.ubo_slab_ring.frames[slot]
                .chunks
                .iter()
                .position(|c| {
                    is_deferred_token_uncommitted(c.deferred_commit_token.as_ref(), current_token)
                });
            if let Some(start_ci) = first_bad {
                let drained: Vec<UboSlabChunk> = self.ubo_slab_ring.frames[slot]
                    .chunks
                    .drain(start_ci..)
                    .collect();
                for chunk in &drained {
                    self.prune_bind_groups_for_ubo(ore_resource_key(&chunk.buffer));
                }
                drop(drained);
            }
        }
        // Invalidate dynamic VBs whose allocation or latest update was recorded
        // in an abandoned deferred frame so stale revisions are never reused.
        for slot in &mut self.dynamic_vbs {
            if let Some(entry) = slot.as_mut() {
                if is_deferred_token_uncommitted(entry.alloc_commit_token.as_ref(), current_token) {
                    *slot = None;
                } else if is_deferred_token_uncommitted(
                    entry.update_commit_token.as_ref(),
                    current_token,
                ) {
                    entry.revision = None;
                    entry.update_commit_token = None;
                }
            }
        }
        if self
            .dummy_skin_vb
            .as_ref()
            .is_some_and(|(_, _, tok)| is_deferred_token_uncommitted(tok.as_ref(), current_token))
        {
            self.dummy_skin_vb = None;
        }
    }

    pub fn current_canvas(&self) -> Option<&RenderCanvasHandle> {
        self.color.as_ref().map(|t| &t.canvas)
    }

    /// Returns the MSAA sample count used by the most recent completed GPU pass
    /// on this surface, or `None` before the first render / after `release_targets()`.
    pub fn last_sample_count(&self) -> Option<u32> {
        self.last_sample_count
    }

    /// Returns the ORE device's confirmed `maxSamples` capability observed when the
    /// most recent GPU pass completed on this surface.
    pub fn last_confirmed_max_samples(&self) -> Option<u32> {
        self.last_confirmed_max_samples
    }

    /// Returns whether the ORE device reported `memorylessRenderTargets` when
    /// the most recent GPU pass completed on this surface.
    pub fn last_memoryless_targets(&self) -> Option<bool> {
        self.last_memoryless_targets
    }

    /// Evicts a single retained procedural mesh buffer pair from this surface.
    pub fn invalidate_procedural_mesh(&mut self, mesh_id: u64) {
        self.procedural_meshes.remove(&mesh_id);
    }

    pub fn has_procedural_mesh(&self, mesh_id: u64) -> bool {
        self.procedural_meshes.contains_key(&mesh_id)
    }

    /// Evicts a single cached instance-batch vertex buffer from this surface.
    pub fn invalidate_instance_batch(&mut self, batch_id: u64) {
        self.cached_instance_vbs.remove(&batch_id);
    }

    pub fn has_instance_batch(&self, batch_id: u64) -> bool {
        self.cached_instance_vbs.contains_key(&batch_id)
    }

    /// Drops cached Group 1 bind groups that retain user `RenderImage`s and
    /// wrapped GPU texture views (called synchronously when the image asset
    /// registry replaces or unregisters an image so superseded textures are
    /// never pinned across frames).
    pub fn clear_user_texture_bind_groups(&mut self) {
        self.cached_bg1.retain(|e| e._retained_images.is_empty());
    }

    /// Releases all GPU render targets and dynamic scratch buffers (e.g. on `Sleep`).
    pub fn release_targets(&mut self) {
        // Drop bind groups before UBO slabs and render targets so deferred
        // DestroyResource commands release consumers before producers.
        self.clear_bind_group_caches();
        self.ubo_slab_ring.clear();
        self.color = None;
        self.msaa_color = None;
        self.depth = None;
        self.shadow_color = None;
        self.shadow_depth = None;
        self.procedural_meshes.clear();
        self.dynamic_vbs.clear();
        self.instance_vbs.clear();
        self.cached_instance_vbs.clear();
        self.dummy_skin_vb = None;
        self.bg_cache_ore = None;
        self.bg_cache_assets_ptr = 0;
        self.frame_seq = 0;
        self.last_sample_count = None;
        self.last_confirmed_max_samples = None;
        self.last_memoryless_targets = None;
    }
}

/// Shared ORE pipeline, glTF asset, and custom material cache
/// for all `<scene3d>` instances owned by a scene.
#[derive(Default)]
pub struct Scene3dGpuCache {
    pbr_pipelines: CompactU64HashMap<u32, CompiledScene3dPipelines>,
    shadow_pipelines: Option<CompiledShadowPipelines>,
    custom_materials: CompactU64HashMap<(u32, u32), CompiledScene3dPipelines>,
    failed_custom_materials: CompactU64HashSet<(u32, u32)>,
    custom_material_failure_generation: u64,
    bind_group_cache_generation: u64,
    uploaded_assets: SharedModel3dAssetCache,
    fallback_white_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
    fallback_normal_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
    fallback_morph_tex: Option<(
        AnyResourceHandle,
        AnyResourceHandle,
        Option<Arc<DeferredFrameCommitToken>>,
    )>,
    contact_shadow_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
    contact_shadow_sampler: Option<AnyResourceHandle>,
    fallback_sampler: Option<AnyResourceHandle>,
    shadow_nearest_sampler: Option<AnyResourceHandle>,
}

#[inline]
fn draw_casts_directional_shadow(draw: &Scene3dPassDraw<'_>) -> bool {
    draw.cast_shadow
        && !draw.blend_mode.is_transparent()
        && !draw
            .custom_material
            .as_ref()
            .is_some_and(|m| m.interface.material_flags.has_vertex_hook)
}

/// One exact `(blend_mode, double_sided, mirrored, instanced, deformed)`
/// pipeline variant needed for a custom `Material3d` shader on an upcoming frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomMaterialVariantSpec {
    pub blend_mode: Scene3dBlendMode,
    pub double_sided: bool,
    pub mirrored: bool,
    pub instanced: bool,
    pub deformed: bool,
}

/// Descriptor passed to [`Scene3dGpuCache::prepare_custom_materials_for_samples`]
/// so only the exact PSO variant(s) needed by live materials are pre-validated
/// instead of eagerly compiling all 16 permutations.
pub struct CustomMaterialPrepareSpec<'a> {
    pub asset_id: u32,
    pub artifact_bytes: &'a [u8],
    pub provenance: Option<&'a GpuCanvasShaderProvenance>,
    pub required_variants: Vec<CustomMaterialVariantSpec>,
}

/// Descriptor passed to [`Scene3dGpuCache::prewarm_custom_materials`] to kick off
/// asynchronous background compilation of `Material3d` shader libraries and their
/// canonical render pipelines off the render/transition critical path.
pub struct Material3dPrewarmSpec<'a> {
    pub asset_id: u32,
    pub artifact_bytes: &'a [u8],
    pub provenance: Option<&'a GpuCanvasShaderProvenance>,
    pub blend_mode: Scene3dBlendMode,
    pub double_sided: bool,
    /// When `true`, prewarm the 2-vertex-buffer `vs_main_instanced` pipeline
    /// used by `InstanceBatch3D` draws.
    pub instanced: bool,
    /// When `true`, prewarm the 2-vertex-buffer `vs_main_deformed` pipeline
    /// used by GPU-skinned/morphed `.glb` draws.
    pub deformed: bool,
    /// When `true`, marks this variant as speculative (dynamic `AlphaBlend`,
    /// secondary `instanced`, or deferred route) so bounded caches never evict
    /// active Frame-0 PSOs to admit it.
    pub speculative: bool,
    /// Target MSAA sample count (`1` or `4`) to prewarm for this material;
    /// clamped cleanly to the ORE device's confirmed `maxSamples`.
    pub sample_count: u32,
}

/// Resolves the concrete immediate ORE context suitable for asynchronous shader
/// prewarming: prefers `factory.render_context()`'s live ORE context when `factory`
/// is a deferred recording session (e.g. Apple Metal CAPI) and falls back to
/// `factory.ore()`.
pub fn resolve_prewarm_ore(factory: &mut dyn Factory) -> Option<OreContextHandle> {
    factory
        .render_context()
        .and_then(|rc| rc.try_with_factory(|f| f.ore()).flatten())
        .or_else(|| factory.ore())
}

impl Scene3dGpuCache {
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

    pub fn invalidate_model_asset(&mut self, asset_id: u32) {
        self.uploaded_assets.remove_asset(asset_id);
    }

    pub fn invalidate_shader_asset(&mut self, asset_id: u32) {
        self.custom_materials.retain(|(id, _), _| id != asset_id);
        self.failed_custom_materials
            .retain(|(id, _)| id != asset_id);
        self.bind_group_cache_generation = self.bind_group_cache_generation.wrapping_add(1);
    }

    /// Returns the active ORE device's confirmed maximum MSAA sample count (`1` when
    /// running headless or before a deferred context binds to a device).
    pub fn confirmed_max_samples(&self, factory: &mut dyn Factory) -> u32 {
        let Some(ore) = factory.ore() else {
            return 1;
        };
        ore_confirmed_max_samples(&*ore.borrow())
    }

    /// Returns whether the active ORE device supports tile-memory-only
    /// (`MTLStorageMode::Memoryless`) transient render-target attachments.
    pub fn supports_memoryless_targets(&self, factory: &mut dyn Factory) -> bool {
        let Some(ore) = factory.ore() else {
            return false;
        };
        ore_supports_memoryless_render_targets(&*ore.borrow())
    }

    /// Returns the required dynamic UBO byte offset alignment for the active ORE device
    /// (always at least `256` bytes and a multiple of `minUniformBufferOffsetAlignment`).
    pub fn dynamic_ubo_alignment(&self, factory: &mut dyn Factory) -> u32 {
        let Some(ore) = factory.ore() else {
            return SCENE3D_MIN_DYNAMIC_UBO_ALIGNMENT;
        };
        scene3d_dynamic_ubo_alignment_for_context(&*ore.borrow())
    }

    /// Selects the MSAA sample count (`4` or `1`) for `(width, height, directional_shadow)`
    /// given `reserved_non_target_bytes`, respecting both confirmed device capabilities
    /// and the 64 MiB per-scene GPU budget.
    pub fn select_sample_count(
        &self,
        factory: &mut dyn Factory,
        width: u32,
        height: u32,
        directional_shadow: bool,
        reserved_non_target_bytes: u64,
    ) -> u32 {
        let max_samples = self.confirmed_max_samples(factory);
        let memoryless_targets = self.supports_memoryless_targets(factory);
        let w = width.min(MAX_SCENE3D_TARGET_DIMENSION);
        let h = height.min(MAX_SCENE3D_TARGET_DIMENSION);
        select_scene3d_sample_count(
            max_samples,
            memoryless_targets,
            w,
            h,
            directional_shadow,
            reserved_non_target_bytes,
        )
    }

    /// Monotonic counter incremented whenever a custom `Material3d` shader
    /// fails validation or drops instanced support, allowing cached sibling
    /// `<scene3d>` surfaces sharing that shader to invalidate cleanly.
    pub fn custom_material_failure_generation(&self) -> u64 {
        self.custom_material_failure_generation
    }

    /// Returns `true` if custom material `asset_id` permanently failed GPU
    /// pipeline compilation for `sample_count`.
    pub fn is_custom_material_failed_for_samples(&self, asset_id: u32, sample_count: u32) -> bool {
        self.failed_custom_materials
            .contains(&(asset_id, sample_count.max(1)))
    }

    /// Returns whether compiled custom material `asset_id` has an instanced
    /// pipeline (`Some(true)`), lacks one and falls back to static PBR (`Some(false)`),
    /// or has not yet been compiled on GPU (`None`) for `sample_count`.
    pub fn custom_material_supports_instancing_for_samples(
        &self,
        asset_id: u32,
        sample_count: u32,
    ) -> Option<bool> {
        self.custom_materials
            .get(&(asset_id, sample_count.max(1)))
            .map(|p| p.instanced.is_some())
    }

    /// Returns whether compiled custom material `asset_id` has a GPU-deformed
    /// (`vs_main_deformed`) pipeline (`Some(true)`), lacks one and falls back to
    /// CPU vertex deformation (`Some(false)`), or has not yet been compiled on
    /// GPU (`None`) for `sample_count`.
    pub fn custom_material_supports_deformation_for_samples(
        &self,
        asset_id: u32,
        sample_count: u32,
    ) -> Option<bool> {
        self.custom_materials
            .get(&(asset_id, sample_count.max(1)))
            .map(|p| p.deformed.is_some())
    }

    /// Pre-compile any uncompiled custom `Material3d` shaders and exact variants
    /// referenced by the upcoming frame for `sample_count` on the active ORE
    /// backend BEFORE `Scene3dTable::draw_scene3d` executes the pass.
    ///
    /// Compiles each shader module once and validates ONLY the exact requested
    /// `(blend_mode, double_sided, mirrored, instanced)` variants (typically 1
    /// PSO per material instead of all 16 permutations).
    ///
    /// Returns `true` if any custom material was newly evicted (or lost
    /// instanced pipeline support) during this call, signaling callers that
    /// already constructed draw packets to rebuild them with accurate fallback
    /// alpha modes, culling, UBOs, and shadow eligibility.
    pub fn prepare_custom_materials_for_samples(
        &mut self,
        factory: &mut dyn Factory,
        materials: &[CustomMaterialPrepareSpec<'_>],
        sample_count: u32,
    ) -> bool {
        if materials.is_empty() {
            return false;
        }
        let Some(ore) = factory.ore() else {
            return false;
        };
        let (profile, target_format, max_samples) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
                ore_confirmed_max_samples(&*ctx),
            )
        };
        let samples = if sample_count >= SCENE3D_MSAA_SAMPLES && max_samples >= SCENE3D_MSAA_SAMPLES
        {
            SCENE3D_MSAA_SAMPLES
        } else {
            1
        };
        let mut invalidated_any = false;
        for spec in materials {
            if self.ensure_custom_material_compiled(
                &ore,
                spec.asset_id,
                spec.artifact_bytes,
                spec.provenance.cloned(),
                profile,
                target_format,
                samples,
                &spec.required_variants,
            ) {
                invalidated_any = true;
            }
        }
        invalidated_any
    }

    /// Enqueues asynchronous background compilation for registered `Material3d`
    /// shader modules and their requested non-instanced or instanced PSO
    /// variants when `ore` supports background prewarming (e.g. Apple Metal
    /// `ContextMetal`). Returns a per-spec admission vector (`true` when
    /// admitted or non-retryable, `false` when declined by bounded cache
    /// capacity so callers may retry later).
    pub fn prewarm_custom_materials(
        &self,
        ore: &OreContextHandle,
        specs: &[Material3dPrewarmSpec<'_>],
    ) -> Vec<bool> {
        if specs.is_empty() {
            return Vec::new();
        }
        let (supports, has_capacity, profile, target_format, max_samples) = {
            let ctx = ore.borrow();
            (
                ctx.supportsShaderPrewarm(),
                ctx.hasShaderPrewarmCapacity(),
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
                ore_confirmed_max_samples(&*ctx),
            )
        };
        if !supports || !has_capacity {
            return vec![false; specs.len()];
        }
        let max_supported_samples = if max_samples >= SCENE3D_MSAA_SAMPLES {
            SCENE3D_MSAA_SAMPLES
        } else {
            1
        };
        let v_attrs: Vec<(u32, u32, VertexFormat)> = pbr_vertex_attributes()
            .into_iter()
            .map(|a| (a.shaderSlot, a.offset, a.format))
            .collect();
        let vb_hint = ShaderPrewarmVertexBufferHint {
            stride: SCENE3D_VERTEX_STRIDE,
            step_mode: VertexStepMode::vertex,
            attributes: v_attrs,
        };
        let i_attrs: Vec<(u32, u32, VertexFormat)> = instance_vertex_attributes()
            .into_iter()
            .map(|a| (a.shaderSlot, a.offset, a.format))
            .collect();
        let inst_vb_hint = ShaderPrewarmVertexBufferHint {
            stride: SCENE3D_INSTANCE_STRIDE,
            step_mode: VertexStepMode::instance,
            attributes: i_attrs,
        };
        let s_attrs: Vec<(u32, u32, VertexFormat)> = skin_vertex_attributes()
            .into_iter()
            .map(|a| (a.shaderSlot, a.offset, a.format))
            .collect();
        let skin_vb_hint = ShaderPrewarmVertexBufferHint {
            stride: SCENE3D_SKIN_STRIDE,
            step_mode: VertexStepMode::vertex,
            attributes: s_attrs,
        };
        let mut decoded_cache: CompactU64HashMap<u32, Option<GpuCanvasShaderArtifact>> =
            CompactU64HashMap::new();
        let mut admitted = Vec::with_capacity(specs.len());
        for spec in specs {
            let sample_count = if spec.sample_count >= SCENE3D_MSAA_SAMPLES
                && max_supported_samples >= SCENE3D_MSAA_SAMPLES
            {
                SCENE3D_MSAA_SAMPLES
            } else {
                1
            };
            if !decoded_cache.contains_key(&spec.asset_id) {
                let decoded = decode_hook_artifact(
                    spec.asset_id,
                    spec.artifact_bytes,
                    spec.provenance.cloned(),
                    profile,
                )
                .ok();
                decoded_cache.insert(spec.asset_id, decoded);
            }
            let Some(artifact) = decoded_cache.get(&spec.asset_id).and_then(Option::as_ref) else {
                // Corrupt or unsupported artifacts are not retryable.
                admitted.push(true);
                continue;
            };
            let source_bytes: &[u8] = match artifact {
                GpuCanvasShaderArtifact::TrustedAppleMetal(s) => s.source().as_bytes(),
                GpuCanvasShaderArtifact::WebGpu(s) => s.source.as_bytes(),
                GpuCanvasShaderArtifact::TrustedVulkanSpirV(s) => s.code(),
                GpuCanvasShaderArtifact::WebGl2(_) => {
                    admitted.push(true);
                    continue;
                }
            };
            let vs_entry = if spec.deformed {
                let Some(entry) = artifact.entries().iter().find(|e| {
                    e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_deformed"
                }) else {
                    admitted.push(true);
                    continue;
                };
                Some(entry.physical_entry_point.clone())
            } else if spec.instanced {
                let Some(entry) = artifact.entries().iter().find(|e| {
                    e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_instanced"
                }) else {
                    // Shader has no instanced entry point; nothing to prewarm.
                    admitted.push(true);
                    continue;
                };
                Some(entry.physical_entry_point.clone())
            } else {
                artifact
                    .entries()
                    .iter()
                    .find(|e| {
                        e.stage == GpuCanvasShaderStage::Vertex
                            && e.logical_entry_point == "vs_main"
                    })
                    .or_else(|| {
                        artifact
                            .entries()
                            .iter()
                            .find(|e| e.stage == GpuCanvasShaderStage::Vertex)
                    })
                    .map(|e| e.physical_entry_point.clone())
            };
            let fs_entry = artifact
                .entries()
                .iter()
                .find(|e| {
                    e.stage == GpuCanvasShaderStage::Fragment && e.logical_entry_point == "fs_main"
                })
                .or_else(|| {
                    artifact
                        .entries()
                        .iter()
                        .find(|e| e.stage == GpuCanvasShaderStage::Fragment)
                })
                .map(|e| e.physical_entry_point.clone());
            let vertex_buffers = if spec.deformed {
                vec![vb_hint.clone(), skin_vb_hint.clone()]
            } else if spec.instanced {
                vec![vb_hint.clone(), inst_vb_hint.clone()]
            } else {
                vec![vb_hint.clone()]
            };
            let pipeline_hint = vs_entry.map(|vertex_entry| {
                let transparent = spec.blend_mode.is_transparent();
                ShaderPrewarmPipelineHint {
                    vertex_entry,
                    fragment_entry: fs_entry,
                    vertex_buffers,
                    color_targets: vec![ColorTargetState {
                        format: target_format,
                        blendEnabled: transparent,
                        blend: scene3d_blend_state(spec.blend_mode),
                        writeMask: ColorWriteMask::all,
                    }],
                    depth_format: TextureFormat::depth32float,
                    sample_count,
                    label: Some("nuxie.scene3d.material".to_owned()),
                    speculative: spec.speculative,
                }
            });
            let (ok, still_has_capacity) = {
                let mut ctx = ore.borrow_mut();
                let ok = ctx.prewarmShaderSource(source_bytes, pipeline_hint.as_ref());
                let cap = ok || ctx.hasShaderPrewarmCapacity();
                (ok, cap)
            };
            admitted.push(ok);
            if !still_has_capacity || (!ok && spec.speculative) {
                admitted.resize(specs.len(), false);
                break;
            }
        }
        admitted
    }

    /// Compiles/validates the requested variants for `(asset_id, sample_count)`.
    /// Returns `true` iff this call newly evicted the material into
    /// `failed_custom_materials` or dropped `instanced = None`.
    #[allow(clippy::too_many_arguments)]
    fn ensure_custom_material_compiled(
        &mut self,
        ore: &OreContextHandle,
        asset_id: u32,
        artifact_bytes: &[u8],
        provenance: Option<GpuCanvasShaderProvenance>,
        profile: GpuCanvasShaderProfile,
        target_format: TextureFormat,
        sample_count: u32,
        required_variants: &[CustomMaterialVariantSpec],
    ) -> bool {
        let key = (asset_id, sample_count);
        if self.failed_custom_materials.contains(&key) {
            return false;
        }
        if let Some(pipes) = self.custom_materials.get_mut(&key) {
            let mut ctx = ore.borrow_mut();
            let mut invalidated = false;
            for &v in required_variants {
                if v.deformed {
                    if let Some(def) = pipes.deformed.as_mut()
                        && def
                            .ensure_variant(&mut *ctx, v.blend_mode, v.double_sided, v.mirrored)
                            .is_err()
                    {
                        pipes.deformed = None;
                        self.custom_material_failure_generation =
                            self.custom_material_failure_generation.wrapping_add(1);
                        self.bind_group_cache_generation =
                            self.bind_group_cache_generation.wrapping_add(1);
                        invalidated = true;
                    }
                } else if v.instanced {
                    if let Some(inst) = pipes.instanced.as_mut()
                        && inst
                            .ensure_variant(&mut *ctx, v.blend_mode, v.double_sided, v.mirrored)
                            .is_err()
                    {
                        pipes.instanced = None;
                        self.custom_material_failure_generation =
                            self.custom_material_failure_generation.wrapping_add(1);
                        self.bind_group_cache_generation =
                            self.bind_group_cache_generation.wrapping_add(1);
                        invalidated = true;
                    }
                } else if pipes
                    .non_instanced
                    .ensure_variant(&mut *ctx, v.blend_mode, v.double_sided, v.mirrored)
                    .is_err()
                {
                    drop(ctx);
                    self.custom_materials.remove(&key);
                    self.bind_group_cache_generation =
                        self.bind_group_cache_generation.wrapping_add(1);
                    if self.failed_custom_materials.insert(key) {
                        self.custom_material_failure_generation =
                            self.custom_material_failure_generation.wrapping_add(1);
                    }
                    return true;
                }
            }
            return invalidated;
        }
        let requested_instanced = required_variants.iter().any(|v| v.instanced);
        let requested_deformed = required_variants.iter().any(|v| v.deformed);
        match compile_custom_material_pipelines(
            ore,
            asset_id,
            artifact_bytes,
            provenance,
            profile,
            target_format,
            sample_count,
            required_variants,
        ) {
            Ok(compiled) => {
                let dropped_instanced = requested_instanced && compiled.instanced.is_none();
                let dropped_deformed = requested_deformed && compiled.deformed.is_none();
                if dropped_instanced || dropped_deformed {
                    self.custom_material_failure_generation =
                        self.custom_material_failure_generation.wrapping_add(1);
                }
                self.custom_materials.insert(key, compiled);
                dropped_instanced || dropped_deformed
            }
            Err(_) => {
                if self.failed_custom_materials.insert(key) {
                    self.custom_material_failure_generation =
                        self.custom_material_failure_generation.wrapping_add(1);
                }
                true
            }
        }
    }

    pub fn clear(&mut self) {
        self.pbr_pipelines.clear();
        self.shadow_pipelines = None;
        self.custom_materials.clear();
        self.failed_custom_materials.clear();
        self.bind_group_cache_generation = self.bind_group_cache_generation.wrapping_add(1);
        self.uploaded_assets.clear_assets();
        self.fallback_white_tex = None;
        self.fallback_normal_tex = None;
        self.fallback_morph_tex = None;
        self.contact_shadow_tex = None;
        self.contact_shadow_sampler = None;
        self.fallback_sampler = None;
        self.shadow_nearest_sampler = None;
    }

    /// Executes optional Pass 0 (1024x1024 directional shadow depth pack) and
    /// Pass 1 (main color + depth PBR/Material3D pass) into `state.color`.
    /// Returns `Ok(None)` cleanly on headless/recording factories (`factory.ore().is_none()`).
    pub fn execute_pass(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut Scene3dSurfaceState,
        params: &Scene3dPassParams<'_>,
    ) -> Result<Option<RenderCanvasHandle>, String> {
        let width = params.width.min(MAX_SCENE3D_TARGET_DIMENSION);
        let height = params.height.min(MAX_SCENE3D_TARGET_DIMENSION);
        if width == 0 || height == 0 {
            return Ok(None);
        }
        let Some(ore) = factory.ore() else {
            return Ok(None);
        };
        let deferred_commit_token = factory
            .canvas_content_host()
            .and_then(|host| host.borrow().deferred_frame_commit_token());

        if params.draws.len() > MAX_SCENE3D_DRAWS_PER_FRAME {
            return Err(format!(
                "scene3d per-frame draw cap exceeded ({} > {MAX_SCENE3D_DRAWS_PER_FRAME})",
                params.draws.len()
            ));
        }

        let want_shadow =
            params.directional_shadow && params.draws.iter().any(draw_casts_directional_shadow);
        if !want_shadow && (state.shadow_color.is_some() || state.shadow_depth.is_some()) {
            // Release previously allocated directional shadow targets when switching
            // to contact shadows or no shadows so they never remain unaccounted in GPU memory.
            state.shadow_color = None;
            state.shadow_depth = None;
            let mut model_bgs = state.model_bg_cache.0.borrow_mut();
            model_bgs.cached_shadow_bgs.clear();
            model_bgs.cached_bg0.clear();
        }

        // If the active ORE context changed (e.g. new deferred session), drop
        // cached bind groups and UBO slab buffers belonging to the old context
        // BEFORE projecting retained GPU memory or uploading new slices.
        if state
            .bg_cache_ore
            .as_ref()
            .is_some_and(|w| !weak_ore_matches(w, &ore))
        {
            state.clear_bind_group_caches();
            state.ubo_slab_ring.clear();
            state.bg_cache_ore = None;
        }
        // Evict any UBO slab chunks, cached BindGroups, dynamic VB revisions/handles,
        // and lazily-uploaded deformation buffers/textures created in prior abandoned
        // deferred recording frames BEFORE budget projection or cache reuse.
        state.evict_uncommitted_deferred_resources(deferred_commit_token.as_ref());
        if self
            .fallback_morph_tex
            .as_ref()
            .is_some_and(|(_, _, tok)| {
                is_deferred_token_uncommitted(tok.as_ref(), deferred_commit_token.as_ref())
            })
        {
            self.fallback_morph_tex = None;
        }
        {
            let mut uploaded_assets = self.uploaded_assets.0.borrow_mut();
            let asset_ids: Vec<u32> = uploaded_assets.keys().collect();
            let mut freed_uncommitted = 0u64;
            for aid in asset_ids {
                if let Some(asset_entry) = uploaded_assets.get_mut(&aid) {
                    freed_uncommitted = freed_uncommitted.saturating_add(
                        asset_entry
                            .evict_uncommitted_deform_resources(deferred_commit_token.as_ref()),
                    );
                }
            }
            drop(uploaded_assets);
            if freed_uncommitted > 0 {
                self.uploaded_assets.bump_eviction_generation();
            }
        }

        let deferred_frame_ordinal = state
            .ubo_slab_ring
            .observe_deferred_token(deferred_commit_token.as_ref());

        let (confirmed_max_samples, memoryless_targets, ubo_alignment) = {
            let ctx = ore.borrow();
            (
                ore_confirmed_max_samples(&*ctx),
                ore_supports_memoryless_render_targets(&*ctx),
                scene3d_dynamic_ubo_alignment_for_context(&*ctx),
            )
        };
        let sample_count = if params.sample_count >= SCENE3D_MSAA_SAMPLES
            && confirmed_max_samples >= SCENE3D_MSAA_SAMPLES
        {
            SCENE3D_MSAA_SAMPLES
        } else {
            1
        };
        let target_bytes = estimate_scene3d_resident_target_bytes(
            width,
            height,
            want_shadow,
            sample_count,
            memoryless_targets,
        );
        if target_bytes > MAX_SCENE3D_AGGREGATE_GPU_BYTES {
            return Err(format!(
                "scene3d render targets ({target_bytes} bytes) exceed 64 MiB GPU budget"
            ));
        }

        let ordered_indices = sort_scene3d_draw_indices(params.draws);
        let (unique_dyn_streams, draw_dyn_vb_slots) =
            dedup_scene3d_dynamic_vertex_slots(params.draws, &ordered_indices);
        let (unique_deform_ubos, draw_deform_slots) =
            dedup_scene3d_deform_ubo_slots(params.draws, &ordered_indices);
        let (unique_inst_streams, unique_cached_inst_streams, draw_inst_vb_slots) =
            dedup_scene3d_instance_slots(params.draws, &ordered_indices);

        // Identify all `(asset_id, primitive_index)` pairs referenced by GPU-deformed
        // draws and compute the largest morph-only vertex stream needing `dummy_skin_vb`.
        let mut needed_deform_prims: Vec<(u32, usize)> = Vec::new();
        let mut needed_dummy_skin_bytes: u64 = 0;
        {
            let uploaded_assets = self.uploaded_assets.0.borrow();
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                if draw_deform_slots[slot_idx].is_none() {
                    continue;
                }
                if let Scene3dGeometryRef::ModelPrimitive {
                    asset_id,
                    primitive_index,
                    ..
                } = params.draws[draw_idx].geometry
                {
                    if !needed_deform_prims.contains(&(asset_id, primitive_index)) {
                        needed_deform_prims.push((asset_id, primitive_index));
                    }
                    let existing_deform = uploaded_assets
                        .get(&asset_id)
                        .and_then(|a| a.primitives.get(primitive_index))
                        .and_then(Option::as_ref)
                        .and_then(|p| p.deform.as_ref());
                    if let Some(d) = existing_deform {
                        if d.skin_vertex_buffer.is_none() {
                            let bytes = u64::from(d.vertex_count)
                                .saturating_mul(u64::from(SCENE3D_SKIN_STRIDE));
                            needed_dummy_skin_bytes = needed_dummy_skin_bytes.max(bytes);
                        }
                    } else if let Some(d) = params
                        .assets
                        .iter()
                        .find(|a| a.asset_id == asset_id)
                        .and_then(|a| a.primitives.get(primitive_index))
                        .and_then(|p| p.deform.as_ref())
                        && d.skin_vertex_bytes.is_none()
                    {
                        let bytes = u64::from(d.vertex_count)
                            .saturating_mul(u64::from(SCENE3D_SKIN_STRIDE));
                        needed_dummy_skin_bytes = needed_dummy_skin_bytes.max(bytes);
                    }
                }
            }
        }

        // Tally unique referenced procedural meshes BEFORE uploading them so index-heavy
        // procedural meshes cannot exceed the 64 MiB per-scene GPU memory cap.
        let mut unique_proc_meshes: CompactU64HashMap<u64, (u64, u64)> = CompactU64HashMap::new();
        for draw in params.draws {
            if let Scene3dGeometryRef::ProceduralMesh {
                mesh_id,
                vertex_bytes,
                index_bytes,
                index_count,
                ..
            } = draw.geometry
            {
                if vertex_bytes.is_empty() || index_bytes.is_empty() || index_count == 0 {
                    continue;
                }
                let _ = unique_proc_meshes.get_or_insert_with(mesh_id, || {
                    (vertex_bytes.len() as u64, index_bytes.len() as u64)
                });
            }
        }
        let needed_proc_bytes: u64 = unique_proc_meshes
            .values()
            .fold(0u64, |acc, &(v, i)| acc.saturating_add(v).saturating_add(i));

        let shadow_caster_count = if want_shadow {
            ordered_indices
                .iter()
                .filter(|&&idx| draw_casts_directional_shadow(&params.draws[idx]))
                .count()
        } else {
            0
        };
        let mut preflight_plan = ChunkPlanCursor::new(ubo_alignment);
        for _ in 0..unique_deform_ubos.len() {
            preflight_plan.push_slice(SCENE3D_DEFORM_UBO_BYTE_SIZE as u32)?;
        }
        for _ in 0..shadow_caster_count {
            preflight_plan.push_slice(SCENE3D_SHADOW_UBO_BYTE_SIZE as u32)?;
        }
        for &draw_idx in &ordered_indices {
            preflight_plan.push_slice(SCENE3D_UBO_BYTE_SIZE as u32)?;
            let mat_needed = mat_ubo_needed_bytes(&params.draws[draw_idx]);
            if mat_needed > 0 {
                let bound = align_up_16(mat_needed as usize)
                    .ok_or_else(|| "scene3d material UBO size overflow".to_owned())?;
                preflight_plan.push_slice(bound)?;
            }
        }
        let frame_ubo_bytes = ubo_slab_budget_bytes(preflight_plan.total_bytes());
        let dynamic_and_instance_bytes: u64 = unique_dyn_streams
            .iter()
            .map(|(s, _)| *s)
            .chain(unique_inst_streams.iter().copied())
            .fold(0u64, |acc, s| acc.saturating_add(s.len() as u64))
            .saturating_add(
                unique_cached_inst_streams
                    .values()
                    .fold(0u64, |acc, &(_, s)| acc.saturating_add(s.len() as u64)),
            )
            .saturating_add(needed_dummy_skin_bytes);
        let aggregate_bytes = target_bytes
            .saturating_add(frame_ubo_bytes)
            .saturating_add(dynamic_and_instance_bytes)
            .saturating_add(needed_proc_bytes);
        if aggregate_bytes > MAX_SCENE3D_AGGREGATE_GPU_BYTES {
            return Err(format!(
                "scene3d aggregate GPU budget exceeded ({aggregate_bytes} > {MAX_SCENE3D_AGGREGATE_GPU_BYTES} bytes)"
            ));
        }

        // Pre-flight check aggregate submitted indices across instances and draws
        // BEFORE allocating GPU targets/buffers or issuing either pass so high-instance
        // dense meshes cannot stall mobile GPUs.
        let (main_submitted_indices, shadow_submitted_indices) = {
            let uploaded_assets = self.uploaded_assets.0.borrow();
            estimate_scene3d_submitted_indices(
                params,
                &ordered_indices,
                &uploaded_assets,
                want_shadow,
            )
        };
        let total_submitted_indices =
            main_submitted_indices.saturating_add(shadow_submitted_indices);
        if main_submitted_indices > MAX_SCENE3D_SUBMITTED_INDICES_PER_PASS
            || shadow_submitted_indices > MAX_SCENE3D_SUBMITTED_INDICES_PER_PASS
            || total_submitted_indices > MAX_SCENE3D_SUBMITTED_INDICES_PER_FRAME
        {
            return Err(format!(
                "scene3d submitted index budget exceeded (main={main_submitted_indices}, shadow={shadow_submitted_indices}, per_pass_limit={MAX_SCENE3D_SUBMITTED_INDICES_PER_PASS})"
            ));
        }

        // Pre-flight check static glTF geometry, texture, and lazily-uploaded GPU
        // deformation buffer cache budget across all referenced models in this frame
        // BEFORE allocating GPU targets or buffers. Only count base asset bytes plus
        // deformation resources actively referenced on THIS frame — stale deform
        // uploads from prior frames are evictable under pressure and must not block
        // subsequent static or multi-asset frames.
        let mut frame_asset_bytes_by_id: CompactU64HashMap<u32, u64> = CompactU64HashMap::new();
        let mut frame_static_asset_bytes = 0u64;
        {
            let uploaded_assets = self.uploaded_assets.0.borrow();
            let mut counted_shared_undef: HashSet<(u32, u64)> = HashSet::new();
            let mut counted_shared_morph: HashSet<(u32, u64)> = HashSet::new();
            for asset in params.assets {
                if !frame_asset_bytes_by_id.contains_key(&asset.asset_id) {
                    let uploaded_opt = uploaded_assets.get(&asset.asset_id);
                    let mut bytes = uploaded_opt.map_or_else(
                        || estimate_model_asset_gpu_bytes(asset.primitives, asset.images),
                        |u| u.base_gpu_bytes,
                    );
                    for &(aid, pi) in &needed_deform_prims {
                        if aid != asset.asset_id {
                            continue;
                        }
                        if let Some(existing_deform) = uploaded_opt
                            .and_then(|u| u.primitives.get(pi))
                            .and_then(Option::as_ref)
                            .and_then(|p| p.deform.as_ref())
                        {
                            bytes = bytes.saturating_add(existing_deform.gpu_bytes);
                            if let Some(share_key) = existing_deform.prim_share_key
                                && let Some(base) =
                                    uploaded_opt.and_then(|u| u.shared_deform_bases.get(&share_key))
                            {
                                if existing_deform.needs_undeformed_vb
                                    && let Some((_, b, _)) = base.undeformed_vertex_buffer
                                    && counted_shared_undef.insert((aid, share_key))
                                {
                                    bytes = bytes.saturating_add(b);
                                }
                                if existing_deform.needs_morph_tex
                                    && let Some((_, _, b, _)) = base.morph_texture
                                    && counted_shared_morph.insert((aid, share_key))
                                {
                                    bytes = bytes.saturating_add(b);
                                }
                            }
                        } else if let Some(deform) =
                            asset.primitives.get(pi).and_then(|p| p.deform.as_ref())
                        {
                            if let Some(share_key) = deform.prim_share_key {
                                bytes = bytes.saturating_add(
                                    deform.skin_vertex_bytes.map_or(0u64, |b| b.len() as u64),
                                );
                                if let Some(vb) = deform.undeformed_vertex_bytes
                                    && !vb.is_empty()
                                    && counted_shared_undef.insert((aid, share_key))
                                {
                                    bytes = bytes.saturating_add(vb.len() as u64);
                                }
                                if deform.morph_tex_width > 0
                                    && deform.morph_tex_height > 0
                                    && !deform.morph_tex_rgba32f_bytes.is_empty()
                                    && counted_shared_morph.insert((aid, share_key))
                                {
                                    bytes = bytes
                                        .saturating_add(deform.morph_tex_rgba32f_bytes.len() as u64);
                                }
                            } else {
                                bytes = bytes
                                    .saturating_add(estimate_primitive_deform_gpu_bytes(deform));
                            }
                        }
                    }
                    frame_asset_bytes_by_id.insert(asset.asset_id, bytes);
                    frame_static_asset_bytes = frame_static_asset_bytes.saturating_add(bytes);
                }
            }
        }
        let single_static_asset = frame_asset_bytes_by_id.len() == 1;
        let frame_static_limit = shared_model3d_cache_limit(single_static_asset);
        if frame_static_asset_bytes > frame_static_limit {
            return Err(format!(
                "scene3d static glTF GPU cache budget exceeded ({frame_static_asset_bytes} > {frame_static_limit} bytes)"
            ));
        }

        let ring_idx = state.ubo_slab_ring.current_ring_index();

        let (profile, target_format) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
            )
        };

        if !self.pbr_pipelines.contains_key(&sample_count) {
            let compiled = compile_scene3d_pbr_pipelines(
                &ore,
                params.pbr_shader_rstb,
                profile,
                target_format,
                sample_count,
            )?;
            self.pbr_pipelines.insert(sample_count, compiled);
        }

        if want_shadow && self.shadow_pipelines.is_none() {
            self.shadow_pipelines = Some(compile_scene3d_shadow_pipelines(
                &ore,
                params.shadow_shader_rstb,
                profile,
            )?);
        }

        // Lazily compile ONLY the exact built-in PBR, custom Material3d, and
        // directional shadow pipeline variants referenced by this frame's
        // resolved drawable submissions BEFORE releasing/allocating any render
        // targets or uploading new geometry so a compilation failure never
        // leaves an unrendered replacement canvas or excess retained GPU
        // allocations (and unresolved draws can never evict a working shared
        // custom material), while target replacement still precedes geometry
        // uploads to stay strictly within the 64 MiB Scene3D GPU memory budget.
        let shadow_casters: Vec<(usize, usize)> = if want_shadow {
            ordered_indices
                .iter()
                .enumerate()
                .filter_map(|(slot_idx, &draw_idx)| {
                    if draw_casts_directional_shadow(&params.draws[draw_idx]) {
                        Some((slot_idx, draw_idx))
                    } else {
                        None
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        if !ordered_indices.is_empty() {
            let (resolved_draws, resolved_shadow_draws, draw_prim_has_deform) = {
                let uploaded_assets = self.uploaded_assets.0.borrow();
                let mut frame_assets_by_id: CompactU64HashMap<u32, &Scene3dAssetUpload<'_>> =
                    CompactU64HashMap::with_capacity(params.assets.len());
                for asset in params.assets {
                    let _ = frame_assets_by_id.get_or_insert_with(asset.asset_id, || asset);
                }
                let draw_will_resolve = |draw: &Scene3dPassDraw<'_>| -> bool {
                    match draw.geometry {
                        Scene3dGeometryRef::ProceduralMesh {
                            mesh_id,
                            vertex_bytes,
                            index_bytes,
                            index_count,
                            ..
                        } => {
                            (!vertex_bytes.is_empty()
                                && !index_bytes.is_empty()
                                && index_count > 0)
                                || unique_proc_meshes.contains_key(&mesh_id)
                                || state.procedural_meshes.contains_key(&mesh_id)
                        }
                        Scene3dGeometryRef::ModelPrimitive {
                            asset_id,
                            primitive_index,
                            ..
                        } => {
                            if let Some(asset) = uploaded_assets.get(&asset_id) {
                                asset
                                    .primitives
                                    .get(primitive_index)
                                    .is_some_and(Option::is_some)
                            } else {
                                frame_assets_by_id
                                    .get(&asset_id)
                                    .and_then(|a| a.primitives.get(primitive_index))
                                    .is_some_and(|p| {
                                        !p.vertex_bytes.is_empty()
                                            && !p.index_bytes.is_empty()
                                            && p.index_count > 0
                                    })
                            }
                        }
                    }
                };
                let draw_prim_has_deform: Vec<bool> = ordered_indices
                    .iter()
                    .enumerate()
                    .map(|(slot_idx, &draw_idx)| {
                        if draw_deform_slots[slot_idx].is_none() {
                            return false;
                        }
                        let Scene3dGeometryRef::ModelPrimitive {
                            asset_id,
                            primitive_index,
                            ..
                        } = params.draws[draw_idx].geometry
                        else {
                            return false;
                        };
                        uploaded_assets
                            .get(&asset_id)
                            .and_then(|a| a.primitives.get(primitive_index))
                            .and_then(Option::as_ref)
                            .is_some_and(|p| p.deform.is_some())
                            || frame_assets_by_id
                                .get(&asset_id)
                                .and_then(|a| a.primitives.get(primitive_index))
                                .is_some_and(|p| p.deform.is_some())
                    })
                    .collect();
                let resolved_draws: Vec<(usize, usize)> = ordered_indices
                    .iter()
                    .enumerate()
                    .filter(|&(_, &draw_idx)| {
                        params.draws.get(draw_idx).is_some_and(draw_will_resolve)
                    })
                    .map(|(slot_idx, &draw_idx)| (slot_idx, draw_idx))
                    .collect();
                let resolved_shadow_draws: Vec<(usize, usize)> =
                    if want_shadow && !shadow_casters.is_empty() {
                        shadow_casters
                            .iter()
                            .copied()
                            .filter(|&(_, draw_idx)| {
                                params.draws.get(draw_idx).is_some_and(draw_will_resolve)
                            })
                            .collect()
                    } else {
                        Vec::new()
                    };
                (resolved_draws, resolved_shadow_draws, draw_prim_has_deform)
            };
            // Pass 1: Compile any uncompiled custom Material3d shaders and ONLY
            // the exact `(blend_mode, double_sided, mirrored, instanced, deformed)`
            // variants referenced by resolved draws.
            for &(slot_idx, draw_idx) in &resolved_draws {
                let Some(draw) = params.draws.get(draw_idx) else {
                    continue;
                };
                if let Some(ref mat) = draw.custom_material {
                    let wants_deform = draw_prim_has_deform[slot_idx];
                    let wants_inst = !wants_deform && effective_draw_instance_count(draw) > 0;
                    let variant = CustomMaterialVariantSpec {
                        blend_mode: draw.blend_mode,
                        double_sided: draw.double_sided,
                        mirrored: draw.mirrored,
                        instanced: wants_inst,
                        deformed: wants_deform,
                    };
                    self.ensure_custom_material_compiled(
                        &ore,
                        mat.asset_id,
                        mat.artifact_bytes,
                        mat.provenance.clone(),
                        profile,
                        target_format,
                        sample_count,
                        &[variant],
                    );
                }
            }
            let mut ctx = ore.borrow_mut();
            // Pass 2: Ensure built-in PBR variants for every resolved draw not
            // backed by a surviving custom material (including any earlier
            // draws whose shared custom material was evicted in Pass 1).
            for &(slot_idx, draw_idx) in &resolved_draws {
                let Some(draw) = params.draws.get(draw_idx) else {
                    continue;
                };
                let wants_deform = draw_prim_has_deform[slot_idx];
                let wants_inst = !wants_deform && effective_draw_instance_count(draw) > 0;
                let has_surviving_custom = draw.custom_material.as_ref().is_some_and(|m| {
                    self.custom_materials
                        .get(&(m.asset_id, sample_count))
                        .is_some_and(|p| {
                            (!wants_inst || p.instanced.is_some())
                                && (!wants_deform || p.deformed.is_some())
                        })
                });
                if !has_surviving_custom
                    && let Some(pbr_pipes) = self.pbr_pipelines.get_mut(&sample_count)
                {
                    let mode = if wants_deform && pbr_pipes.deformed.is_some() {
                        Scene3dVertexMode::Deformed
                    } else if wants_inst && pbr_pipes.instanced.is_some() {
                        Scene3dVertexMode::Instanced
                    } else {
                        Scene3dVertexMode::Single
                    };
                    pbr_pipes.variants_mut(mode).ensure_variant(
                        &mut *ctx,
                        draw.blend_mode,
                        draw.double_sided,
                        draw.mirrored,
                    )?;
                }
            }
            if want_shadow
                && !resolved_shadow_draws.is_empty()
                && let Some(ref mut shadow_pipes) = self.shadow_pipelines
            {
                for &(slot_idx, draw_idx) in &resolved_shadow_draws {
                    let Some(draw) = params.draws.get(draw_idx) else {
                        continue;
                    };
                    let wants_deform = draw_prim_has_deform[slot_idx];
                    let wants_inst = !wants_deform && effective_draw_instance_count(draw) > 0;
                    let mode = if wants_deform && shadow_pipes.deformed.is_some() {
                        Scene3dVertexMode::Deformed
                    } else if wants_inst && shadow_pipes.instanced.is_some() {
                        Scene3dVertexMode::Instanced
                    } else {
                        Scene3dVertexMode::Single
                    };
                    shadow_pipes.variants_mut(mode).ensure_variant(
                        &mut *ctx,
                        draw.double_sided,
                        draw.mirrored,
                    )?;
                }
            }
        }

        // Resolve surviving custom material pipelines and build the exact post-compile
        // dynamic UBO slab plan (including reflected Group 1 `minBindingSize`) BEFORE
        // reclaiming retained GPU memory or allocating targets/geometry/VB/UBO slabs.
        let (
            draw_resolved_pipes,
            actual_plan,
            deform_slices,
            shadow_slices,
            draw_slices,
            mat_slices,
        ) = {
            let Some(pbr_pipes) = self.pbr_pipelines.get(&sample_count) else {
                return Ok(None);
            };
            let uploaded_assets = self.uploaded_assets.0.borrow();
            let draw_resolved_pipes: Vec<(Option<u32>, Scene3dVertexMode)> = ordered_indices
                .iter()
                .enumerate()
                .map(|(slot_idx, &draw_idx)| {
                    let draw = &params.draws[draw_idx];
                    let prim_has_deform = draw_deform_slots[slot_idx].is_some()
                        && match draw.geometry {
                            Scene3dGeometryRef::ModelPrimitive {
                                asset_id,
                                primitive_index,
                                ..
                            } => {
                                uploaded_assets
                                    .get(&asset_id)
                                    .and_then(|a| a.primitives.get(primitive_index))
                                    .and_then(Option::as_ref)
                                    .is_some_and(|p| p.deform.is_some())
                                    || params
                                        .assets
                                        .iter()
                                        .find(|a| a.asset_id == asset_id)
                                        .and_then(|a| a.primitives.get(primitive_index))
                                        .is_some_and(|p| p.deform.is_some())
                            }
                            _ => false,
                        };
                    let wants_inst = !prim_has_deform && effective_draw_instance_count(draw) > 0;
                    // If an instanced or deformed draw references a custom Material3D shader
                    // that lacks `vs_main_instanced` / `vs_main_deformed`, fall back cleanly
                    // to the built-in PBR pipeline rather than binding a mismatched layout.
                    let custom_mat_id =
                        draw.custom_material
                            .as_ref()
                            .map(|m| m.asset_id)
                            .filter(|&aid| {
                                self.custom_materials
                                    .get(&(aid, sample_count))
                                    .is_some_and(|p| {
                                        (!wants_inst || p.instanced.is_some())
                                            && (!prim_has_deform || p.deformed.is_some())
                                    })
                            });
                    let pipes = custom_mat_id
                        .and_then(|aid| self.custom_materials.get(&(aid, sample_count)))
                        .unwrap_or(pbr_pipes);
                    let mode = if prim_has_deform && pipes.deformed.is_some() {
                        Scene3dVertexMode::Deformed
                    } else if wants_inst && pipes.instanced.is_some() {
                        Scene3dVertexMode::Instanced
                    } else {
                        Scene3dVertexMode::Single
                    };
                    (custom_mat_id, mode)
                })
                .collect();
            drop(uploaded_assets);

            let mut actual_plan = ChunkPlanCursor::new(ubo_alignment);
            let mut deform_slices: Vec<SlabSlice> = Vec::with_capacity(unique_deform_ubos.len());
            for _ in 0..unique_deform_ubos.len() {
                deform_slices
                    .push(actual_plan.push_slice(SCENE3D_DEFORM_UBO_BYTE_SIZE as u32)?);
            }
            let mut shadow_slices: Vec<SlabSlice> = Vec::with_capacity(shadow_casters.len());
            if want_shadow && self.shadow_pipelines.is_some() {
                for _ in 0..shadow_casters.len() {
                    shadow_slices
                        .push(actual_plan.push_slice(SCENE3D_SHADOW_UBO_BYTE_SIZE as u32)?);
                }
            }
            let mut draw_slices: Vec<SlabSlice> = Vec::with_capacity(ordered_indices.len());
            let mut mat_slices: Vec<Option<(SlabSlice, bool)>> =
                Vec::with_capacity(ordered_indices.len());
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                draw_slices.push(actual_plan.push_slice(SCENE3D_UBO_BYTE_SIZE as u32)?);
                let draw = &params.draws[draw_idx];
                let (custom_mat_id, mode) = draw_resolved_pipes[slot_idx];
                let mat_slice = if let Some(aid) = custom_mat_id
                    && let Some(mat) = draw.custom_material.as_ref()
                    && let Some(pipes) = self.custom_materials.get(&(aid, sample_count))
                    && let Some(layout1) = pipes.variants(mode).group1_layout.as_ref()
                    && let Some((is_dynamic, min_binding_size)) = layout_binding0_ubo_info(layout1)
                {
                    let req = mat
                        .inputs_ubo
                        .len()
                        .max(mat.interface.ubo_size as usize)
                        .max(min_binding_size as usize)
                        .max(16);
                    let bound_size = align_up_16(req)
                        .ok_or_else(|| "scene3d material UBO bound size overflow".to_owned())?;
                    Some((actual_plan.push_slice(bound_size)?, is_dynamic))
                } else {
                    None
                };
                mat_slices.push(mat_slice);
            }
            (
                draw_resolved_pipes,
                actual_plan,
                deform_slices,
                shadow_slices,
                draw_slices,
                mat_slices,
            )
        };

        let actual_ubo_bytes = ubo_slab_budget_bytes(actual_plan.total_bytes());
        let actual_aggregate_bytes = target_bytes
            .saturating_add(actual_ubo_bytes)
            .saturating_add(dynamic_and_instance_bytes)
            .saturating_add(needed_proc_bytes);
        if actual_aggregate_bytes > MAX_SCENE3D_AGGREGATE_GPU_BYTES {
            return Err(format!(
                "scene3d aggregate GPU budget exceeded ({actual_aggregate_bytes} > {MAX_SCENE3D_AGGREGATE_GPU_BYTES} bytes)"
            ));
        }

        // Retain warm dynamic/instance/UBO slab pools across frames (avoiding per-frame
        // destroy+recreate thrash when draw or instance counts fluctuate) and reconcile
        // projected retained GPU memory against the exact resolved `actual_plan`
        // (including live & post-update native backing pools for Metal/Vulkan/WebGPU
        // buffer orphaning and per-chunk deferred backing estimates) BEFORE allocating
        // targets or uploading geometry/VBs/slabs.
        let mut bucket_headroom: u64 = {
            let mut ubo_slab_retained = 0u64;
            for (slot, frame) in state.ubo_slab_ring.frames.iter().enumerate() {
                if slot == ring_idx {
                    for (ci, &needed) in actual_plan.chunk_sizes.iter().enumerate() {
                        let chunk_cost = if let Some(c) = frame.chunks.get(ci)
                            && c.capacity >= needed
                        {
                            ubo_slab_chunk_budget_bytes(c, true, deferred_frame_ordinal)
                        } else {
                            ubo_slab_budget_bytes(u64::from(needed))
                        };
                        ubo_slab_retained = ubo_slab_retained.saturating_add(chunk_cost);
                    }
                    for idle in frame.chunks.iter().skip(actual_plan.chunk_sizes.len()) {
                        ubo_slab_retained = ubo_slab_retained.saturating_add(
                            ubo_slab_chunk_budget_bytes(idle, false, deferred_frame_ordinal),
                        );
                    }
                } else {
                    ubo_slab_retained = ubo_slab_retained.saturating_add(frame.retained_bytes());
                }
            }
            let mut projected_retained = target_bytes.saturating_add(ubo_slab_retained);
            for (mesh_id, m) in state.procedural_meshes.iter() {
                if let Some(&(vlen, ilen)) = unique_proc_meshes.get(&mesh_id) {
                    let cap_v = u64::from(m.vertex_capacity);
                    let cap_i = u64::from(m.index_capacity);
                    if cap_v >= vlen && cap_i >= ilen {
                        projected_retained = projected_retained
                            .saturating_add(cap_v)
                            .saturating_add(cap_i);
                    } else {
                        projected_retained =
                            projected_retained.saturating_add(vlen).saturating_add(ilen);
                    }
                } else {
                    projected_retained = projected_retained
                        .saturating_add(u64::from(m.vertex_capacity))
                        .saturating_add(u64::from(m.index_capacity));
                }
            }
            for (mesh_id, &(vlen, ilen)) in unique_proc_meshes.iter() {
                if !state.procedural_meshes.contains_key(&mesh_id) {
                    projected_retained =
                        projected_retained.saturating_add(vlen).saturating_add(ilen);
                }
            }
            projected_retained = projected_retained
                .saturating_add(dyn_slice_pool_retained_bytes(
                    &state.dynamic_vbs,
                    &unique_dyn_streams,
                ))
                .saturating_add(slice_pool_retained_bytes(
                    &state.instance_vbs,
                    &unique_inst_streams,
                ))
                .saturating_add(
                    state
                        .dummy_skin_vb
                        .as_ref()
                        .map_or(0u64, |(_, cap, _)| u64::from(*cap))
                        .max(needed_dummy_skin_bytes),
                );
            for (batch_id, (_, cap, _)) in state.cached_instance_vbs.iter() {
                if let Some(&(_, bytes)) = unique_cached_inst_streams.get(&batch_id) {
                    let cap_u64 = u64::from(*cap);
                    let needed = bytes.len() as u64;
                    projected_retained = projected_retained.saturating_add(cap_u64.max(needed));
                } else {
                    projected_retained = projected_retained.saturating_add(u64::from(*cap));
                }
            }
            for (batch_id, &(_, bytes)) in unique_cached_inst_streams.iter() {
                if !state.cached_instance_vbs.contains_key(&batch_id) {
                    projected_retained = projected_retained.saturating_add(bytes.len() as u64);
                }
            }
            if projected_retained > MAX_SCENE3D_AGGREGATE_GPU_BYTES {
                let mut excess = projected_retained - MAX_SCENE3D_AGGREGATE_GPU_BYTES;
                // First trim idle pool tail slots beyond this frame's active counts.
                trim_dyn_sized_pool_tail(&mut state.dynamic_vbs, unique_dyn_streams.len(), &mut excess);
                trim_sized_pool_tail(
                    &mut state.instance_vbs,
                    unique_inst_streams.len(),
                    &mut excess,
                );
                if excess > 0
                    && let Some((_, cap, _)) = state.dummy_skin_vb.as_ref()
                {
                    let cap_u64 = u64::from(*cap);
                    if needed_dummy_skin_bytes == 0 {
                        state.dummy_skin_vb = None;
                        excess = excess.saturating_sub(cap_u64);
                    } else if cap_u64 > needed_dummy_skin_bytes {
                        state.dummy_skin_vb = None;
                        excess = excess.saturating_sub(cap_u64 - needed_dummy_skin_bytes);
                    }
                }
                // Trim idle UBO slab tail chunks in the active ring slot.
                while state.ubo_slab_ring.frames[ring_idx].chunks.len()
                    > actual_plan.chunk_sizes.len()
                    && excess > 0
                {
                    if let Some(chunk) = state.ubo_slab_ring.frames[ring_idx].chunks.pop() {
                        let cap =
                            ubo_slab_chunk_budget_bytes(&chunk, false, deferred_frame_ordinal);
                        let dead_key = ore_resource_key(&chunk.buffer);
                        state.prune_bind_groups_for_ubo(dead_key);
                        drop(chunk);
                        excess = excess.saturating_sub(cap);
                    }
                }
                // Next drop unreferenced retained procedural meshes.
                let unreferenced_ids: Vec<u64> = state
                    .procedural_meshes
                    .keys()
                    .filter(|id| !unique_proc_meshes.contains_key(id))
                    .collect();
                for id in unreferenced_ids {
                    if excess == 0 {
                        break;
                    }
                    if let Some(m) = state.procedural_meshes.remove(&id) {
                        let freed = u64::from(m.vertex_capacity)
                            .saturating_add(u64::from(m.index_capacity));
                        excess = excess.saturating_sub(freed);
                    }
                }
                if excess > 0 {
                    let unreferenced_batches: Vec<u64> = state
                        .cached_instance_vbs
                        .keys()
                        .filter(|id| !unique_cached_inst_streams.contains_key(id))
                        .collect();
                    for id in unreferenced_batches {
                        if excess == 0 {
                            break;
                        }
                        if let Some((_, cap, _)) = state.cached_instance_vbs.remove(&id) {
                            excess = excess.saturating_sub(u64::from(cap));
                        }
                    }
                }
                // Next shrink oversized retained procedural meshes and cached instance
                // buffers that are still referenced.
                if excess > 0 {
                    let oversized_ids: Vec<(u64, u64)> = state
                        .procedural_meshes
                        .iter()
                        .filter_map(|(id, m)| {
                            let &(vlen, ilen) = unique_proc_meshes.get(&id)?;
                            if u64::from(m.vertex_capacity) < vlen
                                || u64::from(m.index_capacity) < ilen
                            {
                                return None;
                            }
                            let cap = u64::from(m.vertex_capacity)
                                .saturating_add(u64::from(m.index_capacity));
                            let needed = vlen.saturating_add(ilen);
                            cap.checked_sub(needed)
                                .filter(|&saved| saved > 0)
                                .map(|saved| (id, saved))
                        })
                        .collect();
                    for (id, saved) in oversized_ids {
                        if excess == 0 {
                            break;
                        }
                        state.procedural_meshes.remove(&id);
                        excess = excess.saturating_sub(saved);
                    }
                }
                if excess > 0 {
                    let oversized_batches: Vec<(u64, u64)> = state
                        .cached_instance_vbs
                        .iter()
                        .filter_map(|(id, (_, cap, _))| {
                            let &(_, bytes) = unique_cached_inst_streams.get(&id)?;
                            let cap_u64 = u64::from(*cap);
                            let needed = bytes.len() as u64;
                            cap_u64
                                .checked_sub(needed)
                                .filter(|&saved| saved > 0)
                                .map(|saved| (id, saved))
                        })
                        .collect();
                    for (id, saved) in oversized_batches {
                        if excess == 0 {
                            break;
                        }
                        state.cached_instance_vbs.remove(&id);
                        excess = excess.saturating_sub(saved);
                    }
                }
                shrink_dyn_slice_pool(&mut state.dynamic_vbs, &unique_dyn_streams, &mut excess);
                shrink_slice_pool(&mut state.instance_vbs, &unique_inst_streams, &mut excess);
                // Reclaim non-current UBO ring slots (oldest first) under memory pressure.
                for step in 1..SCENE3D_UBO_RING_SLOTS {
                    if excess == 0 {
                        break;
                    }
                    let slot = (ring_idx + step) % SCENE3D_UBO_RING_SLOTS;
                    while let Some(chunk) = state.ubo_slab_ring.frames[slot].chunks.pop() {
                        let cap =
                            ubo_slab_chunk_budget_bytes(&chunk, false, deferred_frame_ordinal);
                        let dead_key = ore_resource_key(&chunk.buffer);
                        state.prune_bind_groups_for_ubo(dead_key);
                        drop(chunk);
                        excess = excess.saturating_sub(cap);
                        if excess == 0 {
                            break;
                        }
                    }
                }
                // Finally reclaim active chunks whose projected cost exceeds a fresh
                // exact-sized replacement (covers BOTH logically oversized chunks AND
                // exact-sized chunks that accumulated 3+ native backings).
                if excess > 0 {
                    let active_chunks = &mut state.ubo_slab_ring.frames[ring_idx].chunks;
                    let mut first_shrunk: Option<usize> = None;
                    for (ci, &needed) in actual_plan.chunk_sizes.iter().enumerate() {
                        if excess == 0 {
                            break;
                        }
                        if let Some(chunk) = active_chunks.get(ci)
                            && chunk.capacity >= needed
                        {
                            let old_cost =
                                ubo_slab_chunk_budget_bytes(chunk, true, deferred_frame_ordinal);
                            let new_cost = ubo_slab_budget_bytes(u64::from(needed));
                            if old_cost > new_cost {
                                if first_shrunk.is_none() {
                                    first_shrunk = Some(ci);
                                }
                                excess = excess.saturating_sub(old_cost - new_cost);
                            }
                        }
                    }
                    if let Some(start_ci) = first_shrunk {
                        // Drop from the first reclaimed chunk onward to keep chunk indices contiguous
                        // and release consumer BindGroups before dropping slab buffers.
                        let drained: Vec<UboSlabChunk> = active_chunks.drain(start_ci..).collect();
                        for chunk in &drained {
                            state.prune_bind_groups_for_ubo(ore_resource_key(&chunk.buffer));
                        }
                        drop(drained);
                    }
                }
                if excess > 0 {
                    return Err(format!(
                        "scene3d aggregate GPU budget exceeded after reclamation ({excess} bytes over {MAX_SCENE3D_AGGREGATE_GPU_BYTES} byte limit)"
                    ));
                }
                0
            } else {
                MAX_SCENE3D_AGGREGATE_GPU_BYTES - projected_retained
            }
        };

        // Replace/allocate retained color, depth, MSAA, and shadow targets
        // BEFORE uploading new geometry so switching 4x -> 1x releases old MSAA
        // targets before geometry upload (staying within the 64 MiB cap), and
        // clean up any replaced color canvas if a later target allocation fails.
        let color_replaced =
            ensure_retained_target(factory, &ore, &mut state.color, width, height)?;

        // Upload any not-yet-uploaded glTF assets and update changed procedural meshes.
        {
            let mut ctx = ore.borrow_mut();
            let target_alloc_result = (|| -> Result<(), String> {
                ensure_depth_target_msaa(&mut *ctx, &mut state.depth, width, height, sample_count)?;
                if sample_count > 1 {
                    ensure_msaa_color_target(
                        &mut *ctx,
                        &mut state.msaa_color,
                        width,
                        height,
                        target_format,
                        sample_count,
                        "nux.scene3d.msaa_color",
                    )?;
                } else {
                    state.msaa_color = None;
                }
                if want_shadow {
                    let had_shadow_color = state.shadow_color.is_some();
                    ensure_shadow_targets(
                        &mut *ctx,
                        &mut state.shadow_color,
                        &mut state.shadow_depth,
                    )?;
                    if !had_shadow_color && state.shadow_color.is_some() {
                        state.model_bg_cache.0.borrow_mut().cached_bg0.clear();
                    }
                }
                Ok(())
            })();
            if let Err(err) = target_alloc_result {
                if color_replaced {
                    state.color = None;
                }
                return Err(err);
            }

            ensure_default_pbr_fallbacks(
                &mut *ctx,
                &mut self.fallback_white_tex,
                &mut self.fallback_normal_tex,
                &mut self.fallback_sampler,
                "nux.scene3d.fallback_white",
                "nux.scene3d.fallback_normal",
            )?;
            let deform_upload_commit_token = if ctx.isRecording() {
                deferred_commit_token.clone()
            } else {
                None
            };
            if !needed_deform_prims.is_empty() && self.fallback_morph_tex.is_none() {
                let (tex, view) = make_zero_rgba32f_fallback_texture(
                    &mut *ctx,
                    "nux.scene3d.fallback_morph",
                )?;
                self.fallback_morph_tex = Some((tex, view, deform_upload_commit_token.clone()));
            }
            if self.shadow_nearest_sampler.is_none() {
                // CRITICAL: linear filtering corrupts 24-bit base-255 RGB packed depth!
                self.shadow_nearest_sampler = Some(make_model3d_sampler(
                    &mut *ctx,
                    Model3dSamplerSpec {
                        wrap_u: Model3dAddressMode::ClampToEdge,
                        wrap_v: Model3dAddressMode::ClampToEdge,
                        min_filter: Model3dFilterMode::Nearest,
                        mag_filter: Model3dFilterMode::Nearest,
                        mipmap_filter: None,
                    },
                )?);
            }
            if self.contact_shadow_tex.is_none()
                && let Some(img) = params.contact_shadow_image
                && img.width > 0
                && img.height > 0
                && !img.rgba_pixels.is_empty()
            {
                let uploaded = upload_rgba_texture_with_mipmaps(&mut *ctx, img)?;
                self.contact_shadow_tex = Some((uploaded._texture, uploaded.view));
            }
            if self.contact_shadow_sampler.is_none() && self.contact_shadow_tex.is_some() {
                self.contact_shadow_sampler = Some(make_model3d_sampler(
                    &mut *ctx,
                    Model3dSamplerSpec {
                        wrap_u: Model3dAddressMode::ClampToEdge,
                        wrap_v: Model3dAddressMode::ClampToEdge,
                        min_filter: Model3dFilterMode::Linear,
                        mag_filter: Model3dFilterMode::Linear,
                        mipmap_filter: None,
                    },
                )?);
            }

            {
                let mut uploaded_assets = self.uploaded_assets.0.borrow_mut();
                let mut cache_bytes: u64 = uploaded_assets.values().map(|a| a.gpu_bytes).sum();
                // Protect shared bind-pose VBs and morph textures required by any
                // pending `needed_deform_prims` upload on THIS frame so switching
                // between rest-weight variants under pressure reuses resident GPU
                // bases instead of evicting and re-uploading them unbudgeted.
                let mut needed_shared_undef: HashSet<(u32, u64)> = HashSet::new();
                let mut needed_shared_morph: HashSet<(u32, u64)> = HashSet::new();
                for &(aid, pi) in &needed_deform_prims {
                    if let Some(deform) = params
                        .assets
                        .iter()
                        .find(|a| a.asset_id == aid)
                        .and_then(|a| a.primitives.get(pi))
                        .and_then(|p| p.deform.as_ref())
                        && let Some(share_key) = deform.prim_share_key
                    {
                        if deform
                            .undeformed_vertex_bytes
                            .is_some_and(|vb| !vb.is_empty())
                        {
                            needed_shared_undef.insert((aid, share_key));
                        }
                        if deform.morph_tex_width > 0
                            && deform.morph_tex_height > 0
                            && !deform.morph_tex_rgba32f_bytes.is_empty()
                        {
                            needed_shared_morph.insert((aid, share_key));
                        }
                    }
                }
                let evict_for_headroom = |uploaded_assets: &mut CompactU64HashMap<u32, UploadedModelAsset>,
                                          cache_bytes: &mut u64,
                                          needed_bytes: u64|
                 -> bool {
                    if cache_bytes.saturating_add(needed_bytes)
                        <= MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                    {
                        return false;
                    }
                    let mut evicted = false;
                    // Step 1: Reclaim stale/unused GPU deformation resources from
                    // cached assets (unreferenced assets first, then referenced assets
                    // whose previously-deformed primitives are not GPU-deformed this frame).
                    let unref_ids: Vec<u32> = uploaded_assets
                        .keys()
                        .filter(|k| !frame_asset_bytes_by_id.contains_key(k))
                        .collect();
                    for &k in &unref_ids {
                        if cache_bytes.saturating_add(needed_bytes)
                            <= MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                        {
                            break;
                        }
                        if let Some(asset_entry) = uploaded_assets.get_mut(&k) {
                            let freed = asset_entry
                                .evict_unused_deform_resources(|_| false, |_| false, |_| false);
                            if freed > 0 {
                                *cache_bytes = cache_bytes.saturating_sub(freed);
                                evicted = true;
                            }
                        }
                    }
                    if cache_bytes.saturating_add(needed_bytes)
                        > MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                    {
                        let ref_ids: Vec<u32> = uploaded_assets
                            .keys()
                            .filter(|k| frame_asset_bytes_by_id.contains_key(k))
                            .collect();
                        for k in ref_ids {
                            if cache_bytes.saturating_add(needed_bytes)
                                <= MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                            {
                                break;
                            }
                            if let Some(asset_entry) = uploaded_assets.get_mut(&k) {
                                let freed = asset_entry.evict_unused_deform_resources(
                                    |pi| needed_deform_prims.contains(&(k, pi)),
                                    |sk| needed_shared_undef.contains(&(k, sk)),
                                    |sk| needed_shared_morph.contains(&(k, sk)),
                                );
                                if freed > 0 {
                                    *cache_bytes = cache_bytes.saturating_sub(freed);
                                    evicted = true;
                                }
                            }
                        }
                    }
                    // Step 2: Evict whole unreferenced static assets if still over cap.
                    for k in unref_ids {
                        if cache_bytes.saturating_add(needed_bytes)
                            <= MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                        {
                            break;
                        }
                        if let Some(removed) = uploaded_assets.remove(&k) {
                            *cache_bytes = cache_bytes.saturating_sub(removed.gpu_bytes);
                            evicted = true;
                        }
                    }
                    evicted
                };
                // Immediately drop cached bind groups & bump eviction generation
                // BEFORE any fallible replacement upload so strong texture-view
                // references release before allocating new GPU buffers/textures
                // and an upload `?` error can never leave evicted resources pinned.
                let flush_eviction = |uploaded_cache: &SharedModel3dAssetCache,
                                      model_bg_cache: &SurfaceModelBindGroupCacheCell| {
                    uploaded_cache.bump_eviction_generation();
                    let mut model_bgs = model_bg_cache.0.borrow_mut();
                    model_bgs.cached_bg0.clear();
                    model_bgs.cached_shadow_bgs.clear();
                };

                for asset in params.assets {
                    if !uploaded_assets.contains_key(&asset.asset_id) {
                        let base_asset_bytes =
                            estimate_model_asset_gpu_bytes(asset.primitives, asset.images);
                        if evict_for_headroom(&mut uploaded_assets, &mut cache_bytes, base_asset_bytes)
                        {
                            flush_eviction(&self.uploaded_assets, &state.model_bg_cache);
                        }
                        if cache_bytes.saturating_add(base_asset_bytes) > frame_static_limit {
                            return Err(format!(
                                "scene3d static glTF GPU cache budget exceeded ({} > {frame_static_limit} bytes)",
                                cache_bytes.saturating_add(base_asset_bytes)
                            ));
                        }
                        let uploaded = upload_scene3d_asset(&mut *ctx, asset, base_asset_bytes)?;
                        cache_bytes = cache_bytes.saturating_add(uploaded.gpu_bytes);
                        uploaded_assets.insert(asset.asset_id, uploaded);
                    }
                }
                // Lazily upload immutable GPU deformation buffers (undeformed VB,
                // skin VB, morph-delta rgba32float texture) ONLY for primitives
                // actually drawn with GPU deformation on this frame.
                for &(aid, pi) in &needed_deform_prims {
                    let already_uploaded = uploaded_assets
                        .get(&aid)
                        .and_then(|a| a.primitives.get(pi))
                        .and_then(Option::as_ref)
                        .is_some_and(|p| p.deform.is_some());
                    if already_uploaded {
                        continue;
                    }
                    let Some(deform_data) = params
                        .assets
                        .iter()
                        .find(|a| a.asset_id == aid)
                        .and_then(|a| a.primitives.get(pi))
                        .and_then(|p| p.deform.as_ref())
                    else {
                        continue;
                    };
                    let mut extra_bytes = uploaded_assets.get(&aid).map_or_else(
                        || estimate_primitive_deform_gpu_bytes(deform_data),
                        |a| a.estimate_additional_deform_bytes(deform_data),
                    );
                    if evict_for_headroom(&mut uploaded_assets, &mut cache_bytes, extra_bytes) {
                        flush_eviction(&self.uploaded_assets, &state.model_bg_cache);
                        // Recompute after eviction in case an unshared/unprotected base changed.
                        extra_bytes = uploaded_assets.get(&aid).map_or_else(
                            || estimate_primitive_deform_gpu_bytes(deform_data),
                            |a| a.estimate_additional_deform_bytes(deform_data),
                        );
                        if evict_for_headroom(&mut uploaded_assets, &mut cache_bytes, extra_bytes) {
                            flush_eviction(&self.uploaded_assets, &state.model_bg_cache);
                        }
                    }
                    if cache_bytes.saturating_add(extra_bytes) > frame_static_limit {
                        return Err(format!(
                            "scene3d static glTF deform GPU cache budget exceeded ({} > {frame_static_limit} bytes)",
                            cache_bytes.saturating_add(extra_bytes)
                        ));
                    }
                    if let Some(asset_entry) = uploaded_assets.get_mut(&aid) {
                        let added = upload_primitive_deform_into_asset(
                            &mut *ctx,
                            asset_entry,
                            pi,
                            deform_data,
                            deform_upload_commit_token.clone(),
                        )?;
                        cache_bytes = cache_bytes.saturating_add(added);
                    }
                }
            }

            for draw in params.draws {
                if let Scene3dGeometryRef::ProceduralMesh {
                    mesh_id,
                    revision,
                    vertex_bytes,
                    index_bytes,
                    index_count,
                } = draw.geometry
                {
                    if vertex_bytes.is_empty() || index_bytes.is_empty() || index_count == 0 {
                        continue;
                    }
                    let needs_upload = state
                        .procedural_meshes
                        .get(&mesh_id)
                        .is_none_or(|m| m.revision != revision);
                    if needs_upload {
                        upload_or_update_procedural_mesh(
                            &mut *ctx,
                            &mut state.procedural_meshes,
                            mesh_id,
                            revision,
                            vertex_bytes,
                            index_bytes,
                            index_count,
                        )?;
                    }
                }
            }
        }

        // Upload dynamic vertex buffers and instance buffers for this frame.
        {
            let mut ctx = ore.borrow_mut();
            let dyn_commit_token = if ctx.isRecording() {
                deferred_commit_token.clone()
            } else {
                None
            };
            if state.dynamic_vbs.len() < unique_dyn_streams.len() {
                state
                    .dynamic_vbs
                    .resize_with(unique_dyn_streams.len(), || None);
            }
            for (vb_slot, &(dyn_bytes, dyn_rev)) in unique_dyn_streams.iter().enumerate() {
                ensure_dynamic_vertex_buffer_with_revision(
                    &mut *ctx,
                    &mut state.dynamic_vbs[vb_slot],
                    dyn_bytes,
                    dyn_rev,
                    dyn_commit_token.as_ref(),
                    &mut bucket_headroom,
                    "nux.scene3d.dyn_vb",
                )?;
            }
            if needed_dummy_skin_bytes > 0 {
                let needed_u32 = u32::try_from(needed_dummy_skin_bytes)
                    .map_err(|_| "scene3d dummy skin VB size overflow".to_owned())?;
                if state
                    .dummy_skin_vb
                    .as_ref()
                    .is_none_or(|(_, cap, _)| *cap < needed_u32)
                {
                    let is_growth = state.dummy_skin_vb.is_some();
                    state.dummy_skin_vb = None;
                    let cap = if is_growth {
                        alloc_capacity_with_headroom(needed_u32, &mut bucket_headroom)
                    } else {
                        needed_u32
                    };
                    let zeros = vec![0u8; cap as usize];
                    let vb = make_ore_buffer(
                        &mut *ctx,
                        BufferUsage::vertex,
                        &zeros,
                        true,
                        "nux.scene3d.dummy_skin_vb",
                        "scene3d dummy skin vertex buffer",
                    )?;
                    state.dummy_skin_vb = Some((vb, cap, dyn_commit_token));
                }
            }

            if state.instance_vbs.len() < unique_inst_streams.len() {
                state
                    .instance_vbs
                    .resize_with(unique_inst_streams.len(), || None);
            }
            for (ib_slot, inst_bytes) in unique_inst_streams.iter().enumerate() {
                ensure_dynamic_vertex_buffer_with_headroom(
                    &mut *ctx,
                    &mut state.instance_vbs[ib_slot],
                    inst_bytes,
                    &mut bucket_headroom,
                    "nux.scene3d.inst_vb",
                )?;
            }

            for (batch_id, &(rev, inst_bytes)) in unique_cached_inst_streams.iter() {
                let byte_len = inst_bytes.len() as u32;
                let unchanged = state
                    .cached_instance_vbs
                    .get(&batch_id)
                    .is_some_and(|(_, cap, cached_rev)| *cached_rev == rev && *cap >= byte_len);
                if unchanged {
                    continue;
                }
                let existing_cap = state
                    .cached_instance_vbs
                    .get(&batch_id)
                    .map(|(_, cap, _)| *cap);
                if existing_cap.is_none_or(|cap| cap < byte_len) {
                    let is_growth = existing_cap.is_some();
                    state.cached_instance_vbs.remove(&batch_id);
                    let cap = if is_growth {
                        alloc_capacity_with_headroom(byte_len, &mut bucket_headroom)
                    } else {
                        byte_len
                    };
                    let vb = make_ore_buffer_with_capacity(
                        &mut *ctx,
                        BufferUsage::vertex,
                        cap,
                        inst_bytes,
                        false,
                        "nux.scene3d.cached_inst_vb",
                        "nux.scene3d.cached_inst_vb alloc",
                    )?;
                    state.cached_instance_vbs.insert(batch_id, (vb, cap, rev));
                } else if let Some((vb, _, cached_rev)) =
                    state.cached_instance_vbs.get_mut(&batch_id)
                {
                    let _ = vb.update(inst_bytes, byte_len, 0);
                    *cached_rev = rev;
                }
            }
        }

        // Invalidate per-surface cached BindGroups cleanly if the active ORE
        // context, GPU pipeline/shader cache, or shared model asset cache changed.
        {
            let cache_gen = self.bind_group_cache_generation;
            let assets_gen = self.uploaded_assets.eviction_generation();
            let assets_ptr = Rc::as_ptr(&self.uploaded_assets.0) as usize;
            let ore_matches = state
                .bg_cache_ore
                .as_ref()
                .is_some_and(|w| weak_ore_matches(w, &ore));
            if !ore_matches
                || state.bg_cache_generation != cache_gen
                || state.bg_cache_assets_generation != assets_gen
                || state.bg_cache_assets_ptr != assets_ptr
            {
                state.clear_bind_group_caches();
                if !ore_matches {
                    state.ubo_slab_ring.clear();
                }
                state.bg_cache_ore = Some(Rc::downgrade(&ore));
                state.bg_cache_generation = cache_gen;
                state.bg_cache_assets_generation = assets_gen;
                state.bg_cache_assets_ptr = assets_ptr;
                let observer: Weak<dyn Model3dAssetEvictionObserver> =
                    Rc::downgrade(&state.model_bg_cache) as Weak<dyn Model3dAssetEvictionObserver>;
                self.uploaded_assets.register_eviction_observer(observer);
            }
        }

        let Some(pbr_pipes) = self.pbr_pipelines.get(&sample_count) else {
            return Ok(None);
        };

        // Pack ALL per-draw uniforms (shadow + main Group 0 + custom material Group 1)
        // into the active ring slot's dynamic UBO slab chunks and issue a single upload
        // per chunk BEFORE Pass 0 and Pass 1 begin (zero mid-frame buffer orphaning and
        // O(1) steady-state GPU buffer count!).
        if !actual_plan.chunk_sizes.is_empty() {
            if state.ubo_slab_ring.staging.len() < actual_plan.chunk_sizes.len() {
                state
                    .ubo_slab_ring
                    .staging
                    .resize_with(actual_plan.chunk_sizes.len(), Vec::new);
            } else if state.ubo_slab_ring.staging.len() > actual_plan.chunk_sizes.len().max(1) {
                state
                    .ubo_slab_ring
                    .staging
                    .truncate(actual_plan.chunk_sizes.len().max(1));
            }
            for (ci, &chunk_used) in actual_plan.chunk_sizes.iter().enumerate() {
                let buf = &mut state.ubo_slab_ring.staging[ci];
                buf.clear();
                buf.resize(chunk_used as usize, 0);
            }
            for (di, &deform_bytes) in unique_deform_ubos.iter().enumerate() {
                if let Some(&slice) = deform_slices.get(di) {
                    let dst = &mut state.ubo_slab_ring.staging[slice.chunk_idx];
                    let start = slice.offset as usize;
                    dst[start..start + SCENE3D_DEFORM_UBO_BYTE_SIZE].copy_from_slice(deform_bytes);
                }
            }
            for (si, &(_, draw_idx)) in shadow_casters.iter().enumerate() {
                if let Some(&slice) = shadow_slices.get(si) {
                    let dst = &mut state.ubo_slab_ring.staging[slice.chunk_idx];
                    let start = slice.offset as usize;
                    dst[start..start + SCENE3D_SHADOW_UBO_BYTE_SIZE]
                        .copy_from_slice(params.draws[draw_idx].shadow_ubo_bytes);
                }
            }
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                let draw = &params.draws[draw_idx];
                let slice = draw_slices[slot_idx];
                let dst = &mut state.ubo_slab_ring.staging[slice.chunk_idx];
                let start = slice.offset as usize;
                dst[start..start + SCENE3D_UBO_BYTE_SIZE].copy_from_slice(draw.ubo_bytes);
                if let Some((mslice, _)) = mat_slices[slot_idx]
                    && let Some(mat) = draw.custom_material.as_ref()
                    && !mat.inputs_ubo.is_empty()
                {
                    let mdst = &mut state.ubo_slab_ring.staging[mslice.chunk_idx];
                    let mstart = mslice.offset as usize;
                    let copy_len = mat.inputs_ubo.len().min(mslice.bound_size as usize);
                    mdst[mstart..mstart + copy_len].copy_from_slice(&mat.inputs_ubo[..copy_len]);
                }
            }

            // Ensure GPU slab chunks for `ring_idx` (dropping superseded buffers and
            // pruning any BindGroups referencing them BEFORE allocating replacements so
            // peak GPU memory stays strictly within `MAX_SCENE3D_AGGREGATE_GPU_BYTES`),
            // then upload each chunk once for the entire frame.
            let mut ctx = ore.borrow_mut();
            let is_recording = ctx.isRecording();
            for (ci, &chunk_used) in actual_plan.chunk_sizes.iter().enumerate() {
                let needs_alloc = state.ubo_slab_ring.frames[ring_idx]
                    .chunks
                    .get(ci)
                    .is_none_or(|c| c.capacity < chunk_used);
                if needs_alloc {
                    let old_chunk = if ci < state.ubo_slab_ring.frames[ring_idx].chunks.len() {
                        Some(state.ubo_slab_ring.frames[ring_idx].chunks.remove(ci))
                    } else {
                        None
                    };
                    if let Some(old) = old_chunk {
                        let dead_key = ore_resource_key(&old.buffer);
                        state.prune_bind_groups_for_ubo(dead_key);
                        drop(old);
                    }
                    let cap = ubo_slab_chunk_capacity(chunk_used, &mut bucket_headroom);
                    ctx.clearLastError();
                    let buffer = ctx
                        .makeBuffer(&BufferDesc {
                            usage: BufferUsage::uniform,
                            size: cap,
                            data: None,
                            immutable: false,
                            label: Some("nux.scene3d.ubo_slab"),
                        })
                        .ok_or_else(|| {
                            format!("scene3d UBO slab allocation failed: {}", ctx.lastError())
                        })?;
                    let chunk_commit_token = if is_recording {
                        deferred_commit_token.clone()
                    } else {
                        None
                    };
                    let track_deferred = is_recording && deferred_commit_token.is_some();
                    state.ubo_slab_ring.frames[ring_idx].chunks.insert(
                        ci,
                        UboSlabChunk::new(buffer, cap, chunk_commit_token, track_deferred),
                    );
                }
                let staging_bytes = &state.ubo_slab_ring.staging[ci][..chunk_used as usize];
                state.ubo_slab_ring.frames[ring_idx].chunks[ci]
                    .buffer
                    .update(staging_bytes, chunk_used, 0)
                    .map_err(|e| format!("scene3d UBO slab upload failed: {e:?}"))?;
                state.ubo_slab_ring.frames[ring_idx].chunks[ci]
                    .record_deferred_update_and_bind(deferred_frame_ordinal);
            }
            // Rotate the ring so the next frame writes into a distinct slab slot while
            // the GPU is still reading `frames[ring_idx]`.
            state.ubo_slab_ring.advance_ring();
        }

        state.frame_seq = state.frame_seq.wrapping_add(1);
        let frame_seq = state.frame_seq;

        let uploaded_assets = self.uploaded_assets.0.borrow();

        // ---- Pass 0: Optional 1024x1024 directional shadow map ----
        if want_shadow
            && !shadow_slices.is_empty()
            && let Some(ref shadow_pipes) = self.shadow_pipelines
            && let (Some(shadow_color), Some(shadow_depth)) =
                (state.shadow_color.as_ref(), state.shadow_depth.as_ref())
        {
            let shadow_pipes: &CompiledShadowPipelines = shadow_pipes;

            let shadow_bgs: Vec<(AnyResourceHandle, [Option<u32>; 2], Scene3dVertexMode)> = {
                let mut ctx = ore.borrow_mut();
                let Some((_, fallback_white_view)) = self.fallback_white_tex.as_ref() else {
                    return Ok(None);
                };
                let Some(fallback_sampler) = self.fallback_sampler.as_ref() else {
                    return Ok(None);
                };
                let fallback_morph_view = self
                    .fallback_morph_tex
                    .as_ref()
                    .map(|(_, v, _)| v)
                    .unwrap_or(fallback_white_view);
                let mut model_bgs = state.model_bg_cache.0.borrow_mut();
                let mut bgs = Vec::with_capacity(shadow_casters.len());
                for (si, &(slot_idx, draw_idx)) in shadow_casters.iter().enumerate() {
                    let draw = &params.draws[draw_idx];
                    let deform_slot = draw_deform_slots[slot_idx];
                    let (prim_has_deform, prim_morph_view) = deform_slot
                        .map_or((false, None), |_| match draw.geometry {
                            Scene3dGeometryRef::ModelPrimitive {
                                asset_id,
                                primitive_index,
                                ..
                            } => uploaded_assets.get(&asset_id).map_or((false, None), |a| {
                                let has = a
                                    .primitives
                                    .get(primitive_index)
                                    .and_then(Option::as_ref)
                                    .is_some_and(|p| p.deform.is_some());
                                (has, a.deform_morph_view(primitive_index))
                            }),
                            _ => (false, None),
                        });
                    let eff_inst = effective_draw_instance_count(draw);
                    let mode = if prim_has_deform && shadow_pipes.deformed.is_some() {
                        Scene3dVertexMode::Deformed
                    } else if eff_inst > 0 && shadow_pipes.instanced.is_some() {
                        Scene3dVertexMode::Instanced
                    } else {
                        Scene3dVertexMode::Single
                    };
                    let variant_set = shadow_pipes.variants(mode);
                    let slice = shadow_slices[si];
                    let ubo = &state.ubo_slab_ring.frames[ring_idx].chunks[slice.chunk_idx].buffer;
                    let is_dynamic = layout_binding0_ubo_info(&variant_set.group0_layout)
                        .is_some_and(|(dyn_off, _)| dyn_off);
                    let (ubo_bind_offset, dyn_offset0) = if is_dynamic {
                        (0u32, Some(slice.offset))
                    } else {
                        (slice.offset, None)
                    };
                    let (deform_bind, dyn_offset1, morph_view_opt) = if mode
                        == Scene3dVertexMode::Deformed
                        && let Some(dslot) = deform_slot
                        && let Some(dslice) = deform_slices.get(dslot).copied()
                    {
                        let dbuf =
                            &state.ubo_slab_ring.frames[ring_idx].chunks[dslice.chunk_idx].buffer;
                        let d_dyn = layout_binding_ubo_info(&variant_set.group0_layout, 13)
                            .is_some_and(|(dyn_off, _)| dyn_off);
                        let (doff, ddyn) = if d_dyn {
                            (0u32, Some(dslice.offset))
                        } else {
                            (dslice.offset, None)
                        };
                        let mview = prim_morph_view.unwrap_or(fallback_morph_view);
                        (Some((dbuf, doff, dslice.bound_size)), ddyn, Some(mview))
                    } else {
                        (None, None, None)
                    };
                    let asset_opt = draw
                        .texture_asset_id
                        .and_then(|aid| uploaded_assets.get(&aid));
                    let (base_view, base_samp) = resolve_pbr_texture(
                        asset_opt,
                        draw.base_color_texture,
                        fallback_white_view,
                        fallback_sampler,
                    );
                    let shadow_bg_key = CachedShadowBgKey {
                        layout: ore_resource_key(&variant_set.group0_layout),
                        ubo: ore_resource_key(ubo),
                        ubo_offset: ubo_bind_offset,
                        ubo_size: slice.bound_size,
                        deform_ubo: deform_bind
                            .map(|(b, off, sz)| (ore_resource_key(b), off, sz)),
                        morph_view: morph_view_opt.map(ore_resource_key),
                        base_view: ore_resource_key(base_view),
                        base_sampler: ore_resource_key(base_samp),
                    };
                    let bg = if let Some(cached) = lookup_or_touch_bg_map(
                        &mut model_bgs.cached_shadow_bgs,
                        &shadow_bg_key,
                        frame_seq,
                    ) {
                        cached
                    } else {
                        let bg = build_scene3d_shadow_bind_group(
                            &mut *ctx,
                            &variant_set.group0_layout,
                            ubo,
                            ubo_bind_offset,
                            slice.bound_size,
                            base_view,
                            base_samp,
                            deform_bind,
                            morph_view_opt,
                        )?;
                        let is_recording = ctx.isRecording();
                        insert_bg_map(
                            &mut model_bgs.cached_shadow_bgs,
                            shadow_bg_key,
                            bg.clone(),
                            frame_seq,
                            if is_recording {
                                deferred_commit_token.clone()
                            } else {
                                None
                            },
                            MAX_CACHED_SHADOW_BG_ENTRIES,
                        );
                        bg
                    };
                    bgs.push((bg, [dyn_offset0, dyn_offset1], mode));
                }
                bgs
            };

            let shadow_pass_desc = build_color_depth_pass_desc(
                &shadow_color.view,
                None,
                &shadow_depth.view,
                ClearColor {
                    r: 1.0,
                    g: 1.0,
                    b: 1.0,
                    a: 1.0,
                },
                SCENE3D_SHADOW_LABEL,
            );

            let Some(mut pass) = beginRecordedRenderPass(ore.clone(), &shadow_pass_desc) else {
                return Err("scene3d shadow render pass creation failed".to_owned());
            };
            {
                for (si, &(slot_idx, draw_idx)) in shadow_casters.iter().enumerate() {
                    let draw = &params.draws[draw_idx];
                    let (ref shadow_bg, shadow_dyn_offs, mode) = shadow_bgs[si];
                    let Some((vb, skin_vb, ib, index_count)) = resolve_draw_buffers(
                        &uploaded_assets,
                        draw,
                        mode == Scene3dVertexMode::Deformed,
                        draw_dyn_vb_slots.get(slot_idx).copied().flatten(),
                        &state.dynamic_vbs,
                        state.dummy_skin_vb.as_ref().map(|(b, _, _)| b),
                        &state.procedural_meshes,
                    ) else {
                        continue;
                    };
                    let inst_vb = if mode == Scene3dVertexMode::Instanced {
                        resolve_instance_vb(
                            draw_inst_vb_slots.get(slot_idx).copied().flatten(),
                            &state.instance_vbs,
                            &state.cached_instance_vbs,
                        )
                    } else {
                        None
                    };
                    let eff_inst = effective_draw_instance_count(draw);
                    let final_mode = match mode {
                        Scene3dVertexMode::Deformed if skin_vb.is_some() => {
                            Scene3dVertexMode::Deformed
                        }
                        Scene3dVertexMode::Instanced if inst_vb.is_some() && eff_inst > 0 => {
                            Scene3dVertexMode::Instanced
                        }
                        _ => Scene3dVertexMode::Single,
                    };
                    if final_mode != mode {
                        continue;
                    }
                    let variant_set = shadow_pipes.variants(final_mode);
                    let Some(pipeline) = variant_set.pipeline_for(draw.double_sided, draw.mirrored)
                    else {
                        continue;
                    };
                    pass.setPipeline(Some(pipeline));
                    bind_group_with_dynamic_offsets(&mut *pass, 0, shadow_bg, shadow_dyn_offs);
                    pass.setVertexBuffer(0, Some(vb), 0);
                    match final_mode {
                        Scene3dVertexMode::Deformed => {
                            if let Some(svb) = skin_vb {
                                pass.setVertexBuffer(1, Some(svb), 0);
                            }
                        }
                        Scene3dVertexMode::Instanced => {
                            if let Some(ivb) = inst_vb {
                                pass.setVertexBuffer(1, Some(ivb), 0);
                            }
                        }
                        Scene3dVertexMode::Single => {}
                    }
                    pass.setIndexBuffer(Some(ib), IndexFormat::uint32, 0);
                    let instances = if final_mode == Scene3dVertexMode::Instanced {
                        eff_inst
                    } else {
                        1
                    };
                    pass.drawIndexed(index_count, instances, 0, 0, 0);
                }
                pass.finish();
            }
        }

        // ---- Pass 1: Main color + depth PBR / Material3D pass ----
        let mut pending_bg1_entries: Vec<Option<PendingBg1Insert>> = Vec::new();
        struct PreparedMainDrawBindGroups {
            bg0: AnyResourceHandle,
            bg0_dyn_offsets: [Option<u32>; 2],
            bg1: Option<AnyResourceHandle>,
            bg1_dyn_offset: Option<u32>,
            pending_bg1_idx: Option<usize>,
            custom_mat_id: Option<u32>,
            mode: Scene3dVertexMode,
        }
        let draw_bind_groups: Vec<PreparedMainDrawBindGroups> = {
            let mut ctx = ore.borrow_mut();
            let is_recording = ctx.isRecording();
            let Some((_, fallback_white_view)) = self.fallback_white_tex.as_ref() else {
                return Ok(None);
            };
            let Some((_, fallback_normal_view)) = self.fallback_normal_tex.as_ref() else {
                return Ok(None);
            };
            let Some(fallback_sampler) = self.fallback_sampler.as_ref() else {
                return Ok(None);
            };
            let Some(shadow_nearest_sampler) = self.shadow_nearest_sampler.as_ref() else {
                return Ok(None);
            };
            let fallback_morph_view = self
                .fallback_morph_tex
                .as_ref()
                .map(|(_, v, _)| v)
                .unwrap_or(fallback_white_view);
            let shadow_view = if want_shadow && let Some(ref sc) = state.shadow_color {
                &sc.view
            } else {
                fallback_white_view
            };

            let mut model_bgs = state.model_bg_cache.0.borrow_mut();
            let fallback_white_key = ore_resource_key(fallback_white_view);
            let fallback_sampler_key = ore_resource_key(fallback_sampler);
            let mut layouts_with_cacheable_user_tex: Vec<OreResourceKey> = Vec::new();
            let mut layouts_with_noncacheable_user_tex: Vec<OreResourceKey> = Vec::new();

            let mut groups = Vec::with_capacity(ordered_indices.len());
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                let draw = &params.draws[draw_idx];
                let (custom_mat_id, mode) = draw_resolved_pipes[slot_idx];
                let pipes = custom_mat_id
                    .and_then(|aid| self.custom_materials.get(&(aid, sample_count)))
                    .unwrap_or(pbr_pipes);
                let variant_set = pipes.variants(mode);

                let draw_slice = draw_slices[slot_idx];
                let ubo =
                    &state.ubo_slab_ring.frames[ring_idx].chunks[draw_slice.chunk_idx].buffer;
                let bg0_is_dynamic = layout_binding0_ubo_info(&variant_set.group0_layout)
                    .is_some_and(|(dyn_off, _)| dyn_off);
                let (bg0_ubo_offset, bg0_dyn_offset0) = if bg0_is_dynamic {
                    (0u32, Some(draw_slice.offset))
                } else {
                    (draw_slice.offset, None)
                };

                let (deform_bind, bg0_dyn_offset1, morph_view_opt) = if mode
                    == Scene3dVertexMode::Deformed
                    && let Some(dslot) = draw_deform_slots[slot_idx]
                    && let Some(dslice) = deform_slices.get(dslot).copied()
                {
                    let dbuf =
                        &state.ubo_slab_ring.frames[ring_idx].chunks[dslice.chunk_idx].buffer;
                    let d_dyn = layout_binding_ubo_info(&variant_set.group0_layout, 13)
                        .is_some_and(|(dyn_off, _)| dyn_off);
                    let (doff, ddyn) = if d_dyn {
                        (0u32, Some(dslice.offset))
                    } else {
                        (dslice.offset, None)
                    };
                    let prim_morph_view = match draw.geometry {
                        Scene3dGeometryRef::ModelPrimitive {
                            asset_id,
                            primitive_index,
                            ..
                        } => uploaded_assets
                            .get(&asset_id)
                            .and_then(|a| a.deform_morph_view(primitive_index)),
                        _ => None,
                    };
                    let mview = prim_morph_view.unwrap_or(fallback_morph_view);
                    (Some((dbuf, doff, dslice.bound_size)), ddyn, Some(mview))
                } else {
                    (None, None, None)
                };

                let asset_opt = draw
                    .texture_asset_id
                    .and_then(|aid| uploaded_assets.get(&aid));
                let [
                    mut base_pair,
                    (mr_view, mr_samp),
                    (em_view, em_samp),
                    (normal_view, normal_samp),
                    (occ_view, occ_samp),
                ] = resolve_pbr_texture_set(
                    asset_opt,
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
                if draw.use_contact_shadow_texture
                    && let Some((_, cs_view)) = self.contact_shadow_tex.as_ref()
                {
                    base_pair = (
                        cs_view,
                        self.contact_shadow_sampler
                            .as_ref()
                            .unwrap_or(fallback_sampler),
                    );
                }
                let (base_view, base_samp) = base_pair;

                let bg0_key = CachedBg0Key {
                    layout: ore_resource_key(&variant_set.group0_layout),
                    ubo: ore_resource_key(ubo),
                    ubo_offset: bg0_ubo_offset,
                    ubo_size: draw_slice.bound_size,
                    deform_ubo: deform_bind.map(|(b, off, sz)| (ore_resource_key(b), off, sz)),
                    morph_view: morph_view_opt.map(ore_resource_key),
                    views: [
                        ore_resource_key(base_view),
                        ore_resource_key(mr_view),
                        ore_resource_key(em_view),
                        ore_resource_key(normal_view),
                        ore_resource_key(occ_view),
                        ore_resource_key(shadow_view),
                    ],
                    samplers: [
                        ore_resource_key(base_samp),
                        ore_resource_key(mr_samp),
                        ore_resource_key(em_samp),
                        ore_resource_key(normal_samp),
                        ore_resource_key(occ_samp),
                        ore_resource_key(shadow_nearest_sampler),
                    ],
                };
                let bg0 = if let Some(cached) =
                    lookup_or_touch_bg_map(&mut model_bgs.cached_bg0, &bg0_key, frame_seq)
                {
                    cached
                } else {
                    let bg0 = build_scene3d_group0_bind_group(
                        &mut *ctx,
                        &variant_set.group0_layout,
                        ubo,
                        bg0_ubo_offset,
                        draw_slice.bound_size,
                        [
                            base_view,
                            mr_view,
                            em_view,
                            normal_view,
                            occ_view,
                            shadow_view,
                        ],
                        [
                            base_samp,
                            mr_samp,
                            em_samp,
                            normal_samp,
                            occ_samp,
                            shadow_nearest_sampler,
                        ],
                        deform_bind,
                        morph_view_opt,
                    )?;
                    insert_bg_map(
                        &mut model_bgs.cached_bg0,
                        bg0_key,
                        bg0.clone(),
                        frame_seq,
                        if is_recording {
                            deferred_commit_token.clone()
                        } else {
                            None
                        },
                        MAX_CACHED_BG0_ENTRIES,
                    );
                    bg0
                };

                let (bg1, bg1_dyn_offset, pending_bg1_idx) = if custom_mat_id.is_some()
                    && let (Some(layout1), Some(mat)) = (
                        variant_set.group1_layout.as_ref(),
                        draw.custom_material.as_ref(),
                    ) {
                    let (mat_ubo, bg1_dyn_offset) = if let Some((mslice, is_dynamic)) =
                        mat_slices[slot_idx]
                    {
                        let mbuf =
                            &state.ubo_slab_ring.frames[ring_idx].chunks[mslice.chunk_idx].buffer;
                        if is_dynamic {
                            (Some((mbuf, 0u32, mslice.bound_size)), Some(mslice.offset))
                        } else {
                            (Some((mbuf, mslice.offset, mslice.bound_size)), None)
                        }
                    } else {
                        (None, None)
                    };
                    let (active_user_textures, active_tex_count) =
                        collect_layout_user_textures(layout1, mat.user_textures);
                    // On deferred recording contexts, `wrap_image_for_sampling` returns a
                    // reserved handle before replay verifies whether the image is backed.
                    // Caching user-texture Group 1 bind groups on deferred contexts is safe
                    // when (1) the host exposes `deferred_frame_commit_token` so any skipped
                    // or unbacked replay handle is evicted on the next frame, and (2) every
                    // bound user image has immutable backing content (e.g. `DeferredRenderImage`
                    // or decoded bitmap `RiveRenderImage`), never mutable canvas/video targets.
                    let can_cache_bg1 = mat.allow_user_texture_cache
                        && (active_tex_count == 0
                            || !is_recording
                            || (deferred_commit_token.is_some()
                                && active_user_textures
                                    .iter()
                                    .flatten()
                                    .all(|tex| tex.image.has_immutable_content())));
                    let layout1_key = ore_resource_key(layout1);
                    let mut user_tex_keys = [None; MAX_GROUP1_USER_TEXTURES];
                    for (idx, tex_opt) in active_user_textures.iter().enumerate() {
                        if let Some(tex) = tex_opt {
                            user_tex_keys[idx] = Some(CachedBg1TextureKey {
                                binding: tex.binding,
                                image_identity: tex.image.image_identity(),
                                deferred_id: tex.image.deferred_image_id(),
                                deferred_generation: tex.image.deferred_image_generation(),
                                width: tex.image.width(),
                                height: tex.image.height(),
                            });
                        }
                    }
                    let mat_key = CachedBg1MaterialKey {
                        layout: layout1_key,
                        fallback_view: fallback_white_key,
                        fallback_sampler: fallback_sampler_key,
                        user_textures: user_tex_keys,
                    };
                    let mat_ubo_key: CachedBg1UboKey =
                        mat_ubo.map(|(b, off, sz)| (ore_resource_key(b), off, sz));
                    let entry_commit_token = if is_recording {
                        deferred_commit_token.clone()
                    } else {
                        None
                    };
                    if can_cache_bg1 {
                        if active_tex_count > 0
                            && !layouts_with_cacheable_user_tex.contains(&layout1_key)
                        {
                            layouts_with_cacheable_user_tex.push(layout1_key);
                        }
                        if let Some(pos) = state
                            .cached_bg1
                            .iter()
                            .position(|entry| entry.key == mat_key)
                        {
                            state.cached_bg1[pos].last_used_frame = frame_seq;
                            if pos != 0 {
                                state.cached_bg1[..=pos].rotate_right(1);
                            }
                            if let Some(sb) = state.cached_bg1[0]
                                .slab_bgs
                                .iter_mut()
                                .find(|s| s.mat_ubo == mat_ubo_key)
                            {
                                sb.last_used_frame = frame_seq;
                                (Some(sb.bind_group.clone()), bg1_dyn_offset, None)
                            } else if let Some((pidx, bg)) =
                                pending_bg1_entries.iter().enumerate().find_map(|(i, opt)| {
                                    match opt {
                                        Some(PendingBg1Insert::AttachSlab {
                                            mat_key: mk,
                                            slab_bg,
                                            ..
                                        }) if *mk == mat_key && slab_bg.mat_ubo == mat_ubo_key => {
                                            Some((i, slab_bg.bind_group.clone()))
                                        }
                                        _ => None,
                                    }
                                })
                            {
                                (Some(bg), bg1_dyn_offset, Some(pidx))
                            } else {
                                // Reuse the already-wrapped & committed TextureViews across UBO
                                // ring slots (0 extra image wraps!) and attach a slab-specific BG1.
                                let bg = build_scene3d_group1_bind_group(
                                    &mut *ctx,
                                    layout1,
                                    mat_ubo,
                                    &state.cached_bg1[0].wrapped_views,
                                    fallback_white_view,
                                    fallback_sampler,
                                    "nux.scene3d.bg1",
                                    "scene3d Group 1 bind group",
                                )?;
                                let pidx = pending_bg1_entries.len();
                                pending_bg1_entries.push(Some(PendingBg1Insert::AttachSlab {
                                    mat_key,
                                    slab_bg: CachedBg1SlabBindGroup {
                                        mat_ubo: mat_ubo_key,
                                        bind_group: bg.clone(),
                                        deferred_commit_token: entry_commit_token,
                                        last_used_frame: frame_seq,
                                    },
                                    frame_seq,
                                }));
                                (Some(bg), bg1_dyn_offset, Some(pidx))
                            }
                        } else if let Some(pidx) = pending_bg1_entries.iter().position(|opt| {
                            matches!(
                                opt,
                                Some(PendingBg1Insert::NewMaterial(e)) if e.key == mat_key
                            )
                        }) {
                            let existing_bg = match pending_bg1_entries[pidx].as_ref() {
                                Some(PendingBg1Insert::NewMaterial(e)) => e
                                    .slab_bgs
                                    .iter()
                                    .find(|s| s.mat_ubo == mat_ubo_key)
                                    .map(|s| s.bind_group.clone()),
                                _ => None,
                            };
                            if let Some(bg) = existing_bg {
                                (Some(bg), bg1_dyn_offset, Some(pidx))
                            } else if let Some((attach_idx, bg)) =
                                pending_bg1_entries.iter().enumerate().find_map(|(i, opt)| {
                                    match opt {
                                        Some(PendingBg1Insert::AttachSlab {
                                            mat_key: mk,
                                            slab_bg,
                                            ..
                                        }) if *mk == mat_key && slab_bg.mat_ubo == mat_ubo_key => {
                                            Some((i, slab_bg.bind_group.clone()))
                                        }
                                        _ => None,
                                    }
                                })
                            {
                                (Some(bg), bg1_dyn_offset, Some(attach_idx))
                            } else if let Some(PendingBg1Insert::NewMaterial(e)) =
                                pending_bg1_entries[pidx].as_ref()
                            {
                                let bg = build_scene3d_group1_bind_group(
                                    &mut *ctx,
                                    layout1,
                                    mat_ubo,
                                    e.wrapped_views.as_slice(),
                                    fallback_white_view,
                                    fallback_sampler,
                                    "nux.scene3d.bg1",
                                    "scene3d Group 1 bind group",
                                )?;
                                let attach_idx = pending_bg1_entries.len();
                                pending_bg1_entries.push(Some(PendingBg1Insert::AttachSlab {
                                    mat_key,
                                    slab_bg: CachedBg1SlabBindGroup {
                                        mat_ubo: mat_ubo_key,
                                        bind_group: bg.clone(),
                                        deferred_commit_token: entry_commit_token,
                                        last_used_frame: frame_seq,
                                    },
                                    frame_seq,
                                }));
                                (Some(bg), bg1_dyn_offset, Some(attach_idx))
                            } else {
                                (None, bg1_dyn_offset, None)
                            }
                        } else {
                            let mut wrapped_views: Vec<(u8, AnyResourceHandle)> =
                                Vec::with_capacity(active_tex_count);
                            let mut retained_images: Vec<Rc<dyn RenderImage>> =
                                Vec::with_capacity(active_tex_count);
                            let mut all_wrapped = true;
                            for tex in active_user_textures.iter().flatten() {
                                if let Some(view) = wrap_image_for_sampling(&mut *ctx, tex.image) {
                                    retained_images.push(tex.image.retain_image());
                                    wrapped_views.push((tex.binding, view));
                                } else {
                                    all_wrapped = false;
                                }
                            }
                            let bg = build_scene3d_group1_bind_group(
                                &mut *ctx,
                                layout1,
                                mat_ubo,
                                &wrapped_views,
                                fallback_white_view,
                                fallback_sampler,
                                "nux.scene3d.bg1",
                                "scene3d Group 1 bind group",
                            )?;
                            // Only cache when every requested user texture wrapped cleanly, and
                            // defer insertion until Pass 1 actually binds `bg` via `setBindGroup`
                            // so skipped draws or failed passes cannot pin an unverified handle.
                            let pidx = if all_wrapped {
                                let idx = pending_bg1_entries.len();
                                pending_bg1_entries.push(Some(PendingBg1Insert::NewMaterial(
                                    CachedBg1Entry {
                                        key: mat_key,
                                        slab_bgs: vec![CachedBg1SlabBindGroup {
                                            mat_ubo: mat_ubo_key,
                                            bind_group: bg.clone(),
                                            deferred_commit_token: entry_commit_token.clone(),
                                            last_used_frame: frame_seq,
                                        }],
                                        wrapped_views,
                                        _retained_images: retained_images,
                                        views_commit_token: entry_commit_token,
                                        last_used_frame: frame_seq,
                                    },
                                )));
                                Some(idx)
                            } else {
                                None
                            };
                            (Some(bg), bg1_dyn_offset, pidx)
                        }
                    } else {
                        // Live video, mutable deferred texture, or sessionless deferred
                        // user-texture material: never cache Group 1 bind groups for this
                        // draw, and only prune cached entries referencing genuinely mutable
                        // bindings (`!has_immutable_content()`) or this exact material key,
                        // so sibling draws sharing an immutable texture remain cached.
                        if !layouts_with_noncacheable_user_tex.contains(&layout1_key) {
                            layouts_with_noncacheable_user_tex.push(layout1_key);
                        }
                        if active_tex_count > 0 {
                            let evict_entry = |ek: &CachedBg1MaterialKey| -> bool {
                                *ek == mat_key
                                    || active_user_textures
                                        .iter()
                                        .flatten()
                                        .filter(|tex| !tex.image.has_immutable_content())
                                        .any(|tex| {
                                            let id = tex.image.image_identity();
                                            ek.user_textures
                                                .iter()
                                                .flatten()
                                                .any(|k| k.image_identity == id)
                                        })
                            };
                            state.cached_bg1.retain(|e| !evict_entry(&e.key));
                            for pending_opt in &mut pending_bg1_entries {
                                let should_clear = match pending_opt.as_ref() {
                                    Some(PendingBg1Insert::NewMaterial(e)) => evict_entry(&e.key),
                                    Some(PendingBg1Insert::AttachSlab { mat_key: mk, .. }) => {
                                        evict_entry(mk)
                                    }
                                    None => false,
                                };
                                if should_clear {
                                    *pending_opt = None;
                                }
                            }
                        }
                        let mut wrapped_views: Vec<(u8, AnyResourceHandle)> =
                            Vec::with_capacity(active_tex_count);
                        for tex in active_user_textures.iter().flatten() {
                            if let Some(view) = wrap_image_for_sampling(&mut *ctx, tex.image) {
                                wrapped_views.push((tex.binding, view));
                            }
                        }
                        (
                            Some(build_scene3d_group1_bind_group(
                                &mut *ctx,
                                layout1,
                                mat_ubo,
                                &wrapped_views,
                                fallback_white_view,
                                fallback_sampler,
                                "nux.scene3d.bg1",
                                "scene3d Group 1 bind group",
                            )?),
                            bg1_dyn_offset,
                            None,
                        )
                    }
                } else {
                    (None, None, None)
                };

                groups.push(PreparedMainDrawBindGroups {
                    bg0,
                    bg0_dyn_offsets: [bg0_dyn_offset0, bg0_dyn_offset1],
                    bg1,
                    bg1_dyn_offset,
                    pending_bg1_idx,
                    custom_mat_id,
                    mode,
                });
            }
            // If a layout only received non-cacheable user-texture draws on this
            // frame (e.g. a material switched from immutable to mutable/video),
            // drop any lingering image-retaining entries for that layout right away
            // while preserving layouts still actively used by immutable-texture draws.
            if !layouts_with_noncacheable_user_tex.is_empty() {
                state.cached_bg1.retain(|e| {
                    e._retained_images.is_empty()
                        || !layouts_with_noncacheable_user_tex.contains(&e.key.layout)
                        || layouts_with_cacheable_user_tex.contains(&e.key.layout)
                });
            }
            // Drop stale image-retaining Group 1 entries that have been idle across
            // multiple UBO ring cycles so unmounted custom materials never pin large images.
            state.cached_bg1.retain(|e| {
                e._retained_images.is_empty()
                    || frame_seq.saturating_sub(e.last_used_frame)
                        <= SCENE3D_BG1_IDLE_IMAGE_FRAMES
            });
            groups
        };

        let (Some(color_target), Some(depth_target)) = (state.color.as_ref(), state.depth.as_ref())
        else {
            return Ok(None);
        };

        let clear_a = sanitize_color_channel(params.clear_color[3]);
        let clear = [
            sanitize_color_channel(params.clear_color[0]) * clear_a,
            sanitize_color_channel(params.clear_color[1]) * clear_a,
            sanitize_color_channel(params.clear_color[2]) * clear_a,
            clear_a,
        ];
        let pass_desc = build_color_depth_pass_desc(
            &color_target.view,
            state.msaa_color.as_ref().map(|m| &m.view),
            &depth_target.view,
            ClearColor {
                r: clear[0],
                g: clear[1],
                b: clear[2],
                a: clear[3],
            },
            SCENE3D_LABEL,
        );

        let Some(mut pass) = beginRecordedRenderPass(ore.clone(), &pass_desc) else {
            return Err("scene3d main render pass creation failed".to_owned());
        };
        {
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                let draw = &params.draws[draw_idx];
                let prepared = &draw_bind_groups[slot_idx];
                let Some((vb, skin_vb, ib, index_count)) = resolve_draw_buffers(
                    &uploaded_assets,
                    draw,
                    prepared.mode == Scene3dVertexMode::Deformed,
                    draw_dyn_vb_slots.get(slot_idx).copied().flatten(),
                    &state.dynamic_vbs,
                    state.dummy_skin_vb.as_ref().map(|(b, _, _)| b),
                    &state.procedural_meshes,
                ) else {
                    continue;
                };
                if prepared.mode == Scene3dVertexMode::Deformed && skin_vb.is_none() {
                    continue;
                }
                let pipes = prepared
                    .custom_mat_id
                    .and_then(|aid| self.custom_materials.get(&(aid, sample_count)))
                    .unwrap_or(pbr_pipes);
                let variant_set = pipes.variants(prepared.mode);
                let Some(pipeline) =
                    variant_set.pipeline_for(draw.blend_mode, draw.double_sided, draw.mirrored)
                else {
                    continue;
                };
                pass.setPipeline(Some(pipeline));
                bind_group_with_dynamic_offsets(&mut *pass, 0, &prepared.bg0, prepared.bg0_dyn_offsets);
                if let Some(ref bg1) = prepared.bg1 {
                    if let Some(off) = prepared.bg1_dyn_offset {
                        let offs = [off];
                        pass.setBindGroup(1, Some(bg1), Some(&offs), 1);
                    } else {
                        pass.setBindGroup(1, Some(bg1), None, 0);
                    }
                    if let Some(pidx) = prepared.pending_bg1_idx
                        && let Some(pending) = pending_bg1_entries[pidx].take()
                    {
                        let per_material_slab_cap = actual_plan
                            .chunk_sizes
                            .len()
                            .max(2)
                            .saturating_mul(SCENE3D_UBO_RING_SLOTS)
                            .min(MAX_CACHED_BG1_SLABS_PER_MATERIAL_CAP);
                        match pending {
                            PendingBg1Insert::NewMaterial(entry) => {
                                insert_cached_bg1(
                                    &mut state.cached_bg1,
                                    entry,
                                    per_material_slab_cap,
                                );
                            }
                            PendingBg1Insert::AttachSlab {
                                mat_key,
                                slab_bg,
                                frame_seq,
                            } => {
                                attach_cached_bg1_slab(
                                    &mut state.cached_bg1,
                                    mat_key,
                                    slab_bg,
                                    frame_seq,
                                    per_material_slab_cap,
                                );
                            }
                        }
                    }
                }
                pass.setVertexBuffer(0, Some(vb), 0);
                let eff_inst = effective_draw_instance_count(draw);
                let instances = match prepared.mode {
                    Scene3dVertexMode::Deformed => {
                        if let Some(svb) = skin_vb {
                            pass.setVertexBuffer(1, Some(svb), 0);
                        }
                        1
                    }
                    Scene3dVertexMode::Instanced => {
                        if eff_inst > 0
                            && let Some(ivb) = resolve_instance_vb(
                                draw_inst_vb_slots.get(slot_idx).copied().flatten(),
                                &state.instance_vbs,
                                &state.cached_instance_vbs,
                            )
                        {
                            pass.setVertexBuffer(1, Some(ivb), 0);
                            eff_inst
                        } else {
                            1
                        }
                    }
                    Scene3dVertexMode::Single => 1,
                };
                pass.setIndexBuffer(Some(ib), IndexFormat::uint32, 0);
                pass.drawIndexed(index_count, instances, 0, 0, 0);
            }
            pass.finish();
        }
        drop(uploaded_assets);

        state.last_sample_count = Some(sample_count);
        state.last_confirmed_max_samples = Some(confirmed_max_samples);
        state.last_memoryless_targets = Some(memoryless_targets);
        let canvas = state.color.as_ref().map(|t| t.canvas.clone());
        factory.scrub_state_after_ore();
        Ok(canvas)
    }
}

#[inline]
fn effective_draw_instance_count(draw: &Scene3dPassDraw<'_>) -> u32 {
    if let Some(bytes) = draw.instance_bytes
        && draw.instance_count > 0
    {
        let avail = (bytes.len() / SCENE3D_INSTANCE_STRIDE as usize) as u32;
        draw.instance_count.min(avail)
    } else {
        0
    }
}

fn estimate_scene3d_submitted_indices(
    params: &Scene3dPassParams<'_>,
    ordered_indices: &[usize],
    uploaded_assets: &CompactU64HashMap<u32, UploadedModelAsset>,
    want_shadow: bool,
) -> (u64, u64) {
    let mut main_total = 0u64;
    let mut shadow_total = 0u64;
    for &draw_idx in ordered_indices {
        let draw = &params.draws[draw_idx];
        let index_count = match draw.geometry {
            Scene3dGeometryRef::ProceduralMesh {
                vertex_bytes,
                index_bytes,
                index_count,
                ..
            } => {
                if vertex_bytes.is_empty() || index_bytes.is_empty() || index_count == 0 {
                    0u64
                } else {
                    u64::from(index_count)
                }
            }
            Scene3dGeometryRef::ModelPrimitive {
                asset_id,
                primitive_index,
                ..
            } => params
                .assets
                .iter()
                .find(|a| a.asset_id == asset_id)
                .and_then(|a| a.primitives.get(primitive_index))
                .and_then(|p| {
                    (!p.vertex_bytes.is_empty() && !p.index_bytes.is_empty() && p.index_count > 0)
                        .then_some(u64::from(p.index_count))
                })
                .or_else(|| {
                    uploaded_assets
                        .get(&asset_id)
                        .and_then(|a| a.primitives.get(primitive_index))
                        .and_then(|p| p.as_ref())
                        .map(|p| u64::from(p.index_count))
                })
                .unwrap_or(0),
        };
        if index_count == 0 {
            continue;
        }
        let eff_inst = effective_draw_instance_count(draw);
        let instances = if eff_inst > 0 { u64::from(eff_inst) } else { 1 };
        let submitted = index_count.saturating_mul(instances);
        main_total = main_total.saturating_add(submitted);
        if want_shadow && draw_casts_directional_shadow(draw) {
            shadow_total = shadow_total.saturating_add(submitted);
        }
    }
    (main_total, shadow_total)
}

fn bind_group_with_dynamic_offsets(
    pass: &mut dyn nux_ore_metal::render_pass::RenderPassApi,
    group_index: u32,
    bg: &AnyResourceHandle,
    offsets: [Option<u32>; 2],
) {
    match offsets {
        [Some(o0), Some(o1)] => {
            let offs = [o0, o1];
            pass.setBindGroup(group_index, Some(bg), Some(&offs), 2);
        }
        [Some(o0), None] => {
            let offs = [o0];
            pass.setBindGroup(group_index, Some(bg), Some(&offs), 1);
        }
        [None, Some(o1)] => {
            let offs = [o1];
            pass.setBindGroup(group_index, Some(bg), Some(&offs), 1);
        }
        [None, None] => {
            pass.setBindGroup(group_index, Some(bg), None, 0);
        }
    }
}

fn resolve_draw_buffers<'a>(
    uploaded_assets: &'a CompactU64HashMap<u32, UploadedModelAsset>,
    draw: &Scene3dPassDraw<'_>,
    use_gpu_deform: bool,
    dyn_vb_slot: Option<usize>,
    dynamic_vbs: &'a [Option<DynamicVertexSlot>],
    dummy_skin_vb: Option<&'a AnyResourceHandle>,
    procedural_meshes: &'a CompactU64HashMap<u64, UploadedProceduralMesh>,
) -> Option<(
    &'a AnyResourceHandle,
    Option<&'a AnyResourceHandle>,
    &'a AnyResourceHandle,
    u32,
)> {
    match draw.geometry {
        Scene3dGeometryRef::ModelPrimitive {
            asset_id,
            primitive_index,
            ..
        } => {
            let asset = uploaded_assets.get(&asset_id)?;
            let prim = asset.primitives.get(primitive_index)?.as_ref()?;
            if use_gpu_deform && let Some(ref deform) = prim.deform {
                let vb = asset
                    .deform_undeformed_vb(primitive_index)
                    .unwrap_or(&prim.vertex_buffer);
                let skin_vb = deform.skin_vertex_buffer.as_ref().or(dummy_skin_vb);
                return Some((vb, skin_vb, &prim.index_buffer, prim.index_count));
            }
            let vb = if let Some(slot) = dyn_vb_slot
                && let Some(dyn_slot) = dynamic_vbs.get(slot).and_then(|o| o.as_ref())
            {
                &dyn_slot.buffer
            } else {
                &prim.vertex_buffer
            };
            Some((vb, None, &prim.index_buffer, prim.index_count))
        }
        Scene3dGeometryRef::ProceduralMesh { mesh_id, .. } => {
            let mesh = procedural_meshes.get(&mesh_id)?;
            Some((
                &mesh.vertex_buffer,
                None,
                &mesh.index_buffer,
                mesh.index_count,
            ))
        }
    }
}

fn resolve_instance_vb<'a>(
    binding: Option<InstVbBinding>,
    instance_vbs: &'a [Option<(AnyResourceHandle, u32)>],
    cached_instance_vbs: &'a CompactU64HashMap<u64, (AnyResourceHandle, u32, u64)>,
) -> Option<&'a AnyResourceHandle> {
    match binding? {
        InstVbBinding::Dynamic(slot) => instance_vbs
            .get(slot)
            .and_then(|o| o.as_ref())
            .map(|(b, _)| b),
        InstVbBinding::Cached(batch_id) => cached_instance_vbs.get(&batch_id).map(|(b, _, _)| b),
    }
}

fn sanitize_color_channel(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[allow(clippy::too_many_arguments)]
fn build_scene3d_shadow_bind_group(
    ctx: &mut dyn ContextApi,
    layout0: &AnyResourceHandle,
    ubo: &AnyResourceHandle,
    ubo_offset: u32,
    ubo_size: u32,
    base_view: &AnyResourceHandle,
    base_samp: &AnyResourceHandle,
    deform_ubo: Option<(&AnyResourceHandle, u32, u32)>,
    morph_view: Option<&AnyResourceHandle>,
) -> Result<AnyResourceHandle, String> {
    let mut ubos = Vec::with_capacity(2);
    let mut textures = Vec::with_capacity(2);
    let mut samplers = Vec::with_capacity(1);
    if let Some(base) = layout0.bindGroupLayoutBase() {
        for entry in base.entries() {
            match (entry.binding, entry.kind) {
                (0, BindingKind::uniformBuffer) => {
                    ubos.push(UBOEntry {
                        slot: 0,
                        buffer: Some(ubo),
                        offset: ubo_offset,
                        size: ubo_size,
                    });
                }
                (1, BindingKind::sampledTexture) => {
                    textures.push(TexEntry {
                        slot: 1,
                        view: Some(base_view),
                    });
                }
                (2, BindingKind::sampler) => {
                    samplers.push(SampEntry {
                        slot: 2,
                        sampler: Some(base_samp),
                    });
                }
                (13, BindingKind::uniformBuffer) => {
                    if let Some((dbuf, doff, dsz)) = deform_ubo {
                        ubos.push(UBOEntry {
                            slot: 13,
                            buffer: Some(dbuf),
                            offset: doff,
                            size: dsz,
                        });
                    }
                }
                (14, BindingKind::sampledTexture) => {
                    if let Some(mview) = morph_view {
                        textures.push(TexEntry {
                            slot: 14,
                            view: Some(mview),
                        });
                    }
                }
                _ => {}
            }
        }
    } else {
        ubos.push(UBOEntry {
            slot: 0,
            buffer: Some(ubo),
            offset: ubo_offset,
            size: ubo_size,
        });
        textures.push(TexEntry {
            slot: 1,
            view: Some(base_view),
        });
        samplers.push(SampEntry {
            slot: 2,
            sampler: Some(base_samp),
        });
    }
    make_ore_bind_group(
        ctx,
        layout0,
        &ubos,
        &textures,
        &samplers,
        "nux.scene3d.shadow_bg0",
        "scene3d shadow bind group",
    )
}

#[allow(clippy::too_many_arguments)]
fn build_scene3d_group0_bind_group(
    ctx: &mut dyn ContextApi,
    layout0: &AnyResourceHandle,
    ubo: &AnyResourceHandle,
    ubo_offset: u32,
    ubo_size: u32,
    views: [&AnyResourceHandle; 6],
    samplers_in: [&AnyResourceHandle; 6],
    deform_ubo: Option<(&AnyResourceHandle, u32, u32)>,
    morph_view: Option<&AnyResourceHandle>,
) -> Result<AnyResourceHandle, String> {
    let mut ubos = Vec::with_capacity(2);
    let mut textures = Vec::with_capacity(7);
    let mut samplers = Vec::with_capacity(6);
    if let Some(base) = layout0.bindGroupLayoutBase() {
        for entry in base.entries() {
            match (entry.binding, entry.kind) {
                (0, BindingKind::uniformBuffer) => {
                    ubos.push(UBOEntry {
                        slot: 0,
                        buffer: Some(ubo),
                        offset: ubo_offset,
                        size: ubo_size,
                    });
                }
                (1..=6, BindingKind::sampledTexture) => {
                    textures.push(TexEntry {
                        slot: entry.binding,
                        view: Some(views[(entry.binding - 1) as usize]),
                    });
                }
                (7..=12, BindingKind::sampler) => {
                    samplers.push(SampEntry {
                        slot: entry.binding,
                        sampler: Some(samplers_in[(entry.binding - 7) as usize]),
                    });
                }
                (13, BindingKind::uniformBuffer) => {
                    if let Some((dbuf, doff, dsz)) = deform_ubo {
                        ubos.push(UBOEntry {
                            slot: 13,
                            buffer: Some(dbuf),
                            offset: doff,
                            size: dsz,
                        });
                    }
                }
                (14, BindingKind::sampledTexture) => {
                    if let Some(mview) = morph_view {
                        textures.push(TexEntry {
                            slot: 14,
                            view: Some(mview),
                        });
                    }
                }
                _ => {}
            }
        }
    } else {
        ubos.push(UBOEntry {
            slot: 0,
            buffer: Some(ubo),
            offset: ubo_offset,
            size: ubo_size,
        });
        for (i, view) in views.iter().enumerate() {
            textures.push(TexEntry {
                slot: (i + 1) as u32,
                view: Some(view),
            });
        }
        for (i, samp) in samplers_in.iter().enumerate() {
            samplers.push(SampEntry {
                slot: (i + 7) as u32,
                sampler: Some(samp),
            });
        }
    }
    make_ore_bind_group(
        ctx,
        layout0,
        &ubos,
        &textures,
        &samplers,
        "nux.scene3d.bg0",
        "scene3d Group 0 bind group",
    )
}

#[allow(clippy::too_many_arguments)]
fn build_scene3d_group1_bind_group(
    ctx: &mut dyn ContextApi,
    layout1: &AnyResourceHandle,
    ubo: Option<(&AnyResourceHandle, u32, u32)>,
    wrapped_user_views: &[(u8, AnyResourceHandle)],
    fallback_view: &AnyResourceHandle,
    sampler: &AnyResourceHandle,
    label: &str,
    err_ctx: &str,
) -> Result<AnyResourceHandle, String> {
    let mut ubos = Vec::new();
    let mut textures = Vec::new();
    let mut samplers = Vec::new();
    if let Some(base) = layout1.bindGroupLayoutBase() {
        for entry in base.entries() {
            match entry.kind {
                BindingKind::uniformBuffer if entry.binding == 0 => {
                    if let Some((buf, offset, size)) = ubo {
                        ubos.push(UBOEntry {
                            slot: 0,
                            buffer: Some(buf),
                            offset,
                            size,
                        });
                    }
                }
                BindingKind::sampledTexture if (1..=7).contains(&entry.binding) => {
                    let b = entry.binding as u8;
                    let view = wrapped_user_views
                        .iter()
                        .find(|(slot_b, _)| *slot_b == b)
                        .map(|(_, v)| v)
                        .unwrap_or(fallback_view);
                    textures.push(TexEntry {
                        slot: entry.binding,
                        view: Some(view),
                    });
                }
                BindingKind::sampler if (9..=15).contains(&entry.binding) => {
                    samplers.push(SampEntry {
                        slot: entry.binding,
                        sampler: Some(sampler),
                    });
                }
                _ => {}
            }
        }
    }
    make_ore_bind_group(ctx, layout1, &ubos, &textures, &samplers, label, err_ctx)
}

#[inline]
fn mat_ubo_needed_bytes(draw: &Scene3dPassDraw<'_>) -> u64 {
    draw.custom_material.as_ref().map_or(0u64, |m| {
        if m.inputs_ubo.is_empty() && m.interface.ubo_size == 0 {
            0
        } else {
            m.inputs_ubo
                .len()
                .max(m.interface.ubo_size as usize)
                .max(16) as u64
        }
    })
}

fn ubo_slab_chunk_capacity(needed: u32, headroom: &mut u64) -> u32 {
    if needed == 0 {
        return 0;
    }
    let max_bucket = needed.max(SCENE3D_UBO_SLAB_MAX_CHUNK_BYTES);
    let target = needed
        .max(SCENE3D_UBO_SLAB_MIN_CHUNK_BYTES)
        .checked_next_power_of_two()
        .unwrap_or(max_bucket)
        .min(max_bucket);
    let extra_logical = u64::from(target.saturating_sub(needed));
    let extra_budget = ubo_slab_budget_bytes(extra_logical);
    if *headroom >= extra_budget {
        *headroom -= extra_budget;
        target
    } else {
        needed
    }
}

fn dyn_slice_pool_retained_bytes(
    slots: &[Option<DynamicVertexSlot>],
    streams: &[(&[u8], Option<u64>)],
) -> u64 {
    let mut total = 0u64;
    for (i, (s, _)) in streams.iter().enumerate() {
        let needed = s.len() as u64;
        let cap = slots
            .get(i)
            .and_then(|o| o.as_ref())
            .map_or(0u64, |entry| u64::from(entry.capacity));
        total = total.saturating_add(cap.max(needed));
    }
    for slot in slots.iter().skip(streams.len()) {
        if let Some(entry) = slot.as_ref() {
            total = total.saturating_add(u64::from(entry.capacity));
        }
    }
    total
}

fn trim_dyn_sized_pool_tail(
    slots: &mut Vec<Option<DynamicVertexSlot>>,
    active_len: usize,
    excess: &mut u64,
) {
    while slots.len() > active_len && *excess > 0 {
        if let Some(Some(entry)) = slots.pop() {
            *excess = excess.saturating_sub(u64::from(entry.capacity));
        }
    }
}

fn shrink_dyn_slice_pool(
    slots: &mut [Option<DynamicVertexSlot>],
    streams: &[(&[u8], Option<u64>)],
    excess: &mut u64,
) {
    for (slot, (s, _)) in slots.iter_mut().zip(streams.iter()) {
        if *excess == 0 {
            break;
        }
        let needed = s.len() as u64;
        if let Some(entry) = slot.as_ref() {
            let cap_u64 = u64::from(entry.capacity);
            if cap_u64 > needed {
                *slot = None;
                *excess = excess.saturating_sub(cap_u64 - needed);
            }
        }
    }
}

fn ensure_dynamic_vertex_buffer_with_revision(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<DynamicVertexSlot>,
    bytes: &[u8],
    revision: Option<u64>,
    commit_token: Option<&Arc<DeferredFrameCommitToken>>,
    headroom: &mut u64,
    label: &str,
) -> Result<(), String> {
    let byte_len = bytes.len() as u32;
    if let Some(entry) = slot.as_ref()
        && entry.capacity >= byte_len
        && revision.is_some()
        && entry.revision == revision
    {
        return Ok(());
    }
    let prev_had_sufficient_cap = slot.as_ref().is_some_and(|e| e.capacity >= byte_len);
    let prev_alloc_token = slot.as_ref().and_then(|e| e.alloc_commit_token.clone());
    let mut inner = slot.take().map(|e| (e.buffer, e.capacity));
    ensure_dynamic_vertex_buffer_with_headroom(ctx, &mut inner, bytes, headroom, label)?;
    *slot = inner.map(|(buffer, capacity)| DynamicVertexSlot {
        buffer,
        capacity,
        revision,
        alloc_commit_token: if prev_had_sufficient_cap {
            prev_alloc_token
        } else {
            commit_token.cloned()
        },
        update_commit_token: commit_token.cloned(),
    });
    Ok(())
}

fn slice_pool_retained_bytes(slots: &[Option<(AnyResourceHandle, u32)>], streams: &[&[u8]]) -> u64 {
    let mut total = 0u64;
    for (i, s) in streams.iter().enumerate() {
        let needed = s.len() as u64;
        let cap = slots
            .get(i)
            .and_then(|o| o.as_ref())
            .map_or(0u64, |(_, c)| u64::from(*c));
        total = total.saturating_add(cap.max(needed));
    }
    for slot in slots.iter().skip(streams.len()) {
        if let Some((_, c)) = slot.as_ref() {
            total = total.saturating_add(u64::from(*c));
        }
    }
    total
}

fn trim_sized_pool_tail(
    slots: &mut Vec<Option<(AnyResourceHandle, u32)>>,
    active_len: usize,
    excess: &mut u64,
) {
    while slots.len() > active_len && *excess > 0 {
        if let Some(Some((_, cap))) = slots.pop() {
            *excess = excess.saturating_sub(u64::from(cap));
        }
    }
}

fn alloc_capacity_with_headroom(byte_len: u32, headroom: &mut u64) -> u32 {
    let max_cap = u64::from(byte_len)
        .saturating_add(*headroom)
        .min(u64::from(u32::MAX)) as u32;
    let cap = bucketed_buffer_capacity(byte_len, max_cap);
    let extra = u64::from(cap.saturating_sub(byte_len));
    *headroom = headroom.saturating_sub(extra);
    cap
}

fn shrink_slice_pool(
    slots: &mut [Option<(AnyResourceHandle, u32)>],
    streams: &[&[u8]],
    excess: &mut u64,
) {
    for (slot, s) in slots.iter_mut().zip(streams.iter()) {
        if *excess == 0 {
            break;
        }
        let needed = s.len() as u64;
        if let Some((_, cap)) = slot.as_ref() {
            let cap_u64 = u64::from(*cap);
            if cap_u64 > needed {
                *slot = None;
                *excess = excess.saturating_sub(cap_u64 - needed);
            }
        }
    }
}

fn ensure_dynamic_vertex_buffer_with_headroom(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<(AnyResourceHandle, u32)>,
    bytes: &[u8],
    headroom: &mut u64,
    label: &str,
) -> Result<(), String> {
    let byte_len = bytes.len() as u32;
    let is_growth = slot.as_ref().is_some_and(|(_, cap)| *cap < byte_len);
    let max_cap = if is_growth {
        alloc_capacity_with_headroom(byte_len, headroom)
    } else {
        byte_len
    };
    // Release the old buffer before allocating its replacement so peak GPU
    // memory stays within the aggregate Scene3D budget.
    ensure_sized_ore_buffer_with_max_capacity(
        ctx,
        slot,
        BufferUsage::vertex,
        bytes,
        max_cap,
        true,
        label,
        label,
    )
}

fn upload_scene3d_asset(
    ctx: &mut dyn ContextApi,
    asset: &Scene3dAssetUpload<'_>,
    gpu_bytes: u64,
) -> Result<UploadedModelAsset, String> {
    let (primitives, images, textures) = upload_model_asset_slices(
        ctx,
        asset.primitives,
        asset.images,
        asset.textures,
        &[],
        "nux.scene3d.vb",
        "scene3d vertex buffer",
        "nux.scene3d.ib",
        "scene3d index buffer",
    )?;
    Ok(UploadedModelAsset {
        primitives,
        images,
        textures,
        shared_deform_bases: CompactU64HashMap::new(),
        base_gpu_bytes: gpu_bytes,
        gpu_bytes,
    })
}

fn upload_or_update_procedural_mesh(
    ctx: &mut dyn ContextApi,
    cache: &mut CompactU64HashMap<u64, UploadedProceduralMesh>,
    mesh_id: u64,
    revision: u64,
    vertex_bytes: &[u8],
    index_bytes: &[u8],
    index_count: u32,
) -> Result<(), String> {
    let vlen = vertex_bytes.len() as u32;
    let ilen = index_bytes.len() as u32;
    if let Some(existing) = cache.get_mut(&mesh_id)
        && existing.vertex_capacity >= vlen
        && existing.index_capacity >= ilen
    {
        let _ = existing.vertex_buffer.update(vertex_bytes, vlen, 0);
        let _ = existing.index_buffer.update(index_bytes, ilen, 0);
        existing.revision = revision;
        existing.index_count = index_count;
        return Ok(());
    }
    // Drop any undersized previous buffers before allocating replacements so
    // old and new allocations never coexist in GPU memory.
    cache.remove(&mesh_id);
    let vb = make_ore_buffer(
        ctx,
        BufferUsage::vertex,
        vertex_bytes,
        false,
        "nux.scene3d.proc_vb",
        "scene3d procedural vertex buffer",
    )?;
    let ib = make_ore_buffer(
        ctx,
        BufferUsage::index,
        index_bytes,
        false,
        "nux.scene3d.proc_ib",
        "scene3d procedural index buffer",
    )?;
    cache.insert(
        mesh_id,
        UploadedProceduralMesh {
            revision,
            vertex_buffer: vb,
            vertex_capacity: vlen,
            index_buffer: ib,
            index_capacity: ilen,
            index_count,
        },
    );
    Ok(())
}

fn ensure_shadow_targets(
    ctx: &mut dyn ContextApi,
    color_slot: &mut Option<RetainedShadowColorTarget>,
    depth_slot: &mut Option<RetainedDepthTarget>,
) -> Result<(), String> {
    if color_slot.is_none() {
        let (tex, view) = make_render_target_texture_and_view(
            ctx,
            SCENE3D_SHADOW_MAP_SIZE,
            SCENE3D_SHADOW_MAP_SIZE,
            TextureFormat::rgba8unorm,
            1,
            TextureAspect::all,
            false,
            "nux.scene3d.shadow_color",
            "scene3d shadow color texture",
            "scene3d shadow color view",
        )?;
        *color_slot = Some(RetainedShadowColorTarget {
            _texture: tex,
            view,
        });
    }
    ensure_depth_target(
        ctx,
        depth_slot,
        SCENE3D_SHADOW_MAP_SIZE,
        SCENE3D_SHADOW_MAP_SIZE,
    )
}

/// Decodes the built-in `scene3d_pbr.rstb` artifact. Native Metal/Vulkan
/// provenance is granted ONLY when `rstb_bytes` matches `BUILTIN_SCENE3D_PBR_SHA256`.
pub fn decode_builtin_scene3d_pbr_artifact(
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
) -> Result<GpuCanvasShaderArtifact, String> {
    decode_builtin_verified_artifact(
        SCENE3D_PBR_SHADER_ASSET_ID,
        rstb_bytes,
        &[
            BUILTIN_SCENE3D_PBR_SHA256,
            BUILTIN_SCENE3D_PBR_APPLE_METAL_SHA256,
            BUILTIN_SCENE3D_PBR_ANDROID_VULKAN_SHA256,
        ],
        profile,
    )
}

/// Decodes the built-in `scene3d_shadow.rstb` artifact. Native Metal/Vulkan
/// provenance is granted ONLY when `rstb_bytes` matches `BUILTIN_SCENE3D_SHADOW_SHA256`
/// or a pinned platform slice digest.
pub fn decode_builtin_scene3d_shadow_artifact(
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
) -> Result<GpuCanvasShaderArtifact, String> {
    decode_builtin_verified_artifact(
        SCENE3D_SHADOW_SHADER_ASSET_ID,
        rstb_bytes,
        &[
            BUILTIN_SCENE3D_SHADOW_SHA256,
            BUILTIN_SCENE3D_SHADOW_APPLE_METAL_SHA256,
            BUILTIN_SCENE3D_SHADOW_ANDROID_VULKAN_SHA256,
        ],
        profile,
    )
}

fn pick_shader_entry(
    shader: &ExactGpuCanvasShaderOccurrence,
    stage: GpuCanvasShaderStage,
    canonical: &str,
    allow_fallback: bool,
) -> Result<Option<(AnyResourceHandle, String)>, String> {
    let entry = shader
        .entries()
        .iter()
        .find(|e| e.stage == stage && e.logical_entry_point == canonical)
        .or_else(|| {
            if allow_fallback {
                shader.entries().iter().find(|e| e.stage == stage)
            } else {
                None
            }
        });
    let Some(entry) = entry else {
        return Ok(None);
    };
    let sel = GpuCanvasShaderEntrySelection {
        logical_entry_point: entry.logical_entry_point.clone(),
        physical_entry_point: entry.physical_entry_point.clone(),
    };
    let (module, resolved) = shader
        .module_for(stage, Some(&sel))
        .map_err(|e| format!("scene3d entry lookup failed ({canonical}): {e}"))?;
    Ok(Some((
        module.clone(),
        resolved.physical_entry_point.clone(),
    )))
}

pub(crate) fn instance_vertex_attributes() -> [VertexAttribute; 5] {
    [
        VertexAttribute {
            offset: 0,
            shaderSlot: 5,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 16,
            shaderSlot: 6,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 32,
            shaderSlot: 7,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 48,
            shaderSlot: 8,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 64,
            shaderSlot: 9,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
    ]
}

pub(crate) fn skin_vertex_attributes() -> [VertexAttribute; 2] {
    [
        VertexAttribute {
            offset: 0,
            shaderSlot: 5,
            format: VertexFormat::uint16x4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 8,
            shaderSlot: 6,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
    ]
}

#[allow(clippy::too_many_arguments)]
fn build_color_variant_set(
    ctx: &mut dyn ContextApi,
    vs_mod: &AnyResourceHandle,
    vs_entry: &str,
    fs_mod: &AnyResourceHandle,
    fs_entry: &str,
    format: TextureFormat,
    sample_count: u32,
    vertex_mode: Scene3dVertexMode,
    label: &str,
) -> Result<PipelineVariantSet, String> {
    let binding_map = bindingMapForEntries(
        vs_mod.shaderModuleBase(),
        Some(vs_entry),
        fs_mod.shaderModuleBase(),
        Some(fs_entry),
    );
    let group0_layout = makeBindGroupLayoutFromBindingMap(
        ctx,
        &binding_map,
        0,
        SCENE3D_GROUP0_DYNAMIC_UBO_BINDINGS,
        vs_mod.shaderModuleBase(),
        fs_mod.shaderModuleBase(),
        Some(vs_entry),
        Some(fs_entry),
    )
    .ok_or_else(|| format!("{label} missing Group 0 bind group layout"))?;

    let group1_layout = makeBindGroupLayoutFromBindingMap(
        ctx,
        &binding_map,
        1,
        SCENE3D_GROUP1_DYNAMIC_UBO_BINDINGS,
        vs_mod.shaderModuleBase(),
        fs_mod.shaderModuleBase(),
        Some(vs_entry),
        Some(fs_entry),
    );

    Ok(PipelineVariantSet {
        group0_layout,
        group1_layout,
        vs_mod: vs_mod.clone(),
        vs_entry: vs_entry.to_owned(),
        fs_mod: fs_mod.clone(),
        fs_entry: fs_entry.to_owned(),
        format,
        sample_count: sample_count.max(1),
        vertex_mode,
        label: label.to_owned(),
        variants: std::array::from_fn(|_| None),
    })
}

#[allow(clippy::too_many_arguments)]
fn build_single_color_pipeline(
    ctx: &mut dyn ContextApi,
    vs_mod: &AnyResourceHandle,
    vs_entry: &str,
    fs_mod: &AnyResourceHandle,
    fs_entry: &str,
    group0_layout: &AnyResourceHandle,
    group1_layout: Option<&AnyResourceHandle>,
    format: TextureFormat,
    sample_count: u32,
    vertex_mode: Scene3dVertexMode,
    label: &str,
    blend_mode: Scene3dBlendMode,
    double_sided: bool,
    winding: FaceWinding,
) -> Result<AnyResourceHandle, String> {
    let layout_refs_1 = [Some(group0_layout)];
    let layout_refs_2 = [Some(group0_layout), group1_layout];
    let (layout_slice, layout_count): (&[Option<&AnyResourceHandle>], u32) =
        if group1_layout.is_some() {
            (&layout_refs_2, 2)
        } else {
            (&layout_refs_1, 1)
        };

    let v_attrs = pbr_vertex_attributes();
    let i_attrs = instance_vertex_attributes();
    let s_attrs = skin_vertex_attributes();
    let buffers_single = [VertexBufferLayout {
        stride: SCENE3D_VERTEX_STRIDE,
        stepMode: VertexStepMode::vertex,
        attributes: Some(&v_attrs),
        attributeCount: v_attrs.len() as u32,
    }];
    let buffers_inst = [
        VertexBufferLayout {
            stride: SCENE3D_VERTEX_STRIDE,
            stepMode: VertexStepMode::vertex,
            attributes: Some(&v_attrs),
            attributeCount: v_attrs.len() as u32,
        },
        VertexBufferLayout {
            stride: SCENE3D_INSTANCE_STRIDE,
            stepMode: VertexStepMode::instance,
            attributes: Some(&i_attrs),
            attributeCount: i_attrs.len() as u32,
        },
    ];
    let buffers_deform = [
        VertexBufferLayout {
            stride: SCENE3D_VERTEX_STRIDE,
            stepMode: VertexStepMode::vertex,
            attributes: Some(&v_attrs),
            attributeCount: v_attrs.len() as u32,
        },
        VertexBufferLayout {
            stride: SCENE3D_SKIN_STRIDE,
            stepMode: VertexStepMode::vertex,
            attributes: Some(&s_attrs),
            attributeCount: s_attrs.len() as u32,
        },
    ];
    let (vb_slice, vb_count): (&[VertexBufferLayout<'_>], u32) = match vertex_mode {
        Scene3dVertexMode::Single => (&buffers_single, 1),
        Scene3dVertexMode::Instanced => (&buffers_inst, 2),
        Scene3dVertexMode::Deformed => (&buffers_deform, 2),
    };

    let transparent = blend_mode.is_transparent();
    let mut desc = PipelineDesc {
        vertexModule: Some(vs_mod),
        vertexEntryPoint: Some(vs_entry),
        fragmentModule: Some(fs_mod),
        fragmentEntryPoint: Some(fs_entry),
        vertexBuffers: Some(vb_slice),
        vertexBufferCount: vb_count,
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
            depthWriteEnabled: !transparent,
            ..DepthStencilState::default()
        },
        sampleCount: sample_count.max(1),
        bindGroupLayouts: Some(layout_slice),
        bindGroupLayoutCount: layout_count,
        label: Some(label),
        ..PipelineDesc::default()
    };
    desc.colorTargets[0] = ColorTargetState {
        format,
        blendEnabled: transparent,
        blend: scene3d_blend_state(blend_mode),
        writeMask: ColorWriteMask::all,
    };
    let mut error = String::new();
    ctx.makePipeline(&desc, Some(&mut error))
        .ok_or_else(|| format!("{label} pipeline failed: {error}"))
}

fn compile_scene3d_color_shader(
    ore: &OreContextHandle,
    artifact: &GpuCanvasShaderArtifact,
    profile: GpuCanvasShaderProfile,
    format: TextureFormat,
    sample_count: u32,
    label: &str,
) -> Result<CompiledScene3dPipelines, String> {
    let shader = {
        let mut ctx = ore.borrow_mut();
        ExactGpuCanvasShaderOccurrence::compile(&mut *ctx, profile, artifact, Rc::new(()))
            .map_err(|e| format!("{label} shader compile failed: {e}"))?
    };

    let (vs_mod, vs_entry) =
        pick_shader_entry(&shader, GpuCanvasShaderStage::Vertex, "vs_main", true)?
            .ok_or_else(|| format!("{label} missing vs_main vertex entry"))?;
    let (fs_mod, fs_entry) =
        pick_shader_entry(&shader, GpuCanvasShaderStage::Fragment, "fs_main", true)?
            .ok_or_else(|| format!("{label} missing fs_main fragment entry"))?;
    let vs_inst = pick_shader_entry(
        &shader,
        GpuCanvasShaderStage::Vertex,
        "vs_main_instanced",
        false,
    )?;
    let vs_deform = pick_shader_entry(
        &shader,
        GpuCanvasShaderStage::Vertex,
        "vs_main_deformed",
        false,
    )?;

    let mut ctx = ore.borrow_mut();
    let non_instanced = build_color_variant_set(
        &mut *ctx,
        &vs_mod,
        &vs_entry,
        &fs_mod,
        &fs_entry,
        format,
        sample_count,
        Scene3dVertexMode::Single,
        label,
    )?;
    let instanced = if let Some((vs_im, vs_ie)) = vs_inst {
        Some(build_color_variant_set(
            &mut *ctx,
            &vs_im,
            &vs_ie,
            &fs_mod,
            &fs_entry,
            format,
            sample_count,
            Scene3dVertexMode::Instanced,
            label,
        )?)
    } else {
        None
    };
    let deformed = if let Some((vs_dm, vs_de)) = vs_deform {
        Some(build_color_variant_set(
            &mut *ctx,
            &vs_dm,
            &vs_de,
            &fs_mod,
            &fs_entry,
            format,
            sample_count,
            Scene3dVertexMode::Deformed,
            label,
        )?)
    } else {
        None
    };

    Ok(CompiledScene3dPipelines {
        _shader: shader,
        non_instanced,
        instanced,
        deformed,
    })
}

fn compile_scene3d_pbr_pipelines(
    ore: &OreContextHandle,
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
    format: TextureFormat,
    sample_count: u32,
) -> Result<CompiledScene3dPipelines, String> {
    let artifact = decode_builtin_scene3d_pbr_artifact(rstb_bytes, profile)?;
    compile_scene3d_color_shader(ore, &artifact, profile, format, sample_count, SCENE3D_LABEL)
}

#[allow(clippy::too_many_arguments)]
fn compile_custom_material_pipelines(
    ore: &OreContextHandle,
    asset_id: u32,
    artifact_bytes: &[u8],
    provenance: Option<GpuCanvasShaderProvenance>,
    profile: GpuCanvasShaderProfile,
    format: TextureFormat,
    sample_count: u32,
    required_variants: &[CustomMaterialVariantSpec],
) -> Result<CompiledScene3dPipelines, String> {
    let artifact = decode_hook_artifact(asset_id, artifact_bytes, provenance, profile)?;
    let mut compiled = compile_scene3d_color_shader(
        ore,
        &artifact,
        profile,
        format,
        sample_count,
        "nuxie.scene3d.material",
    )?;
    // Compile the shader module once and validate ONLY the exact variants
    // required by live materials (typically 1 PSO per material instead of all
    // 16 permutations). Any additional `(blend_mode, double_sided, mirrored)`
    // variant encountered later is validated before packet execution or lazily
    // on demand inside `execute_pass`, with automatic PBR fallback on failure.
    let mut ctx = ore.borrow_mut();
    for &v in required_variants {
        if v.deformed {
            if let Some(def) = compiled.deformed.as_mut()
                && def
                    .ensure_variant(&mut *ctx, v.blend_mode, v.double_sided, v.mirrored)
                    .is_err()
            {
                compiled.deformed = None;
            }
        } else if v.instanced {
            if let Some(inst) = compiled.instanced.as_mut()
                && inst
                    .ensure_variant(&mut *ctx, v.blend_mode, v.double_sided, v.mirrored)
                    .is_err()
            {
                compiled.instanced = None;
            }
        } else {
            compiled
                .non_instanced
                .ensure_variant(&mut *ctx, v.blend_mode, v.double_sided, v.mirrored)?;
        }
    }
    Ok(compiled)
}

fn build_shadow_variant_set(
    ctx: &mut dyn ContextApi,
    vs_mod: &AnyResourceHandle,
    vs_entry: &str,
    fs_mod: &AnyResourceHandle,
    fs_entry: &str,
    vertex_mode: Scene3dVertexMode,
) -> Result<ShadowVariantSet, String> {
    let binding_map = bindingMapForEntries(
        vs_mod.shaderModuleBase(),
        Some(vs_entry),
        fs_mod.shaderModuleBase(),
        Some(fs_entry),
    );
    let group0_layout = makeBindGroupLayoutFromBindingMap(
        ctx,
        &binding_map,
        0,
        SCENE3D_GROUP0_DYNAMIC_UBO_BINDINGS,
        vs_mod.shaderModuleBase(),
        fs_mod.shaderModuleBase(),
        Some(vs_entry),
        Some(fs_entry),
    )
    .ok_or_else(|| "scene3d shadow shader missing Group 0 bind group layout".to_owned())?;

    Ok(ShadowVariantSet {
        group0_layout,
        vs_mod: vs_mod.clone(),
        vs_entry: vs_entry.to_owned(),
        fs_mod: fs_mod.clone(),
        fs_entry: fs_entry.to_owned(),
        vertex_mode,
        variants: std::array::from_fn(|_| None),
    })
}

#[allow(clippy::too_many_arguments)]
fn build_single_shadow_pipeline(
    ctx: &mut dyn ContextApi,
    vs_mod: &AnyResourceHandle,
    vs_entry: &str,
    fs_mod: &AnyResourceHandle,
    fs_entry: &str,
    group0_layout: &AnyResourceHandle,
    vertex_mode: Scene3dVertexMode,
    double_sided: bool,
    winding: FaceWinding,
) -> Result<AnyResourceHandle, String> {
    let layout_refs = [Some(group0_layout)];

    let pos_attr = [
        VertexAttribute {
            offset: 0,
            shaderSlot: 0,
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
    let inst_attrs = [
        VertexAttribute {
            offset: 0,
            shaderSlot: 5,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 16,
            shaderSlot: 6,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 32,
            shaderSlot: 7,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 48,
            shaderSlot: 8,
            format: VertexFormat::float4,
            pad: [0; 3],
        },
    ];
    let s_attrs = skin_vertex_attributes();
    let buffers_single = [VertexBufferLayout {
        stride: SCENE3D_VERTEX_STRIDE,
        stepMode: VertexStepMode::vertex,
        attributes: Some(&pos_attr),
        attributeCount: pos_attr.len() as u32,
    }];
    let buffers_inst = [
        VertexBufferLayout {
            stride: SCENE3D_VERTEX_STRIDE,
            stepMode: VertexStepMode::vertex,
            attributes: Some(&pos_attr),
            attributeCount: pos_attr.len() as u32,
        },
        VertexBufferLayout {
            stride: SCENE3D_INSTANCE_STRIDE,
            stepMode: VertexStepMode::instance,
            attributes: Some(&inst_attrs),
            attributeCount: inst_attrs.len() as u32,
        },
    ];
    let buffers_deform = [
        VertexBufferLayout {
            stride: SCENE3D_VERTEX_STRIDE,
            stepMode: VertexStepMode::vertex,
            attributes: Some(&pos_attr),
            attributeCount: pos_attr.len() as u32,
        },
        VertexBufferLayout {
            stride: SCENE3D_SKIN_STRIDE,
            stepMode: VertexStepMode::vertex,
            attributes: Some(&s_attrs),
            attributeCount: s_attrs.len() as u32,
        },
    ];
    let (vb_slice, vb_count): (&[VertexBufferLayout<'_>], u32) = match vertex_mode {
        Scene3dVertexMode::Single => (&buffers_single, 1),
        Scene3dVertexMode::Instanced => (&buffers_inst, 2),
        Scene3dVertexMode::Deformed => (&buffers_deform, 2),
    };

    let mut desc = PipelineDesc {
        vertexModule: Some(vs_mod),
        vertexEntryPoint: Some(vs_entry),
        fragmentModule: Some(fs_mod),
        fragmentEntryPoint: Some(fs_entry),
        vertexBuffers: Some(vb_slice),
        vertexBufferCount: vb_count,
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
            depthWriteEnabled: true,
            ..DepthStencilState::default()
        },
        sampleCount: 1,
        bindGroupLayouts: Some(&layout_refs),
        bindGroupLayoutCount: layout_refs.len() as u32,
        label: Some(SCENE3D_SHADOW_LABEL),
        ..PipelineDesc::default()
    };
    desc.colorTargets[0] = ColorTargetState {
        format: TextureFormat::rgba8unorm,
        blendEnabled: false,
        blend: BlendState::default(),
        writeMask: ColorWriteMask::all,
    };
    let mut error = String::new();
    ctx.makePipeline(&desc, Some(&mut error))
        .ok_or_else(|| format!("scene3d shadow pipeline failed: {error}"))
}

fn compile_scene3d_shadow_pipelines(
    ore: &OreContextHandle,
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
) -> Result<CompiledShadowPipelines, String> {
    let artifact = decode_builtin_scene3d_shadow_artifact(rstb_bytes, profile)?;
    let shader = {
        let mut ctx = ore.borrow_mut();
        ExactGpuCanvasShaderOccurrence::compile(&mut *ctx, profile, &artifact, Rc::new(()))
            .map_err(|e| format!("scene3d shadow shader compile failed: {e}"))?
    };

    let (vs_mod, vs_entry) =
        pick_shader_entry(&shader, GpuCanvasShaderStage::Vertex, "vs_main", true)?
            .ok_or_else(|| "scene3d shadow shader missing vs_main".to_owned())?;
    let (fs_mod, fs_entry) =
        pick_shader_entry(&shader, GpuCanvasShaderStage::Fragment, "fs_main", true)?
            .ok_or_else(|| "scene3d shadow shader missing fs_main".to_owned())?;
    let vs_inst = pick_shader_entry(
        &shader,
        GpuCanvasShaderStage::Vertex,
        "vs_main_instanced",
        false,
    )?;
    let vs_deform = pick_shader_entry(
        &shader,
        GpuCanvasShaderStage::Vertex,
        "vs_main_deformed",
        false,
    )?;

    let mut ctx = ore.borrow_mut();
    let non_instanced = build_shadow_variant_set(
        &mut *ctx,
        &vs_mod,
        &vs_entry,
        &fs_mod,
        &fs_entry,
        Scene3dVertexMode::Single,
    )?;
    let instanced = if let Some((vs_im, vs_ie)) = vs_inst {
        Some(build_shadow_variant_set(
            &mut *ctx,
            &vs_im,
            &vs_ie,
            &fs_mod,
            &fs_entry,
            Scene3dVertexMode::Instanced,
        )?)
    } else {
        None
    };
    let deformed = if let Some((vs_dm, vs_de)) = vs_deform {
        Some(build_shadow_variant_set(
            &mut *ctx,
            &vs_dm,
            &vs_de,
            &fs_mod,
            &fs_entry,
            Scene3dVertexMode::Deformed,
        )?)
    } else {
        None
    };

    Ok(CompiledShadowPipelines {
        _shader: shader,
        non_instanced,
        instanced,
        deformed,
    })
}

/// Orders `<scene3d>` draws:
/// 1. Opaque / masked draws first, sorted **front-to-back** (ascending `sort_depth`)
///    for Early-Z rejection.
/// 2. Alpha-blended draws second, sorted **back-to-front** (descending `sort_depth`)
///    for accurate painter's blending.
pub fn sort_scene3d_draw_indices(draws: &[Scene3dPassDraw<'_>]) -> Vec<usize> {
    let mut ordered: Vec<usize> = (0..draws.len()).collect();
    crate::compact_sort::sort_by(&mut ordered, |&a, &b| {
        let da = &draws[a];
        let db = &draws[b];
        let ta = da.blend_mode.is_transparent();
        let tb = db.blend_mode.is_transparent();
        match ta.cmp(&tb) {
            Ordering::Equal if ta => db.sort_depth.total_cmp(&da.sort_depth),
            Ordering::Equal => da.sort_depth.total_cmp(&db.sort_depth),
            other => other,
        }
    });
    ordered
}

fn dedup_scene3d_dynamic_vertex_slots<'a>(
    draws: &[Scene3dPassDraw<'a>],
    ordered_indices: &[usize],
) -> (Vec<(&'a [u8], Option<u64>)>, Vec<Option<usize>>) {
    let mut interner = SliceSlotInterner::new();
    let mut revisions: Vec<Option<u64>> = Vec::new();
    let mut draw_slots: Vec<Option<usize>> = Vec::with_capacity(ordered_indices.len());
    for &draw_idx in ordered_indices {
        let slot = match draws[draw_idx].geometry {
            Scene3dGeometryRef::ModelPrimitive {
                dynamic_vertex_bytes: Some(bytes),
                dynamic_vertex_revision,
                ..
            } if !bytes.is_empty() => {
                let s = interner.intern(bytes);
                if s == revisions.len() {
                    revisions.push(dynamic_vertex_revision);
                } else if revisions[s] != dynamic_vertex_revision {
                    revisions[s] = None;
                }
                Some(s)
            }
            _ => None,
        };
        draw_slots.push(slot);
    }
    let unique = interner
        .into_unique()
        .into_iter()
        .zip(revisions)
        .collect();
    (unique, draw_slots)
}

fn dedup_scene3d_deform_ubo_slots<'a>(
    draws: &[Scene3dPassDraw<'a>],
    ordered_indices: &[usize],
) -> (Vec<&'a [u8; SCENE3D_DEFORM_UBO_BYTE_SIZE]>, Vec<Option<usize>>) {
    let mut interner = SliceSlotInterner::new();
    let mut unique: Vec<&'a [u8; SCENE3D_DEFORM_UBO_BYTE_SIZE]> = Vec::new();
    let mut draw_slots: Vec<Option<usize>> = Vec::with_capacity(ordered_indices.len());
    for &draw_idx in ordered_indices {
        let slot = match draws[draw_idx].geometry {
            Scene3dGeometryRef::ModelPrimitive {
                deform_ubo_bytes: Some(ubo),
                ..
            } => {
                let s = interner.intern(ubo.as_slice());
                if s == unique.len() {
                    unique.push(ubo);
                }
                Some(s)
            }
            _ => None,
        };
        draw_slots.push(slot);
    }
    (unique, draw_slots)
}

#[derive(Clone, Copy)]
enum InstVbBinding {
    Dynamic(usize),
    Cached(u64),
}

fn dedup_scene3d_instance_slots<'a>(
    draws: &[Scene3dPassDraw<'a>],
    ordered_indices: &[usize],
) -> (
    Vec<&'a [u8]>,
    CompactU64HashMap<u64, (u64, &'a [u8])>,
    Vec<Option<InstVbBinding>>,
) {
    let mut interner = SliceSlotInterner::new();
    let mut unique_cached: CompactU64HashMap<u64, (u64, &'a [u8])> = CompactU64HashMap::new();
    let mut draw_slots: Vec<Option<InstVbBinding>> = Vec::with_capacity(ordered_indices.len());
    for &draw_idx in ordered_indices {
        let draw = &draws[draw_idx];
        let slot = if let Some(bytes) = draw.instance_bytes
            && effective_draw_instance_count(draw) > 0
        {
            if let Some((batch_id, rev)) = draw.instance_cache_key {
                let matches_cached = match unique_cached.get(&batch_id) {
                    Some(&(existing_rev, existing_bytes)) => {
                        existing_rev == rev
                            && existing_bytes.as_ptr() == bytes.as_ptr()
                            && existing_bytes.len() == bytes.len()
                    }
                    None => {
                        unique_cached.insert(batch_id, (rev, bytes));
                        true
                    }
                };
                if matches_cached {
                    Some(InstVbBinding::Cached(batch_id))
                } else {
                    Some(InstVbBinding::Dynamic(interner.intern(bytes)))
                }
            } else {
                Some(InstVbBinding::Dynamic(interner.intern(bytes)))
            }
        } else {
            None
        };
        draw_slots.push(slot);
    }
    (interner.into_unique(), unique_cached, draw_slots)
}

#[cfg(test)]
mod tests {
    use super::*;
    use sha2::{Digest, Sha256};

    fn make_enveloped_slice(
        full: &[u8],
        target: crate::shader_asset::RstbTargetProfile,
    ) -> Vec<u8> {
        let mut out = vec![0u8];
        out.extend_from_slice(&crate::shader_asset::slice_rstb(&full[1..], target).unwrap());
        out
    }

    #[test]
    fn embedded_scene3d_pbr_rstb_decodes_on_all_four_profiles() {
        for profile in [
            GpuCanvasShaderProfile::WebGpu,
            GpuCanvasShaderProfile::WebGl2,
            GpuCanvasShaderProfile::TrustedAppleMetal,
            GpuCanvasShaderProfile::TrustedVulkanSpirV,
        ] {
            let decoded =
                decode_builtin_scene3d_pbr_artifact(nux_model3d::RAW_SCENE3D_PBR_RSTB, profile);
            assert!(
                decoded.is_ok(),
                "full scene3d_pbr.rstb failed to decode on {profile:?}: {:?}",
                decoded.err()
            );
            let art = decoded.unwrap();
            assert!(
                art.entries()
                    .iter()
                    .any(|e| e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main"),
                "scene3d_pbr.rstb missing vs_main on {profile:?}"
            );
            assert!(
                art.entries()
                    .iter()
                    .any(|e| e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_instanced"),
                "scene3d_pbr.rstb missing vs_main_instanced on {profile:?}"
            );
            assert!(
                art.entries()
                    .iter()
                    .any(|e| e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_deformed"),
                "scene3d_pbr.rstb missing vs_main_deformed on {profile:?}"
            );
            assert!(
                art.entries()
                    .iter()
                    .any(|e| e.stage == GpuCanvasShaderStage::Fragment
                        && e.logical_entry_point == "fs_main"),
                "scene3d_pbr.rstb missing fs_main on {profile:?}"
            );
        }
    }

    #[test]
    fn embedded_scene3d_shadow_rstb_decodes_on_all_four_profiles() {
        for profile in [
            GpuCanvasShaderProfile::WebGpu,
            GpuCanvasShaderProfile::WebGl2,
            GpuCanvasShaderProfile::TrustedAppleMetal,
            GpuCanvasShaderProfile::TrustedVulkanSpirV,
        ] {
            let decoded = decode_builtin_scene3d_shadow_artifact(
                nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                profile,
            );
            assert!(
                decoded.is_ok(),
                "full scene3d_shadow.rstb failed to decode on {profile:?}: {:?}",
                decoded.err()
            );
            let art = decoded.unwrap();
            assert!(
                art.entries()
                    .iter()
                    .any(|e| e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_instanced"),
                "scene3d_shadow.rstb missing vs_main_instanced on {profile:?}"
            );
            assert!(
                art.entries()
                    .iter()
                    .any(|e| e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_deformed"),
                "scene3d_shadow.rstb missing vs_main_deformed on {profile:?}"
            );
        }
    }

    #[test]
    fn embedded_scene3d_builtins_match_target_slice_and_decode() {
        let (expected_pbr, expected_shadow, expected_profiles): (
            Vec<u8>,
            Vec<u8>,
            &[GpuCanvasShaderProfile],
        ) = match nux_model3d::EMBEDDED_SHADER_PROFILE {
            "all" => (
                nux_model3d::RAW_SCENE3D_PBR_RSTB.to_vec(),
                nux_model3d::RAW_SCENE3D_SHADOW_RSTB.to_vec(),
                &[
                    GpuCanvasShaderProfile::WebGpu,
                    GpuCanvasShaderProfile::WebGl2,
                    GpuCanvasShaderProfile::TrustedAppleMetal,
                    GpuCanvasShaderProfile::TrustedVulkanSpirV,
                ],
            ),
            "web" => (
                make_enveloped_slice(
                    nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    crate::shader_asset::RstbTargetProfile::Web,
                ),
                make_enveloped_slice(
                    nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                    crate::shader_asset::RstbTargetProfile::Web,
                ),
                &[
                    GpuCanvasShaderProfile::WebGpu,
                    GpuCanvasShaderProfile::WebGl2,
                ],
            ),
            "web_wgsl" => (
                crate::rstb_slice::slice_enveloped_rstb(
                    nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    crate::rstb_slice::TargetProfile::WebWgsl,
                    "scene3d_pbr.rstb",
                ),
                crate::rstb_slice::slice_enveloped_rstb(
                    nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                    crate::rstb_slice::TargetProfile::WebWgsl,
                    "scene3d_shadow.rstb",
                ),
                &[GpuCanvasShaderProfile::WebGpu],
            ),
            "web_glsl" => (
                crate::rstb_slice::slice_enveloped_rstb(
                    nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    crate::rstb_slice::TargetProfile::WebGlsl,
                    "scene3d_pbr.rstb",
                ),
                crate::rstb_slice::slice_enveloped_rstb(
                    nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                    crate::rstb_slice::TargetProfile::WebGlsl,
                    "scene3d_shadow.rstb",
                ),
                &[GpuCanvasShaderProfile::WebGl2],
            ),
            "apple_metal" => (
                make_enveloped_slice(
                    nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    crate::shader_asset::RstbTargetProfile::AppleMetal,
                ),
                make_enveloped_slice(
                    nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                    crate::shader_asset::RstbTargetProfile::AppleMetal,
                ),
                &[GpuCanvasShaderProfile::TrustedAppleMetal],
            ),
            "android_vulkan" => (
                make_enveloped_slice(
                    nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    crate::shader_asset::RstbTargetProfile::AndroidVulkan,
                ),
                make_enveloped_slice(
                    nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                    crate::shader_asset::RstbTargetProfile::AndroidVulkan,
                ),
                &[GpuCanvasShaderProfile::TrustedVulkanSpirV],
            ),
            other => panic!("unexpected EMBEDDED_SHADER_PROFILE {other}"),
        };
        let embedded_pbr = nux_model3d::scene3d_pbr_shader_rstb();
        let embedded_shadow = nux_model3d::scene3d_shadow_shader_rstb();
        assert_eq!(embedded_pbr, expected_pbr.as_slice());
        assert_eq!(embedded_shadow, expected_shadow.as_slice());
        for &profile in expected_profiles {
            let pbr_art = decode_builtin_scene3d_pbr_artifact(embedded_pbr, profile)
                .unwrap_or_else(|e| panic!("embedded scene3d_pbr failed on {profile:?}: {e}"));
            assert!(
                pbr_art
                    .entries()
                    .iter()
                    .any(|e| e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_instanced")
            );
            let shadow_art = decode_builtin_scene3d_shadow_artifact(embedded_shadow, profile)
                .unwrap_or_else(|e| panic!("embedded scene3d_shadow failed on {profile:?}: {e}"));
            assert!(
                shadow_art
                    .entries()
                    .iter()
                    .any(|e| e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_instanced")
            );
        }
    }

    #[test]
    fn target_sliced_scene3d_builtins_preserve_provenance_and_decode() {
        let pbr = nux_model3d::RAW_SCENE3D_PBR_RSTB;
        let pbr_web = make_enveloped_slice(pbr, crate::shader_asset::RstbTargetProfile::Web);
        assert!(
            decode_builtin_scene3d_pbr_artifact(&pbr_web, GpuCanvasShaderProfile::WebGpu).is_ok()
        );
        assert!(
            decode_builtin_scene3d_pbr_artifact(&pbr_web, GpuCanvasShaderProfile::WebGl2).is_ok()
        );
        let pbr_wgsl = crate::rstb_slice::slice_enveloped_rstb(
            pbr,
            crate::rstb_slice::TargetProfile::WebWgsl,
            "scene3d_pbr.rstb",
        );
        assert!(
            decode_builtin_scene3d_pbr_artifact(&pbr_wgsl, GpuCanvasShaderProfile::WebGpu).is_ok()
        );
        assert!(
            decode_builtin_scene3d_pbr_artifact(&pbr_wgsl, GpuCanvasShaderProfile::WebGl2).is_err()
        );
        let pbr_glsl = crate::rstb_slice::slice_enveloped_rstb(
            pbr,
            crate::rstb_slice::TargetProfile::WebGlsl,
            "scene3d_pbr.rstb",
        );
        assert!(
            decode_builtin_scene3d_pbr_artifact(&pbr_glsl, GpuCanvasShaderProfile::WebGl2).is_ok()
        );
        assert!(
            decode_builtin_scene3d_pbr_artifact(&pbr_glsl, GpuCanvasShaderProfile::WebGpu).is_err()
        );
        let pbr_apple =
            make_enveloped_slice(pbr, crate::shader_asset::RstbTargetProfile::AppleMetal);
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&pbr_apple)),
            BUILTIN_SCENE3D_PBR_APPLE_METAL_SHA256
        );
        assert!(
            decode_builtin_scene3d_pbr_artifact(
                &pbr_apple,
                GpuCanvasShaderProfile::TrustedAppleMetal
            )
            .is_ok()
        );
        let pbr_android =
            make_enveloped_slice(pbr, crate::shader_asset::RstbTargetProfile::AndroidVulkan);
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&pbr_android)),
            BUILTIN_SCENE3D_PBR_ANDROID_VULKAN_SHA256
        );
        assert!(
            decode_builtin_scene3d_pbr_artifact(
                &pbr_android,
                GpuCanvasShaderProfile::TrustedVulkanSpirV
            )
            .is_ok()
        );

        let shadow = nux_model3d::RAW_SCENE3D_SHADOW_RSTB;
        let shadow_web = make_enveloped_slice(shadow, crate::shader_asset::RstbTargetProfile::Web);
        assert!(
            decode_builtin_scene3d_shadow_artifact(&shadow_web, GpuCanvasShaderProfile::WebGpu)
                .is_ok()
        );
        assert!(
            decode_builtin_scene3d_shadow_artifact(&shadow_web, GpuCanvasShaderProfile::WebGl2)
                .is_ok()
        );
        let shadow_wgsl = crate::rstb_slice::slice_enveloped_rstb(
            shadow,
            crate::rstb_slice::TargetProfile::WebWgsl,
            "scene3d_shadow.rstb",
        );
        assert!(
            decode_builtin_scene3d_shadow_artifact(&shadow_wgsl, GpuCanvasShaderProfile::WebGpu)
                .is_ok()
        );
        assert!(
            decode_builtin_scene3d_shadow_artifact(&shadow_wgsl, GpuCanvasShaderProfile::WebGl2)
                .is_err()
        );
        let shadow_glsl = crate::rstb_slice::slice_enveloped_rstb(
            shadow,
            crate::rstb_slice::TargetProfile::WebGlsl,
            "scene3d_shadow.rstb",
        );
        assert!(
            decode_builtin_scene3d_shadow_artifact(&shadow_glsl, GpuCanvasShaderProfile::WebGl2)
                .is_ok()
        );
        assert!(
            decode_builtin_scene3d_shadow_artifact(&shadow_glsl, GpuCanvasShaderProfile::WebGpu)
                .is_err()
        );
        let shadow_apple =
            make_enveloped_slice(shadow, crate::shader_asset::RstbTargetProfile::AppleMetal);
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&shadow_apple)),
            BUILTIN_SCENE3D_SHADOW_APPLE_METAL_SHA256
        );
        assert!(
            decode_builtin_scene3d_shadow_artifact(
                &shadow_apple,
                GpuCanvasShaderProfile::TrustedAppleMetal
            )
            .is_ok()
        );
        let shadow_android = make_enveloped_slice(
            shadow,
            crate::shader_asset::RstbTargetProfile::AndroidVulkan,
        );
        assert_eq!(
            <[u8; 32]>::from(Sha256::digest(&shadow_android)),
            BUILTIN_SCENE3D_SHADOW_ANDROID_VULKAN_SHA256
        );
        assert!(
            decode_builtin_scene3d_shadow_artifact(
                &shadow_android,
                GpuCanvasShaderProfile::TrustedVulkanSpirV
            )
            .is_ok()
        );
    }

    #[test]
    fn tampered_scene3d_builtins_are_rejected_on_native_profiles() {
        let mut bad_pbr = nux_model3d::scene3d_pbr_shader_rstb().to_vec();
        bad_pbr.push(0);
        assert!(
            decode_builtin_scene3d_pbr_artifact(
                &bad_pbr,
                GpuCanvasShaderProfile::TrustedAppleMetal
            )
            .is_err()
        );
        assert!(
            decode_builtin_scene3d_pbr_artifact(
                &bad_pbr,
                GpuCanvasShaderProfile::TrustedVulkanSpirV
            )
            .is_err()
        );

        let mut bad_shadow = nux_model3d::scene3d_shadow_shader_rstb().to_vec();
        bad_shadow.push(0);
        assert!(
            decode_builtin_scene3d_shadow_artifact(
                &bad_shadow,
                GpuCanvasShaderProfile::TrustedAppleMetal
            )
            .is_err()
        );
        assert!(
            decode_builtin_scene3d_shadow_artifact(
                &bad_shadow,
                GpuCanvasShaderProfile::TrustedVulkanSpirV
            )
            .is_err()
        );
    }

    #[test]
    fn sort_scene3d_draws_opaque_front_to_back_and_blend_back_to_front() {
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let mk = |alpha_blend: bool, sort_depth: f32| Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ProceduralMesh {
                mesh_id: 1,
                revision: 1,
                vertex_bytes: &[],
                index_bytes: &[],
                index_count: 0,
            },
            ubo_bytes: &ubo,
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: if alpha_blend {
                Scene3dBlendMode::AlphaBlend
            } else {
                Scene3dBlendMode::Opaque
            },
            double_sided: false,
            mirrored: false,
            cast_shadow: true,
            sort_depth,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: None,
            texture_asset_id: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        };
        let draws = [
            mk(true, 2.0),  // 0: near blend
            mk(false, 9.0), // 1: far opaque
            mk(true, 10.0), // 2: far blend
            mk(false, 1.5), // 3: near opaque
            mk(false, 5.0), // 4: mid opaque
            mk(true, 5.5),  // 5: mid blend
        ];
        assert_eq!(sort_scene3d_draw_indices(&draws), vec![3, 4, 1, 2, 5, 0]);
    }

    #[test]
    fn target_memory_budget_fits_max_dimensions_with_directional_shadow() {
        let max_bytes = estimate_scene3d_target_bytes(
            MAX_SCENE3D_TARGET_DIMENSION,
            MAX_SCENE3D_TARGET_DIMENSION,
            true,
        );
        assert!(max_bytes <= MAX_SCENE3D_AGGREGATE_GPU_BYTES);
        assert_eq!(max_bytes, 40 * 1024 * 1024);
    }

    #[test]
    fn static_gltf_gpu_bytes_counts_buffers_and_mipmapped_images() {
        let vb = vec![0u8; 56 * 1024];
        let ib = vec![0u8; 4 * 1024];
        let rgba = vec![255u8; 64 * 64 * 4];
        let prims = [Model3dMeshPrimitiveData {
            vertex_bytes: &vb,
            index_bytes: &ib,
            index_count: 1024,
            deform: None,
        }];
        let imgs = [Model3dImageData {
            width: 64,
            height: 64,
            rgba_pixels: &rgba,
        }];
        let bytes = estimate_model_asset_gpu_bytes(&prims, &imgs);
        // 64x64 RGBA8 full mip chain = 4*(4096+1024+256+64+16+4+1) = 21844 bytes.
        assert_eq!(bytes, (vb.len() + ib.len()) as u64 + 21_844);
        assert!(bytes < MAX_SHARED_MODEL3D_GPU_CACHE_BYTES);
    }

    #[test]
    fn vertex_hook_materials_are_excluded_from_undeformed_directional_shadow_pass() {
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let vertex_iface = ShaderInterface {
            hook_kind: crate::nxif::ShaderHookKind::Material3d,
            geometry: crate::nxif::ShaderGeometryKind::Quad,
            reads: crate::nxif::ShaderReadFlags::default(),
            material_flags: crate::nxif::Material3dFlags {
                has_vertex_hook: true,
                ..Default::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
        };
        let frag_only_iface = ShaderInterface {
            material_flags: crate::nxif::Material3dFlags::default(),
            ..vertex_iface.clone()
        };
        fn mk<'a>(
            ubo: &'a [u8; SCENE3D_UBO_BYTE_SIZE],
            shadow_ubo: &'a [u8; SCENE3D_SHADOW_UBO_BYTE_SIZE],
            iface: Option<&'a ShaderInterface>,
        ) -> Scene3dPassDraw<'a> {
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &[],
                    index_bytes: &[],
                    index_count: 0,
                },
                ubo_bytes: ubo,
                shadow_ubo_bytes: shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: true,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: iface.map(|interface| Scene3dMaterialShader {
                    asset_id: 1,
                    artifact_bytes: &[],
                    provenance: None,
                    interface,
                    inputs_ubo: &[],
                    user_textures: &[],
                    allow_user_texture_cache: true,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            }
        }
        assert!(draw_casts_directional_shadow(&mk(&ubo, &shadow_ubo, None)));
        assert!(draw_casts_directional_shadow(&mk(
            &ubo,
            &shadow_ubo,
            Some(&frag_only_iface)
        )));
        assert!(!draw_casts_directional_shadow(&mk(
            &ubo,
            &shadow_ubo,
            Some(&vertex_iface)
        )));
    }

    #[test]
    fn shared_model3d_cache_keeps_admitted_4x2048_and_single_large_assets_renderable() {
        use crate::model3d_runner::MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES;
        // 4 x 2048x2048 RGBA8 textures fit `MAX_DECODED_TEXTURE_BYTES` (64 MiB base)
        // and require ~85.33 MiB with full mip chains — must fit inside the shared cache!
        let mut mip_4x2048 = 0u64;
        for _ in 0..4 {
            let mut w = 2048u64;
            let mut h = 2048u64;
            loop {
                mip_4x2048 += w * h * 4;
                if w == 1 && h == 1 {
                    break;
                }
                w = (w / 2).max(1);
                h = (h / 2).max(1);
            }
        }
        assert!(mip_4x2048 > 64 * 1024 * 1024);
        assert!(mip_4x2048 < MAX_SHARED_MODEL3D_GPU_CACHE_BYTES);
        // Worst-case single `try_bake_model` asset (2M verts + 6M indices + <128 MiB mips)
        // must fit inside `MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES` while multi-asset frames
        // remain capped at `MAX_SHARED_MODEL3D_GPU_CACHE_BYTES`.
        let worst_single = 2_000_000u64 * 56 + 6_000_000u64 * 4 + 128 * 1024 * 1024;
        assert!(worst_single <= MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES);
        assert_eq!(
            shared_model3d_cache_limit(true),
            MAX_SINGLE_MODEL3D_ASSET_GPU_BYTES
        );
        assert_eq!(
            shared_model3d_cache_limit(false),
            MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
        );
    }

    #[test]
    fn submitted_index_budget_bounds_dense_instanced_draws() {
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        // A 128x128 procedural plane has 128*128*6 = 98,304 indices; with 16,384 instances
        // it would submit 1,610,612,736 indices per pass (> 1.6B!) and 3.22B with shadows.
        let dummy_vb = [0u8; 56];
        let dummy_ib = [0u8; 4];
        let inst_bytes = vec![0u8; 16_384 * SCENE3D_INSTANCE_STRIDE as usize];
        let draw = Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ProceduralMesh {
                mesh_id: 1,
                revision: 1,
                vertex_bytes: &dummy_vb,
                index_bytes: &dummy_ib,
                index_count: 128 * 128 * 6,
            },
            ubo_bytes: &ubo,
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided: false,
            mirrored: false,
            cast_shadow: true,
            sort_depth: 1.0,
            instance_bytes: Some(&inst_bytes),
            instance_cache_key: None,
            instance_count: 16_384,
            custom_material: None,
            texture_asset_id: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        };
        let params = Scene3dPassParams {
            width: 256,
            height: 256,
            clear_color: [0.0, 0.0, 0.0, 1.0],
            directional_shadow: true,
            pbr_shader_rstb: &[],
            shadow_shader_rstb: &[],
            contact_shadow_image: None,
            sample_count: 1,
            assets: &[],
            draws: std::slice::from_ref(&draw),
        };
        let uploaded = CompactU64HashMap::new();
        let (main_idx, shadow_idx) =
            estimate_scene3d_submitted_indices(&params, &[0], &uploaded, true);
        assert_eq!(main_idx, 128u64 * 128 * 6 * 16_384);
        assert_eq!(shadow_idx, 128u64 * 128 * 6 * 16_384);
        assert!(main_idx > MAX_SCENE3D_SUBMITTED_INDICES_PER_PASS);
        assert!(main_idx.saturating_add(shadow_idx) > MAX_SCENE3D_SUBMITTED_INDICES_PER_FRAME);
    }

    #[test]
    fn additive_blend_mode_contract() {
        let add_draw = Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ModelPrimitive {
                asset_id: 1,
                primitive_index: 0,
                dynamic_vertex_bytes: None,
                dynamic_vertex_revision: None,
                deform_ubo_bytes: None,
            },
            ubo_bytes: &[0u8; SCENE3D_UBO_BYTE_SIZE],
            shadow_ubo_bytes: &[0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE],
            blend_mode: Scene3dBlendMode::Additive,
            double_sided: true,
            mirrored: false,
            cast_shadow: true,
            sort_depth: 1.0,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: None,
            texture_asset_id: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        };
        assert!(!draw_casts_directional_shadow(&add_draw));
        assert_eq!(
            Scene3dBlendMode::from_alpha_mode(crate::nxif::Material3dFlags::ALPHA_ADD),
            Scene3dBlendMode::Additive
        );
        // Additive blending preserves destination alpha so dark additive fragments
        // never darken 2D UI beneath a transparent <scene3d>.
        let add_blend = scene3d_blend_state(Scene3dBlendMode::Additive);
        assert_eq!(add_blend.srcColor, BlendFactor::srcAlpha);
        assert_eq!(add_blend.dstColor, BlendFactor::one);
        assert_eq!(add_blend.colorOp, BlendOp::add);
        assert_eq!(add_blend.srcAlpha, BlendFactor::zero);
        assert_eq!(add_blend.dstAlpha, BlendFactor::one);
        assert_eq!(add_blend.alphaOp, BlendOp::add);
    }

    #[test]
    fn retina_msaa_budget_and_sample_selection_contract() {
        let retina_msaa =
            estimate_scene3d_target_bytes_with_samples(786, 1704, true, SCENE3D_MSAA_SAMPLES);
        assert!(retina_msaa <= MAX_SCENE3D_AGGREGATE_GPU_BYTES);
        // Device maxSamples < 4 must fall back cleanly to 1x; 4x allowed when supported and in budget.
        assert_eq!(select_scene3d_sample_count(1, false, 786, 1704, true, 0), 1);
        assert_eq!(select_scene3d_sample_count(2, false, 786, 1704, true, 0), 1);
        assert_eq!(
            select_scene3d_sample_count(4, false, 786, 1704, true, 2 * 1024 * 1024),
            4
        );
        // Large procedural/instance footprint pushes 4x over 64 MiB -> cleanly selects 1x pre-assembly.
        assert_eq!(
            select_scene3d_sample_count(4, false, 786, 1704, true, 16 * 1024 * 1024),
            1
        );
        assert_eq!(
            select_scene3d_sample_count(
                4,
                false,
                MAX_SCENE3D_TARGET_DIMENSION,
                MAX_SCENE3D_TARGET_DIMENSION,
                true,
                0,
            ),
            1
        );
    }

    #[test]
    fn lazy_color_and_shadow_variant_sets_compile_zero_pipelines_eagerly_and_cache_per_permutation()
    {
        use nux_ore_metal::context::{Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
            SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::cell::RefCell;
        use std::ffi::c_void;

        struct CountingOreContext {
            base: Context,
            pipeline_compiles: usize,
        }

        impl CountingOreContext {
            fn new() -> Self {
                Self {
                    base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                    pipeline_compiles: 0,
                }
            }
        }

        impl ContextApi for CountingOreContext {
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
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                None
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
                self.pipeline_compiles += 1;
                let base = nux_ore_metal::new_pipeline_backend_base_without_manager(desc)?;
                Some(ResourceHandle::new(None, base).erase())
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
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
        }

        let ctx_concrete = Rc::new(RefCell::new(CountingOreContext::new()));
        let ore: OreContextHandle = ctx_concrete.clone();

        // Compiling both PBR (non-instanced + instanced) and Shadow (non-instanced
        // + instanced) must compile ZERO pipelines eagerly (previously 24).
        let mut pbr = compile_scene3d_pbr_pipelines(
            &ore,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
        )
        .expect("compile PBR shader metadata");
        let mut shadow = compile_scene3d_shadow_pipelines(
            &ore,
            nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
            GpuCanvasShaderProfile::WebGpu,
        )
        .expect("compile shadow shader metadata");
        assert!(pbr.instanced.is_some());
        assert!(shadow.instanced.is_some());
        assert_eq!(
            ctx_concrete.borrow().pipeline_compiles,
            0,
            "Scene3D shader setup must compile zero render pipelines eagerly"
        );

        // First draw compiles only its exact (blend_mode, double_sided, mirrored)
        // variant; repeat ensures hit the cache with zero extra compiles.
        {
            let mut ctx = ctx_concrete.borrow_mut();
            pbr.variants_mut(Scene3dVertexMode::Single)
                .ensure_variant(&mut *ctx, Scene3dBlendMode::Opaque, false, false)
                .expect("opaque ccw");
            pbr.variants_mut(Scene3dVertexMode::Single)
                .ensure_variant(&mut *ctx, Scene3dBlendMode::Opaque, false, false)
                .expect("cached opaque ccw");
        }
        assert_eq!(ctx_concrete.borrow().pipeline_compiles, 1);
        assert!(
            pbr.variants(Scene3dVertexMode::Single)
                .pipeline_for(Scene3dBlendMode::Opaque, false, false)
                .is_some()
        );
        assert!(
            pbr.variants(Scene3dVertexMode::Single)
                .pipeline_for(Scene3dBlendMode::AlphaBlend, false, false)
                .is_none()
        );
        assert!(
            pbr.variants(Scene3dVertexMode::Instanced)
                .pipeline_for(Scene3dBlendMode::Opaque, false, false)
                .is_none()
        );

        // Distinct blend/cull/winding/instancing combinations compile once each.
        {
            let mut ctx = ctx_concrete.borrow_mut();
            pbr.variants_mut(Scene3dVertexMode::Single)
                .ensure_variant(&mut *ctx, Scene3dBlendMode::AlphaBlend, true, true)
                .expect("blend double-sided cw");
            pbr.variants_mut(Scene3dVertexMode::Instanced)
                .ensure_variant(&mut *ctx, Scene3dBlendMode::Additive, false, true)
                .expect("instanced additive cw");
            shadow
                .variants_mut(Scene3dVertexMode::Single)
                .ensure_variant(&mut *ctx, false, false)
                .expect("shadow ccw");
            shadow
                .variants_mut(Scene3dVertexMode::Single)
                .ensure_variant(&mut *ctx, false, false)
                .expect("cached shadow ccw");
            shadow
                .variants_mut(Scene3dVertexMode::Instanced)
                .ensure_variant(&mut *ctx, true, true)
                .expect("instanced shadow double-sided cw");
        }
        assert_eq!(ctx_concrete.borrow().pipeline_compiles, 5);
        assert!(
            shadow
                .variants(Scene3dVertexMode::Single)
                .pipeline_for(false, false)
                .is_some()
        );
        assert!(
            shadow
                .variants(Scene3dVertexMode::Single)
                .pipeline_for(true, false)
                .is_none()
        );
        assert!(
            shadow
                .variants(Scene3dVertexMode::Instanced)
                .pipeline_for(true, true)
                .is_some()
        );
    }

    #[test]
    fn custom_material_eviction_ensures_pbr_fallback_for_earlier_draws_sharing_material() {
        use nux_ore_metal::context::{Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
            SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::cell::RefCell;
        use std::ffi::c_void;

        struct SelectiveFailOreContext {
            base: Context,
            fail_custom_blend_enabled: bool,
            fail_all_custom: bool,
            fail_custom_instanced: bool,
            custom_pipeline_compiles: usize,
        }

        impl SelectiveFailOreContext {
            fn new() -> Self {
                Self {
                    base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                    fail_custom_blend_enabled: false,
                    fail_all_custom: false,
                    fail_custom_instanced: false,
                    custom_pipeline_compiles: 0,
                }
            }
        }

        impl ContextApi for SelectiveFailOreContext {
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
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                None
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
                error: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                let is_custom = desc.label == Some("nuxie.scene3d.material");
                if is_custom {
                    self.custom_pipeline_compiles += 1;
                }
                if is_custom
                    && (self.fail_all_custom
                        || (self.fail_custom_instanced && desc.vertexBufferCount == 2)
                        || (self.fail_custom_blend_enabled && desc.colorTargets[0].blendEnabled))
                {
                    if let Some(err) = error {
                        *err = "injected custom pipeline compile failure".to_owned();
                    }
                    return None;
                }
                let base = nux_ore_metal::new_pipeline_backend_base_without_manager(desc)?;
                Some(ResourceHandle::new(None, base).erase())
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
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
        }

        // 1. Canonical validation inside `compile_custom_material_pipelines`
        //    rejects non-compilable custom shaders up front and drops failing
        //    instanced entry points while compiling ONLY the exact requested
        //    canonical variant(s) instead of all 16 permutations.
        let ctx_fail_all = Rc::new(RefCell::new({
            let mut c = SelectiveFailOreContext::new();
            c.fail_all_custom = true;
            c
        }));
        let ore_fail_all: OreContextHandle = ctx_fail_all.clone();
        let v_opaque = |double_sided, instanced| CustomMaterialVariantSpec {
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided,
            mirrored: false,
            instanced,
            deformed: false,
        };
        assert!(
            compile_custom_material_pipelines(
                &ore_fail_all,
                1,
                nux_model3d::RAW_SCENE3D_PBR_RSTB,
                None,
                GpuCanvasShaderProfile::WebGpu,
                TextureFormat::rgba8unorm,
                1,
                &[v_opaque(false, false)],
            )
            .is_err(),
            "custom material whose canonical pipeline fails must fail prepare up front"
        );
        assert_eq!(ctx_fail_all.borrow().custom_pipeline_compiles, 1);

        let ctx_fail_inst = Rc::new(RefCell::new({
            let mut c = SelectiveFailOreContext::new();
            c.fail_custom_instanced = true;
            c
        }));
        let ore_fail_inst: OreContextHandle = ctx_fail_inst.clone();
        let mut compiled_no_inst = compile_custom_material_pipelines(
            &ore_fail_inst,
            2,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            None,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
            &[v_opaque(true, false), v_opaque(true, true)],
        )
        .expect("non-instanced custom material should still succeed");
        assert!(
            compiled_no_inst.instanced.is_none(),
            "instanced variant set must be dropped up front when its canonical pipeline fails"
        );
        // Exactly 2 pipeline attempts: 1 canonical non-instanced + 1 canonical instanced.
        assert_eq!(ctx_fail_inst.borrow().custom_pipeline_compiles, 2);
        assert!(
            compiled_no_inst
                .non_instanced
                .pipeline_for(Scene3dBlendMode::Opaque, true, false)
                .is_some()
                && compiled_no_inst
                    .non_instanced
                    .pipeline_for(Scene3dBlendMode::Opaque, false, false)
                    .is_none()
                && compiled_no_inst
                    .non_instanced
                    .pipeline_for(Scene3dBlendMode::AlphaBlend, true, false)
                    .is_none()
                && compiled_no_inst
                    .non_instanced
                    .pipeline_for(Scene3dBlendMode::Additive, false, false)
                    .is_none(),
            "custom material preflight must compile ONLY the exact requested canonical variant and keep all other permutations lazy"
        );
        compiled_no_inst
            .non_instanced
            .ensure_variant(
                &mut *ore_fail_inst.borrow_mut(),
                Scene3dBlendMode::Additive,
                false,
                false,
            )
            .expect("custom additive variant should compile lazily on demand");
        assert!(
            compiled_no_inst
                .non_instanced
                .pipeline_for(Scene3dBlendMode::Additive, false, false)
                .is_some()
        );
        assert_eq!(ctx_fail_inst.borrow().custom_pipeline_compiles, 3);

        // 2. When two materials share one shader with Opaque + AlphaBlend and
        //    AlphaBlend fails, requesting both variants evicts the shader up
        //    front during prepare; when only Opaque is requested, preparing
        //    succeeds in 1 PSO and does not touch AlphaBlend or instanced
        //    permutations. If a later draw demands AlphaBlend,
        //    `validate_custom_material_variants_for_samples` evicts it and
        //    signals the caller to rebuild PBR fallback packets.
        let ctx_blend_fail = Rc::new(RefCell::new({
            let mut c = SelectiveFailOreContext::new();
            c.fail_custom_blend_enabled = true;
            c
        }));
        let ore_blend_fail: OreContextHandle = ctx_blend_fail.clone();
        let v_alpha = CustomMaterialVariantSpec {
            blend_mode: Scene3dBlendMode::AlphaBlend,
            double_sided: false,
            mirrored: false,
            instanced: false,
            deformed: false,
        };
        assert!(
            compile_custom_material_pipelines(
                &ore_blend_fail,
                42,
                nux_model3d::RAW_SCENE3D_PBR_RSTB,
                None,
                GpuCanvasShaderProfile::WebGpu,
                TextureFormat::rgba8unorm,
                1,
                &[v_opaque(false, false), v_alpha],
            )
            .is_err(),
            "shared shader failing any required AlphaBlend variant must fail prepare up front"
        );
        let compiled_opaque = compile_custom_material_pipelines(
            &ore_blend_fail,
            43,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            None,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
            &[v_opaque(true, false)],
        )
        .expect("Opaque-only material must compile only its Opaque double-sided PSO");
        assert!(
            compiled_opaque
                .non_instanced
                .pipeline_for(Scene3dBlendMode::Opaque, true, false)
                .is_some()
                && compiled_opaque
                    .instanced
                    .as_ref()
                    .is_some_and(|i| i.variants.iter().all(Option::is_none)),
            "instanced PSOs must remain completely uncompiled when not requested"
        );
        // Verify `prepare_custom_materials_for_samples` returns `false` for
        // already-compiled variants and returns `true` + evicts asset 43 when
        // an AlphaBlend draw fails lazy compilation (including newly-compiled
        // fallback shaders).
        let mut cache_validate = Scene3dGpuCache::new();
        cache_validate.custom_materials.insert((43, 1), compiled_opaque);
        struct OreOnlyFactory {
            inner: crate::NullFactory,
            ore: OreContextHandle,
        }
        impl crate::Factory for OreOnlyFactory {
            fn make_render_buffer(
                &mut self,
                t: crate::RenderBufferType,
                f: crate::RenderBufferFlags,
                s: usize,
            ) -> Box<dyn crate::RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[crate::ColorInt],
                s: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[crate::ColorInt],
                s: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(
                &mut self,
                raw: crate::RawPath,
                fill: crate::FillRule,
            ) -> Box<dyn crate::RenderPath> {
                self.inner.make_render_path(raw, fill)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn crate::RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn crate::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn crate::RenderImage>, crate::ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
        }
        let mut fac_validate = OreOnlyFactory {
            inner: crate::NullFactory,
            ore: Rc::clone(&ore_blend_fail),
        };
        assert!(
            !cache_validate.prepare_custom_materials_for_samples(
                &mut fac_validate,
                &[CustomMaterialPrepareSpec {
                    asset_id: 43,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    required_variants: vec![v_opaque(true, false)],
                }],
                1,
            ),
            "already-compiled variant must not trigger rebuild"
        );
        assert!(
            cache_validate.prepare_custom_materials_for_samples(
                &mut fac_validate,
                &[CustomMaterialPrepareSpec {
                    asset_id: 43,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    required_variants: vec![v_alpha],
                }],
                1,
            ),
            "failing lazy variant must evict custom material and request packet rebuild"
        );
        assert!(
            cache_validate.is_custom_material_failed_for_samples(43, 1),
            "evicted material must report failed so rebuilt packets fall back to PBR"
        );
        // A newly exposed fallback shader (asset 44, not yet in cache) that fails
        // AlphaBlend must also compile-on-demand, mark failed, and return `true`.
        assert!(
            cache_validate.prepare_custom_materials_for_samples(
                &mut fac_validate,
                &[CustomMaterialPrepareSpec {
                    asset_id: 44,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    required_variants: vec![v_alpha],
                }],
                1,
            ),
            "uncached fallback shader failing compilation must also request packet rebuild"
        );
        assert!(cache_validate.is_custom_material_failed_for_samples(44, 1));

        // 3. `prewarm_custom_materials` forwards raw backend source + canonical
        //    pipeline hint ONLY when `supportsShaderPrewarm()` is true.
        struct PrewarmSpyOre {
            base: Context,
            supports: bool,
            enqueued: Vec<(usize, Option<String>, usize, u32, bool)>,
        }
        impl ContextApi for PrewarmSpyOre {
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, _: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTexture(&mut self, _: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeTextureViewImpl(&mut self, _: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                None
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
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
            fn supportsShaderPrewarm(&self) -> bool {
                self.supports
            }
            fn prewarmShaderSource(
                &mut self,
                code: &[u8],
                hint: Option<&ShaderPrewarmPipelineHint>,
            ) -> bool {
                self.enqueued.push((
                    code.len(),
                    hint.map(|h| h.vertex_entry.clone()),
                    hint.map_or(0, |h| h.vertex_buffers.len()),
                    hint.map_or(0, |h| h.sample_count),
                    hint.is_some_and(|h| h.color_targets[0].blendEnabled),
                ));
                self.supports
            }
        }

        let cache = Scene3dGpuCache::new();
        let specs = [
            Material3dPrewarmSpec {
                asset_id: 7,
                artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                provenance: None,
                blend_mode: Scene3dBlendMode::AlphaBlend,
                double_sided: true,
                instanced: false,
                deformed: false,
                speculative: false,
                sample_count: 4,
            },
            Material3dPrewarmSpec {
                asset_id: 7,
                artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                provenance: None,
                blend_mode: Scene3dBlendMode::AlphaBlend,
                double_sided: false,
                instanced: true,
                deformed: false,
                speculative: true,
                sample_count: 4,
            },
            Material3dPrewarmSpec {
                asset_id: 8,
                artifact_bytes: nux_model3d::RAW_MODEL3D_PBR_RSTB,
                provenance: None,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                instanced: true,
                deformed: false,
                speculative: true,
                sample_count: 4,
            },
        ];
        let spy_off = Rc::new(RefCell::new(PrewarmSpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            supports: false,
            enqueued: Vec::new(),
        }));
        let ore_off: OreContextHandle = spy_off.clone();
        let admitted_off = cache.prewarm_custom_materials(&ore_off, &specs);
        assert_eq!(admitted_off, vec![false, false, false]);
        assert!(
            spy_off.borrow().enqueued.is_empty(),
            "backends with supportsShaderPrewarm == false must not enqueue prewarm jobs"
        );

        let mut feats = Features::default();
        feats.maxSamples = 4;
        let spy_on = Rc::new(RefCell::new(PrewarmSpyOre {
            base: nux_ore_metal::new_context_backend_base(feats, None),
            supports: true,
            enqueued: Vec::new(),
        }));
        let ore_on: OreContextHandle = spy_on.clone();
        let admitted_on = cache.prewarm_custom_materials(&ore_on, &specs);
        assert_eq!(admitted_on, vec![true, true, true]);
        // Spec 0 -> non-instanced (vs_main, 1 VB); Spec 1 -> instanced (vs_main_instanced, 2 VBs);
        // Spec 2 -> model3d_pbr lacks vs_main_instanced so skipped cleanly (non-retryable).
        assert_eq!(spy_on.borrow().enqueued.len(), 2);
        let (code_len0, vs_entry0, vb_count0, samples0, blend0) = &spy_on.borrow().enqueued[0];
        assert!(*code_len0 > 0);
        assert_eq!(vs_entry0.as_deref(), Some("vs_main"));
        assert_eq!(*vb_count0, 1);
        assert_eq!(*samples0, 4);
        assert!(*blend0);
        let (code_len1, vs_entry1, vb_count1, samples1, blend1) = &spy_on.borrow().enqueued[1];
        assert_eq!(*code_len1, *code_len0);
        assert_eq!(vs_entry1.as_deref(), Some("vs_main_instanced"));
        assert_eq!(*vb_count1, 2);
        assert_eq!(*samples1, 4);
        assert!(*blend1);
    }

    #[test]
    fn memoryless_target_accounting_preserves_4x_msaa_on_3x_iphones_and_falls_back_on_non_tbdr() {
        // Exact orbit.glb skinned vertex buffer footprint: 143,105 * 56 B = 8,013,880 B (~7.64 MiB).
        let orbit_deform_bytes: u64 = 143_105 * 56;

        // Non-TBDR (Private transient targets = 36 B/px): preserves exact resident math.
        assert_eq!(
            estimate_scene3d_resident_target_bytes(1206, 1380, false, 4, false),
            1206 * 1380 * 36
        );
        assert_eq!(
            select_scene3d_sample_count(4, false, 1206, 1380, false, orbit_deform_bytes),
            1,
            "non-TBDR 3x iPhone 17 Pro + 7.64 MiB deform exceeds 64 MiB at 36 B/px"
        );
        assert_eq!(
            estimate_scene3d_resident_target_bytes(1320, 1554, false, 4, false),
            1320 * 1554 * 36
        );
        assert_eq!(
            select_scene3d_sample_count(4, false, 1320, 1554, false, 0),
            1,
            "non-TBDR 3x iPhone 17 Pro Max exceeds 64 MiB at 36 B/px even with 0 deform"
        );

        // Apple TBDR (Memoryless transient MSAA color + depth = 0 B RAM; only 4 B/px resolved canvas).
        assert_eq!(
            estimate_scene3d_resident_target_bytes(1206, 1380, false, 4, true),
            1206 * 1380 * 4
        );
        assert_eq!(
            estimate_scene3d_resident_target_bytes(1320, 1554, false, 4, true),
            1320 * 1554 * 4
        );
        // Directional shadow targets stay resident Private (1024*1024*8 = 8 MiB).
        assert_eq!(
            estimate_scene3d_resident_target_bytes(1320, 1554, true, 4, true),
            1320 * 1554 * 4 + 1024 * 1024 * 8
        );

        // 4x MSAA stays active across all 3x iPhone viewports (including Pro Max + 2048x2048)
        // both with and without directional shadows and an 8 MiB skinned mesh.
        assert_eq!(
            select_scene3d_sample_count(4, true, 1206, 1380, false, orbit_deform_bytes),
            4
        );
        assert_eq!(
            select_scene3d_sample_count(4, true, 1320, 1554, false, orbit_deform_bytes),
            4
        );
        assert_eq!(
            select_scene3d_sample_count(4, true, 1320, 1554, true, orbit_deform_bytes),
            4
        );
        assert_eq!(
            select_scene3d_sample_count(
                4,
                true,
                MAX_SCENE3D_TARGET_DIMENSION,
                MAX_SCENE3D_TARGET_DIMENSION,
                true,
                orbit_deform_bytes,
            ),
            4
        );
        // Device without 4x MSAA support still falls back to 1x even with memoryless targets.
        assert_eq!(select_scene3d_sample_count(1, true, 1320, 1554, false, 0), 1);
    }

    #[test]
    fn execute_pass_marks_main_msaa_and_depth_transient_and_keeps_shadow_targets_resident() {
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
        use std::cell::RefCell;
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
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.identity) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(self.clone())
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
        struct RecordedTex {
            label: String,
            width: u32,
            height: u32,
            sample_count: u32,
            render_target: bool,
            transient: bool,
        }
        struct MemorylessSpyOre {
            base: Context,
            textures: Vec<RecordedTex>,
        }
        impl ContextApi for MemorylessSpyOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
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
                self.textures.push(RecordedTex {
                    label: desc.label.unwrap_or_default().to_owned(),
                    width: desc.width,
                    height: desc.height,
                    sample_count: desc.sampleCount,
                    render_target: desc.renderTarget,
                    transient: desc.transient,
                });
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
                ShaderTarget::msl
            }
        }
        struct SpyFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for SpyFactory {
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
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(&mut self, bytes: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let mut feats = Features::default();
        feats.maxSamples = 4;
        feats.memorylessRenderTargets = true;
        let spy = Rc::new(RefCell::new(MemorylessSpyOre {
            base: nux_ore_metal::new_context_backend_base(feats, None),
            textures: Vec::new(),
        }));
        let mut factory = SpyFactory {
            inner: NullFactory::new(),
            ore: spy.clone(),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut state = Scene3dSurfaceState::default();
        assert!(cache.supports_memoryless_targets(&mut factory));
        assert_eq!(
            cache.select_sample_count(&mut factory, 1320, 1554, true, 8 * 1024 * 1024),
            4
        );

        let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let draws = [Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ProceduralMesh {
                mesh_id: 1,
                revision: 1,
                vertex_bytes: &verts,
                index_bytes: &indices,
                index_count: 3,
            },
            ubo_bytes: &ubo,
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided: false,
            mirrored: false,
            cast_shadow: true,
            sort_depth: 1.0,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: None,
            texture_asset_id: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        }];
        let params = Scene3dPassParams {
            pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
            shadow_shader_rstb: nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
            assets: &[],
            draws: &draws,
            width: 1320,
            height: 1554,
            clear_color: [0.0, 0.0, 0.0, 1.0],
            directional_shadow: true,
            contact_shadow_image: None,
            sample_count: 4,
        };
        let rendered = cache
            .execute_pass(&mut factory, &mut state, &params)
            .expect("1320x1554 directional-shadow 4x MSAA pass must fit 64 MiB with memoryless");
        assert!(rendered.is_some());
        assert_eq!(state.last_sample_count(), Some(4));
        assert_eq!(state.last_memoryless_targets(), Some(true));

        let spy_ref = spy.borrow();
        let main_msaa = spy_ref
            .textures
            .iter()
            .find(|t| t.label == "nux.scene3d.msaa_color")
            .expect("main MSAA color target");
        assert_eq!((main_msaa.width, main_msaa.height, main_msaa.sample_count), (1320, 1554, 4));
        assert!(main_msaa.render_target && main_msaa.transient);

        let main_depth = spy_ref
            .textures
            .iter()
            .find(|t| t.label == "nux.model3d.depth" && t.width == 1320 && t.height == 1554)
            .expect("main MSAA depth target");
        assert_eq!(main_depth.sample_count, 4);
        assert!(main_depth.render_target && main_depth.transient);

        let shadow_color = spy_ref
            .textures
            .iter()
            .find(|t| t.label == "nux.scene3d.shadow_color")
            .expect("shadow color map");
        assert_eq!(
            (shadow_color.width, shadow_color.height, shadow_color.sample_count),
            (SCENE3D_SHADOW_MAP_SIZE, SCENE3D_SHADOW_MAP_SIZE, 1)
        );
        assert!(shadow_color.render_target && !shadow_color.transient);

        let shadow_depth = spy_ref
            .textures
            .iter()
            .find(|t| {
                t.label == "nux.model3d.depth"
                    && t.width == SCENE3D_SHADOW_MAP_SIZE
                    && t.height == SCENE3D_SHADOW_MAP_SIZE
            })
            .expect("shadow depth target");
        assert_eq!(shadow_depth.sample_count, 1);
        assert!(shadow_depth.render_target && !shadow_depth.transient);
    }

    #[test]
    fn warm_frames_reuse_buffers_and_bind_groups_across_fluctuating_counts_and_invalidate_cleanly() {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, RawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderImageSizeState,
            RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::context::{Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredBuffer, DeferredSampler,
            DeferredTexture, DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BufferDesc, Features,
            PipelineDesc, RenderPassDesc, SamplerDesc, ShaderModuleDesc, StageVisibility,
            TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::cell::RefCell;
        use std::ffi::c_void;

        #[derive(Clone)]
        struct StubImage {
            size_state: RenderImageSizeState,
            identity: Rc<()>,
            width: u32,
            height: u32,
            fake_tex_ptr: usize,
        }
        impl StubImage {
            fn new(width: u32, height: u32, fake_tex_ptr: usize) -> Self {
                Self {
                    size_state: RenderImageSizeState::default(),
                    identity: Rc::new(()),
                    width,
                    height,
                    fake_tex_ptr,
                }
            }
        }
        impl RenderImage for StubImage {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size_state
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.identity) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(self.clone())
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
            fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
                Some(nux_ore_metal::context::CanvasTextureInfo {
                    canvas: std::ptr::null_mut(),
                    texture: self.fake_tex_ptr as *mut c_void,
                    width: self.width,
                    height: self.height,
                    owner: None,
                })
            }
        }
        struct StubCanvas {
            width: u32,
            height: u32,
            image: Rc<dyn RenderImage>,
        }
        impl RenderCanvas for StubCanvas {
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
        struct CountingOre {
            base: Context,
            next_handle: u32,
            buffer_allocs: Vec<(String, u32)>,
            bind_group_allocs: Vec<String>,
            wrap_image_calls: usize,
        }
        impl CountingOre {
            fn new() -> Self {
                Self {
                    base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                    next_handle: 1,
                    buffer_allocs: Vec::new(),
                    bind_group_allocs: Vec::new(),
                    wrap_image_calls: 0,
                }
            }
            fn alloc_id(&mut self) -> (u32, u32) {
                let id = self.next_handle;
                self.next_handle += 1;
                (id, id)
            }
            fn reset_counters(&mut self) {
                self.buffer_allocs.clear();
                self.bind_group_allocs.clear();
                self.wrap_image_calls = 0;
            }
        }
        impl ContextApi for CountingOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc_id();
                self.buffer_allocs
                    .push((desc.label.unwrap_or_default().to_owned(), desc.size));
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        DeferredBuffer::new(h, g, None, None, desc.size, desc.usage),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc_id();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc_id();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc_id();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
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
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc_id();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredBindGroupLayout::new(h, g, None, None, desc),
                    )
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
                let (h, g) = self.alloc_id();
                self.bind_group_allocs
                    .push(desc.label.unwrap_or_default().to_owned());
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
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
                let (h, g) = self.alloc_id();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
                self.wrap_image_calls += 1;
                let (h, g) = self.alloc_id();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
        }
        struct CountingFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for CountingFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                Ok(Box::new(StubCanvas {
                    width,
                    height,
                    image: Rc::new(StubImage::new(width, height, 1)),
                }))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let spy = Rc::new(RefCell::new(CountingOre::new()));
        let ore: OreContextHandle = spy.clone();
        let mut factory = CountingFactory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut state = Scene3dSurfaceState::default();

        // Pre-seed custom material asset 99 with a Group 1 layout (binding 0 UBO +
        // binding 1 sampledTexture + binding 9 sampler) so Group 1 UBO bucketing,
        // user texture wrapping, and bind-group caching all execute end-to-end.
        let mut compiled_custom = compile_scene3d_pbr_pipelines(
            &ore,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
        )
        .expect("compile custom test material");
        let group1_entries = [
            BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::uniformBuffer,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                hasDynamicOffset: true,
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 1,
                kind: BindingKind::sampledTexture,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 9,
                kind: BindingKind::sampler,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
        ];
        let group1_layout = spy
            .borrow_mut()
            .makeBindGroupLayout(&BindGroupLayoutDesc {
                groupIndex: 1,
                entries: Some(&group1_entries),
                entryCount: group1_entries.len() as u32,
                label: Some("test.group1"),
            })
            .expect("group1 layout");
        compiled_custom.non_instanced.group1_layout = Some(group1_layout);
        cache.custom_materials.insert((99, 1), compiled_custom);

        let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let iface = ShaderInterface {
            hook_kind: crate::nxif::ShaderHookKind::Material3d,
            geometry: crate::nxif::ShaderGeometryKind::Quad,
            reads: crate::nxif::ShaderReadFlags::default(),
            material_flags: crate::nxif::Material3dFlags::default(),
            ubo_size: 32,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
        };
        let img_a = StubImage::new(16, 16, 0x1001);
        let img_b = StubImage::new(16, 16, 0x2002);

        let run_frame = |cache: &mut Scene3dGpuCache,
                         factory: &mut CountingFactory,
                         state: &mut Scene3dSurfaceState,
                         dyn_inst_count: usize,
                         cached_inst_count: usize,
                         cached_rev: u64,
                         include_tail_draws: bool,
                         mat_ubo: &[u8],
                         user_img: &StubImage,
                         allow_tex_cache: bool,
                         directional_shadow: bool| {
            let dyn_inst_bytes = vec![1u8; dyn_inst_count * SCENE3D_INSTANCE_STRIDE as usize];
            let cached_inst_bytes = vec![2u8; cached_inst_count * SCENE3D_INSTANCE_STRIDE as usize];
            let tex_bindings = [ShaderHookTextureBinding {
                binding: 1,
                image: user_img,
            }];
            let mut draws = vec![
                // Draw 0: Opaque procedural mesh casting shadow
                Scene3dPassDraw {
                    geometry: Scene3dGeometryRef::ProceduralMesh {
                        mesh_id: 1,
                        revision: 1,
                        vertex_bytes: &verts,
                        index_bytes: &indices,
                        index_count: 3,
                    },
                    ubo_bytes: &ubo,
                    shadow_ubo_bytes: &shadow_ubo,
                    blend_mode: Scene3dBlendMode::Opaque,
                    double_sided: false,
                    mirrored: false,
                    cast_shadow: true,
                    sort_depth: 1.0,
                    instance_bytes: None,
                    instance_cache_key: None,
                    instance_count: 1,
                    custom_material: None,
                    texture_asset_id: None,
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                    use_contact_shadow_texture: false,
                },
                // Draw 1: Cached instanced batch (fluctuating count + revision)
                Scene3dPassDraw {
                    geometry: Scene3dGeometryRef::ProceduralMesh {
                        mesh_id: 1,
                        revision: 1,
                        vertex_bytes: &verts,
                        index_bytes: &indices,
                        index_count: 3,
                    },
                    ubo_bytes: &ubo,
                    shadow_ubo_bytes: &shadow_ubo,
                    blend_mode: Scene3dBlendMode::Additive,
                    double_sided: true,
                    mirrored: false,
                    cast_shadow: false,
                    sort_depth: 3.0,
                    instance_bytes: Some(&cached_inst_bytes),
                    instance_cache_key: Some((10, cached_rev)),
                    instance_count: cached_inst_count as u32,
                    custom_material: None,
                    texture_asset_id: None,
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                    use_contact_shadow_texture: false,
                },
            ];
            if include_tail_draws {
                // Draw 2: Dynamic (uncached) instanced stream (fluctuating count)
                draws.push(Scene3dPassDraw {
                    geometry: Scene3dGeometryRef::ProceduralMesh {
                        mesh_id: 1,
                        revision: 1,
                        vertex_bytes: &verts,
                        index_bytes: &indices,
                        index_count: 3,
                    },
                    ubo_bytes: &ubo,
                    shadow_ubo_bytes: &shadow_ubo,
                    blend_mode: Scene3dBlendMode::AlphaBlend,
                    double_sided: false,
                    mirrored: false,
                    cast_shadow: false,
                    sort_depth: 4.0,
                    instance_bytes: Some(&dyn_inst_bytes),
                    instance_cache_key: None,
                    instance_count: dyn_inst_count as u32,
                    custom_material: None,
                    texture_asset_id: None,
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                    use_contact_shadow_texture: false,
                });
                // Draw 3: Custom Material3D with Group 1 UBO + static user texture
                draws.push(Scene3dPassDraw {
                    geometry: Scene3dGeometryRef::ProceduralMesh {
                        mesh_id: 1,
                        revision: 1,
                        vertex_bytes: &verts,
                        index_bytes: &indices,
                        index_count: 3,
                    },
                    ubo_bytes: &ubo,
                    shadow_ubo_bytes: &shadow_ubo,
                    blend_mode: Scene3dBlendMode::Opaque,
                    double_sided: false,
                    mirrored: false,
                    cast_shadow: true,
                    sort_depth: 2.0,
                    instance_bytes: None,
                    instance_cache_key: None,
                    instance_count: 1,
                    custom_material: Some(Scene3dMaterialShader {
                        asset_id: 99,
                        artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        provenance: None,
                        interface: &iface,
                        inputs_ubo: mat_ubo,
                        user_textures: &tex_bindings,
                        allow_user_texture_cache: allow_tex_cache,
                    }),
                    texture_asset_id: None,
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                    use_contact_shadow_texture: false,
                });
            }
            let params = Scene3dPassParams {
                pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                shadow_shader_rstb: nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                assets: &[],
                draws: &draws,
                width: 64,
                height: 64,
                clear_color: [0.0, 0.0, 0.0, 1.0],
                directional_shadow,
                contact_shadow_image: None,
                sample_count: 1,
            };
            cache
                .execute_pass(factory, state, &params)
                .expect("execute_pass must succeed")
        };

        let mat_ubo_32 = [7u8; 32];
        // Frame 0 (cold): allocates exact initial capacities for dynamic/cached VBs
        // and ONE 4 KiB dynamic UBO slab chunk covering shadow + main + material UBOs.
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 60, 60, 1, true, &mat_ubo_32, &img_a, true, true,
        );
        {
            let s = spy.borrow();
            assert!(
                s.buffer_allocs
                    .contains(&("nux.scene3d.inst_vb".to_owned(), 4800)),
                "60-instance dynamic stream initial alloc must be exact 4800 B: {:?}",
                s.buffer_allocs
            );
            assert!(
                s.buffer_allocs
                    .contains(&("nux.scene3d.cached_inst_vb".to_owned(), 4800)),
                "60-instance cached stream initial alloc must be exact 4800 B: {:?}",
                s.buffer_allocs
            );
            assert_eq!(
                s.buffer_allocs
                    .iter()
                    .filter(|(label, _)| label == "nux.scene3d.ubo_slab")
                    .count(),
                1,
                "frame 0 must allocate exactly 1 dynamic UBO slab buffer for all draws: {:?}",
                s.buffer_allocs
            );
            assert_eq!(s.wrap_image_calls, 1);
            assert!(!s.bind_group_allocs.is_empty());
        }

        // Complete the 3-frame ring warmup (`ring 1`, `ring 2`): each allocates 1 UBO slab.
        for _ in 1..SCENE3D_UBO_RING_SLOTS {
            spy.borrow_mut().reset_counters();
            run_frame(
                &mut cache, &mut factory, &mut state, 60, 60, 1, true, &mat_ubo_32, &img_a, true,
                true,
            );
            assert_eq!(
                spy.borrow().buffer_allocs,
                vec![("nux.scene3d.ubo_slab".to_owned(), 4096)],
                "ring warmup frame must allocate only its 1 dynamic UBO slab"
            );
        }

        // Warm steady frames across a full ring cycle: 0 buffer allocs, 0 bind group allocs, 0 image wraps!
        for _ in 0..SCENE3D_UBO_RING_SLOTS {
            spy.borrow_mut().reset_counters();
            run_frame(
                &mut cache, &mut factory, &mut state, 60, 60, 1, true, &mat_ubo_32, &img_a, true,
                true,
            );
            assert!(
                spy.borrow().buffer_allocs.is_empty(),
                "warm steady frame must perform 0 buffer allocs: {:?}",
                spy.borrow().buffer_allocs
            );
            assert!(
                spy.borrow().bind_group_allocs.is_empty(),
                "warm steady frame must perform 0 bind group allocs: {:?}",
                spy.borrow().bind_group_allocs
            );
            assert_eq!(spy.borrow().wrap_image_calls, 0);
        }

        // Shrink (4 -> 2 draws, 60 -> 45 instances): NO truncation, 0 buffer allocs, 0 bg allocs!
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 45, 45, 2, false, &mat_ubo_32, &img_a, true, true,
        );
        assert!(
            spy.borrow().buffer_allocs.is_empty(),
            "shrinking draw/instance counts must retain warm buffers with 0 allocs: {:?}",
            spy.borrow().buffer_allocs
        );
        assert!(
            spy.borrow().bind_group_allocs.is_empty(),
            "shrinking draws with surface-wide dynamic UBO bind groups must perform 0 bg allocs: {:?}",
            spy.borrow().bind_group_allocs
        );
        assert!(
            state.ubo_slab_ring.total_chunk_count() == SCENE3D_UBO_RING_SLOTS
                && state.instance_vbs.len() >= 1,
            "warm UBO slab ring and instance VB pools must not be unconditionally truncated"
        );

        // Grow back (2 -> 4 draws, 45 -> 60 instances): 0 buffer allocs, 0 bg allocs!
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 60, 60, 3, true, &mat_ubo_32, &img_a, true, true,
        );
        assert!(
            spy.borrow().buffer_allocs.is_empty(),
            "growing back 45 -> 60 instances and 2 -> 4 draws must perform 0 buffer allocs: {:?}",
            spy.borrow().buffer_allocs
        );
        assert!(
            spy.borrow().bind_group_allocs.is_empty(),
            "growing back draws must hit cached ring bind groups with 0 allocs: {:?}",
            spy.borrow().bind_group_allocs
        );

        // First growth past initial capacity (60 -> 61 instances = 4880 B):
        // buckets up to 8192 B with 0 bind group allocs!
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 61, 61, 4, true, &mat_ubo_32, &img_a, true, true,
        );
        assert_eq!(
            spy.borrow().buffer_allocs,
            vec![
                ("nux.scene3d.inst_vb".to_owned(), 8192),
                ("nux.scene3d.cached_inst_vb".to_owned(), 8192),
            ],
            "growing past initial capacity (60 -> 61 instances) must bucket up to 8192 B"
        );
        assert!(
            spy.borrow().bind_group_allocs.is_empty(),
            "growing instance buffers must perform 0 bind group allocs: {:?}",
            spy.borrow().bind_group_allocs
        );

        // Further growth within 8192 B bucket (61 -> 80 instances = 6400 B <= 8192 B):
        // 0 buffer allocs, 0 bg allocs!
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_32, &img_a, true, true,
        );
        assert!(
            spy.borrow().buffer_allocs.is_empty(),
            "growth within 8192 B bucket (61 -> 80 instances) must perform 0 buffer allocs: {:?}",
            spy.borrow().buffer_allocs
        );
        assert!(
            spy.borrow().bind_group_allocs.is_empty(),
            "growth within bucket must perform 0 bind group allocs: {:?}",
            spy.borrow().bind_group_allocs
        );

        // Invalidation 1: swapping bound static texture (img_a -> img_b) rebuilds ONLY bg1!
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_32, &img_b, true, true,
        );
        assert!(spy.borrow().buffer_allocs.is_empty());
        assert_eq!(
            spy.borrow().bind_group_allocs,
            vec!["nux.scene3d.bg1".to_owned()],
            "swapping bound texture must invalidate and rebuild only Group 1 bind group"
        );
        assert_eq!(spy.borrow().wrap_image_calls, 1);

        // Swapping back (img_b -> img_a) hits the LRU cache with 0 allocs!
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_32, &img_a, true, true,
        );
        assert!(spy.borrow().bind_group_allocs.is_empty());
        assert_eq!(spy.borrow().wrap_image_calls, 0);

        // Invalidation 2: live video (`allow_user_texture_cache = false`) always rebuilds bg1.
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_32, &img_a, false, true,
        );
        assert_eq!(
            spy.borrow().bind_group_allocs,
            vec!["nux.scene3d.bg1".to_owned()]
        );
        assert_eq!(spy.borrow().wrap_image_calls, 1);

        // Invalidation 3: growing material UBO (32 -> 64 -> 200 -> 300 B) stays inside the
        // existing 4096 B dynamic UBO slab (0 buffer allocs!), rebuilding only bg1 when
        // bound_size changes, and hits 0 allocs across a full ring cycle once warmed!
        let mat_ubo_64 = [8u8; 64];
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_64, &img_a, true, true,
        );
        assert!(
            spy.borrow().buffer_allocs.is_empty(),
            "growing material UBO within dynamic slab capacity must perform 0 buffer allocs: {:?}",
            spy.borrow().buffer_allocs
        );
        assert_eq!(
            spy.borrow().bind_group_allocs,
            vec!["nux.scene3d.bg1".to_owned()]
        );
        let mat_ubo_300 = [9u8; 300];
        for _ in 0..SCENE3D_UBO_RING_SLOTS {
            spy.borrow_mut().reset_counters();
            run_frame(
                &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_300, &img_a, true,
                true,
            );
            assert!(spy.borrow().buffer_allocs.is_empty());
            assert_eq!(
                spy.borrow().bind_group_allocs,
                vec!["nux.scene3d.bg1".to_owned()]
            );
        }
        for _ in 0..SCENE3D_UBO_RING_SLOTS {
            spy.borrow_mut().reset_counters();
            run_frame(
                &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_300, &img_a, true,
                true,
            );
            assert!(spy.borrow().buffer_allocs.is_empty());
            assert!(spy.borrow().bind_group_allocs.is_empty());
        }

        // Invalidation 4: disabling directional shadows clears shadow_color & invalidates bg0 cleanly.
        for _ in 0..SCENE3D_UBO_RING_SLOTS {
            spy.borrow_mut().reset_counters();
            run_frame(
                &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_300, &img_a, true,
                false,
            );
            assert!(
                spy.borrow()
                    .bind_group_allocs
                    .iter()
                    .any(|l| l.as_str() == "nux.scene3d.bg0"),
                "dropping shadow map must invalidate and rebuild bg0 bind groups"
            );
        }
        for _ in 0..SCENE3D_UBO_RING_SLOTS {
            spy.borrow_mut().reset_counters();
            run_frame(
                &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_300, &img_a, true,
                false,
            );
            assert!(spy.borrow().buffer_allocs.is_empty());
            assert!(spy.borrow().bind_group_allocs.is_empty());
        }

        // Invalidation 5: invalidating shader asset bumps cache generation and rebuilds bind groups.
        cache.invalidate_shader_asset(99);
        spy.borrow_mut().reset_counters();
        run_frame(
            &mut cache, &mut factory, &mut state, 80, 80, 5, true, &mat_ubo_300, &img_a, true, false,
        );
        assert!(
            !spy.borrow().bind_group_allocs.is_empty(),
            "invalidate_shader_asset must invalidate cached bind groups"
        );
    }

    #[test]
    fn memory_pressure_reclaims_retained_pool_tails_within_64mib_budget() {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, RawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderImageSizeState,
            RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::context::{Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredBuffer, DeferredSampler,
            DeferredTexture, DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
            SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::cell::RefCell;
        use std::ffi::c_void;

        #[derive(Clone)]
        struct StubImg {
            size_state: RenderImageSizeState,
            identity: Rc<()>,
            width: u32,
            height: u32,
        }
        impl RenderImage for StubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size_state
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.identity) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(self.clone())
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
        struct StubCvs {
            width: u32,
            height: u32,
            image: Rc<dyn RenderImage>,
        }
        impl RenderCanvas for StubCvs {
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
        struct SimpleOre {
            base: Context,
            next_id: u32,
        }
        impl SimpleOre {
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        impl ContextApi for SimpleOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        DeferredBuffer::new(h, g, None, None, desc.size, desc.usage),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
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
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
        struct SimpleFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for SimpleFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                Ok(Box::new(StubCvs {
                    width,
                    height,
                    image: Rc::new(StubImg {
                        size_state: RenderImageSizeState::default(),
                        identity: Rc::new(()),
                        width,
                        height,
                    }),
                }))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let ore: OreContextHandle = Rc::new(RefCell::new(SimpleOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            next_id: 1,
        }));
        let mut factory = SimpleFactory {
            inner: NullFactory::new(),
            ore,
        };
        let mut cache = Scene3dGpuCache::new();
        let mut state = Scene3dSurfaceState::default();

        // Frame 0: 8 distinct 4 MiB dynamic instance streams (32 MiB retained in `instance_vbs`).
        let small_vb = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let small_ib = [0u8; 12];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let streams: Vec<Vec<u8>> = (0..8)
            .map(|i| vec![(i + 1) as u8; 4 * 1024 * 1024])
            .collect();
        let draws_f0: Vec<Scene3dPassDraw<'_>> = streams
            .iter()
            .map(|s| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &small_vb,
                    index_bytes: &small_ib,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::AlphaBlend,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: Some(s.as_slice()),
                instance_cache_key: None,
                instance_count: (s.len() / SCENE3D_INSTANCE_STRIDE as usize) as u32,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        let params_f0 = Scene3dPassParams {
            pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
            shadow_shader_rstb: nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
            assets: &[],
            draws: &draws_f0,
            width: 64,
            height: 64,
            clear_color: [0.0, 0.0, 0.0, 1.0],
            directional_shadow: false,
            contact_shadow_image: None,
            sample_count: 1,
        };
        cache
            .execute_pass(&mut factory, &mut state, &params_f0)
            .expect("frame 0 fits inside 64 MiB");
        assert_eq!(state.instance_vbs.len(), 8);

        // Frame 1: drops dynamic streams to 0 and uploads a 50 MiB procedural mesh.
        // Without reclaiming retained `instance_vbs` tail slots (32 + 50 = 82 MiB > 64 MiB),
        // retained memory would overflow 64 MiB; pressure reclaim must trim idle tails!
        let big_vb = vec![0u8; 50 * 1024 * 1024];
        let draws_f1 = [Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ProceduralMesh {
                mesh_id: 2,
                revision: 1,
                vertex_bytes: &big_vb,
                index_bytes: &small_ib,
                index_count: 3,
            },
            ubo_bytes: &ubo,
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided: false,
            mirrored: false,
            cast_shadow: false,
            sort_depth: 1.0,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: None,
            texture_asset_id: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        }];
        let params_f1 = Scene3dPassParams {
            pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
            shadow_shader_rstb: nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
            assets: &[],
            draws: &draws_f1,
            width: 64,
            height: 64,
            clear_color: [0.0, 0.0, 0.0, 1.0],
            directional_shadow: false,
            contact_shadow_image: None,
            sample_count: 1,
        };
        cache
            .execute_pass(&mut factory, &mut state, &params_f1)
            .expect("pressure reclaim must trim idle pool tails and fit within 64 MiB");
        let retained_inst_bytes: u64 = state
            .instance_vbs
            .iter()
            .filter_map(|s| s.as_ref().map(|(_, cap)| u64::from(*cap)))
            .sum();
        assert!(
            state.instance_vbs.len() < 8 && retained_inst_bytes <= 14 * 1024 * 1024,
            "idle instance_vbs tail slots must be reclaimed under 64 MiB pressure (len={}, bytes={retained_inst_bytes})",
            state.instance_vbs.len()
        );
    }

    #[test]
    fn shared_asset_eviction_releases_idle_surface_bind_groups_and_transient_wrap_failure_recovers()
    {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, RawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderImageSizeState,
            RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::context::{Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredBuffer, DeferredSampler,
            DeferredTexture, DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BufferDesc, Features,
            PipelineDesc, RenderPassDesc, SamplerDesc, ShaderModuleDesc, StageVisibility,
            TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::ffi::c_void;

        #[derive(Clone)]
        struct StubImg {
            size_state: RenderImageSizeState,
            identity: Rc<()>,
            width: u32,
            height: u32,
            tex_ptr: usize,
        }
        impl StubImg {
            fn new(tex_ptr: usize) -> Self {
                Self {
                    size_state: RenderImageSizeState::default(),
                    identity: Rc::new(()),
                    width: 16,
                    height: 16,
                    tex_ptr,
                }
            }
        }
        impl RenderImage for StubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size_state
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.identity) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(self.clone())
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
            fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
                Some(nux_ore_metal::context::CanvasTextureInfo {
                    canvas: std::ptr::null_mut(),
                    texture: self.tex_ptr as *mut c_void,
                    width: self.width,
                    height: self.height,
                    owner: None,
                })
            }
        }
        struct StubCvs {
            width: u32,
            height: u32,
            image: Rc<dyn RenderImage>,
        }
        impl RenderCanvas for StubCvs {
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
        struct FlakyWrapOre {
            base: Context,
            next_id: u32,
            is_recording: bool,
            fail_wrap_rive_texture: bool,
            wrap_attempts: usize,
            bg1_allocs: usize,
        }
        impl FlakyWrapOre {
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        impl ContextApi for FlakyWrapOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                self.is_recording
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        DeferredBuffer::new(h, g, None, None, desc.size, desc.usage),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                let (h, g) = self.alloc();
                if desc.label == Some("nux.scene3d.bg1") {
                    self.bg1_allocs += 1;
                }
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                if !self.is_recording {
                    return None;
                }
                struct NoopPass;
                impl nux_ore_metal::context::ActiveRenderPass for NoopPass {
                    fn isFinished(&self) -> bool {
                        true
                    }
                    fn finish(&self) {}
                }
                impl RenderPassApi for NoopPass {
                    fn asAny(&self) -> &dyn Any {
                        self
                    }
                    fn asAnyMut(&mut self) -> &mut dyn Any {
                        self
                    }
                    fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                        self
                    }
                    fn activeToken(
                        &self,
                    ) -> std::rc::Weak<dyn nux_ore_metal::context::ActiveRenderPass> {
                        std::rc::Weak::<NoopPass>::new()
                            as std::rc::Weak<dyn nux_ore_metal::context::ActiveRenderPass>
                    }
                    fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
                    fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
                    fn setIndexBuffer(
                        &mut self,
                        _: Option<&AnyResourceHandle>,
                        _: IndexFormat,
                        _: u32,
                    ) {
                    }
                    fn setBindGroup(
                        &mut self,
                        _: u32,
                        _: Option<&AnyResourceHandle>,
                        _: Option<&[u32]>,
                        _: u32,
                    ) {
                    }
                    fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
                    fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
                    fn setStencilReference(&mut self, _: u32) {}
                    fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
                    fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
                    fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {}
                    fn finish(&mut self) {}
                    fn validate(&self) {}
                }
                Some(Box::new(NoopPass))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
                self.wrap_attempts += 1;
                if self.fail_wrap_rive_texture {
                    return None;
                }
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn recordWrapCanvasImage(
                &mut self,
                _: nux_ore_metal::context::CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn recordWrapForeignImageView(
                &mut self,
                _: nux_ore_metal::context::CanvasImageInfo,
            ) -> Option<AnyResourceHandle> {
                self.wrap_attempts += 1;
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
        }
        struct FlakyFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for FlakyFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                Ok(Box::new(StubCvs {
                    width,
                    height,
                    image: Rc::new(StubImg::new(1)),
                }))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let spy = Rc::new(RefCell::new(FlakyWrapOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            next_id: 1,
            is_recording: false,
            fail_wrap_rive_texture: true,
            wrap_attempts: 0,
            bg1_allocs: 0,
        }));
        let ore: OreContextHandle = spy.clone();
        let mut factory = FlakyFactory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
        };
        let shared = SharedModel3dAssetCache::new();
        let mut cache = Scene3dGpuCache::new_with_shared_assets(shared.clone());
        let mut model_cache = crate::Model3dGpuCache::new_with_shared_assets(shared);
        let mut idle_surface = Scene3dSurfaceState::default();

        // Install custom material 55 with Group 1 texture binding 1.
        let mut compiled = compile_scene3d_pbr_pipelines(
            &ore,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
        )
        .expect("compile custom test material");
        let entries = [
            BindGroupLayoutEntry {
                binding: 1,
                kind: BindingKind::sampledTexture,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 9,
                kind: BindingKind::sampler,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
        ];
        compiled.non_instanced.group1_layout = spy.borrow_mut().makeBindGroupLayout(
            &BindGroupLayoutDesc {
                groupIndex: 1,
                entries: Some(&entries),
                entryCount: entries.len() as u32,
                label: Some("test.group1.tex"),
            },
        );
        cache.custom_materials.insert((55, 1), compiled);

        let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let rgba = [255u8; 4];
        let prims = [Model3dMeshPrimitiveData {
            vertex_bytes: &verts,
            index_bytes: &indices,
            index_count: 3,
            deform: None,
        }];
        let imgs = [Model3dImageData {
            width: 1,
            height: 1,
            rgba_pixels: &rgba,
        }];
        let texs = [Model3dTextureData {
            image_index: 0,
            sampler: Model3dSamplerSpec::default(),
        }];
        let assets = [Scene3dAssetUpload {
            asset_id: 700,
            primitives: &prims,
            images: &imgs,
            textures: &texs,
        }];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let iface = ShaderInterface {
            hook_kind: crate::nxif::ShaderHookKind::Material3d,
            geometry: crate::nxif::ShaderGeometryKind::Quad,
            reads: crate::nxif::ShaderReadFlags::default(),
            material_flags: crate::nxif::Material3dFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
        };
        let user_img = StubImg::new(0x5005);
        let tex_bindings = [ShaderHookTextureBinding {
            binding: 1,
            image: &user_img,
        }];
        let draws = [Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ModelPrimitive {
                asset_id: 700,
                primitive_index: 0,
                dynamic_vertex_bytes: None,
                dynamic_vertex_revision: None,
                deform_ubo_bytes: None,
            },
            ubo_bytes: &ubo,
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided: false,
            mirrored: false,
            cast_shadow: true,
            sort_depth: 1.0,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: Some(Scene3dMaterialShader {
                asset_id: 55,
                artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                provenance: None,
                interface: &iface,
                inputs_ubo: &[],
                user_textures: &tex_bindings,
                allow_user_texture_cache: true,
            }),
            texture_asset_id: Some(700),
            base_color_texture: Some(0),
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        }];
        let params = Scene3dPassParams {
            pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
            shadow_shader_rstb: nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
            assets: &assets,
            draws: &draws,
            width: 32,
            height: 32,
            clear_color: [0.0, 0.0, 0.0, 1.0],
            directional_shadow: true,
            contact_shadow_image: None,
            sample_count: 1,
        };

        // Frame 0: wrap_image_for_sampling fails transiently -> fallback bg1 is NOT cached!
        cache
            .execute_pass(&mut factory, &mut idle_surface, &params)
            .expect("frame 0 with transient wrap failure");
        assert_eq!(spy.borrow().wrap_attempts, 1);
        assert_eq!(spy.borrow().bg1_allocs, 1);
        assert!(
            idle_surface.cached_bg1.is_empty(),
            "fallback bind group after texture wrap failure must not be cached"
        );
        assert!(
            !idle_surface.model_bg_cache.0.borrow().cached_bg0.is_empty()
                && !idle_surface
                    .model_bg_cache
                    .0
                    .borrow()
                    .cached_shadow_bgs
                    .is_empty(),
            "Group 0 and shadow bind groups should be populated after frame 0"
        );

        // Frame 1: transient wrap failure clears -> retries wrapping and caches the valid bg1!
        spy.borrow_mut().fail_wrap_rive_texture = false;
        cache
            .execute_pass(&mut factory, &mut idle_surface, &params)
            .expect("frame 1 recovers wrapped user texture");
        assert_eq!(spy.borrow().wrap_attempts, 2);
        assert_eq!(spy.borrow().bg1_allocs, 2);
        assert_eq!(idle_surface.cached_bg1.len(), 1);

        // Frame 2: steady warm hit -> 0 wraps, 0 bg1 allocs!
        cache
            .execute_pass(&mut factory, &mut idle_surface, &params)
            .expect("frame 2 hits cached bg1");
        assert_eq!(spy.borrow().wrap_attempts, 2);
        assert_eq!(spy.borrow().bg1_allocs, 2);

        // Clearing user-texture bind groups (called synchronously when the image
        // registry unregisters/replaces an asset) immediately releases retained
        // `RenderImage`s and wrapped GPU views even while the surface is idle!
        idle_surface.clear_user_texture_bind_groups();
        assert!(
            idle_surface.cached_bg1.is_empty(),
            "clear_user_texture_bind_groups must drop image-retaining Group 1 entries synchronously"
        );

        // Evicting shared model asset 700 (even via a sibling `Model3dGpuCache` while
        // `idle_surface` NEVER executes another pass!) MUST synchronously clear
        // `idle_surface`'s cached Group 0 and shadow bind groups so model textures are
        // never pinned past eviction!
        model_cache.invalidate_asset(700);
        assert!(
            idle_surface.model_bg_cache.0.borrow().cached_bg0.is_empty(),
            "idle surface Group 0 bind groups must clear synchronously on shared model eviction"
        );
        assert!(
            idle_surface
                .model_bg_cache
                .0
                .borrow()
                .cached_shadow_bgs
                .is_empty(),
            "idle surface shadow bind groups must clear synchronously on shared model eviction"
        );

        // Deferred recording (`ctx.isRecording() == true`):
        // 1. User-texture Group 1 bind groups MUST NOT be cached (so an image that was
        //    unbacked on replay isn't pinned to a skipped DeferredBindGroup on future frames).
        // 2. UBO-only / textureless Group 1 bind groups STILL cache cleanly (0 allocs on warm frames).
        spy.borrow_mut().is_recording = true;
        spy.borrow_mut().wrap_attempts = 0;
        spy.borrow_mut().bg1_allocs = 0;
        cache
            .execute_pass(&mut factory, &mut idle_surface, &params)
            .expect("deferred frame 0 with user texture");
        cache
            .execute_pass(&mut factory, &mut idle_surface, &params)
            .expect("deferred frame 1 with user texture");
        assert_eq!(
            spy.borrow().wrap_attempts,
            2,
            "deferred recording must re-record user-texture wraps every frame"
        );
        assert_eq!(
            spy.borrow().bg1_allocs,
            2,
            "deferred recording must not cache user-texture Group 1 bind groups"
        );
        assert!(
            idle_surface.cached_bg1.is_empty(),
            "deferred recording must leave cached_bg1 empty for user-texture materials"
        );

        let draws_no_user_tex = [Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ModelPrimitive {
                asset_id: 700,
                primitive_index: 0,
                dynamic_vertex_bytes: None,
                dynamic_vertex_revision: None,
                deform_ubo_bytes: None,
            },
            ubo_bytes: &ubo,
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided: false,
            mirrored: false,
            cast_shadow: true,
            sort_depth: 1.0,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: Some(Scene3dMaterialShader {
                asset_id: 55,
                artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                provenance: None,
                interface: &iface,
                inputs_ubo: &[],
                user_textures: &[],
                allow_user_texture_cache: true,
            }),
            texture_asset_id: Some(700),
            base_color_texture: Some(0),
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        }];
        let params_no_user_tex = Scene3dPassParams {
            pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
            shadow_shader_rstb: nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
            assets: &assets,
            draws: &draws_no_user_tex,
            width: 32,
            height: 32,
            clear_color: [0.0, 0.0, 0.0, 1.0],
            directional_shadow: true,
            contact_shadow_image: None,
            sample_count: 1,
        };
        spy.borrow_mut().bg1_allocs = 0;
        cache
            .execute_pass(&mut factory, &mut idle_surface, &params_no_user_tex)
            .expect("deferred frame 0 without user textures");
        assert_eq!(spy.borrow().bg1_allocs, 1);
        cache
            .execute_pass(&mut factory, &mut idle_surface, &params_no_user_tex)
            .expect("deferred frame 1 without user textures");
        assert_eq!(
            spy.borrow().bg1_allocs,
            1,
            "UBO-only / textureless Material3D Group 1 must still cache on deferred recording contexts"
        );
    }

    #[test]
    fn deferred_cached_bg1_reuses_committed_immutable_textures_and_invalidates_cleanly() {
        use crate::{
            ColorInt, DeferredCanvasHost, DeferredCanvasHostHandle, FillRule, ImageDecodeError,
            NullFactory, RawPath, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderCanvas,
            RenderCanvasError, RenderCanvasFrame, RenderCanvasFrameMode, RenderImage,
            RenderImageSizeState, RenderPaint, RenderPath, RenderShader, Renderer,
        };
        use nux_ore_metal::context::{Context, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredBuffer, DeferredSampler,
            DeferredTexture, DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BufferDesc, Features,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, StageVisibility, TextureDesc,
            TextureViewDesc,
        };
        use std::any::Any;
        use std::ffi::c_void;

        #[derive(Clone)]
        struct DeferredStubImg {
            size_state: RenderImageSizeState,
            identity: Rc<()>,
            deferred_id: Option<u32>,
            deferred_gen: Option<u32>,
            immutable: bool,
            width: u32,
            height: u32,
        }
        impl DeferredStubImg {
            fn deferred_immutable(id: u32, generation: u32) -> Self {
                Self {
                    size_state: RenderImageSizeState::default(),
                    identity: Rc::new(()),
                    deferred_id: Some(id),
                    deferred_gen: Some(generation),
                    immutable: true,
                    width: 16,
                    height: 16,
                }
            }
            fn with_same_identity_bumped_gen(&self, generation: u32) -> Self {
                Self {
                    size_state: RenderImageSizeState::default(),
                    identity: Rc::clone(&self.identity),
                    deferred_id: self.deferred_id,
                    deferred_gen: Some(generation),
                    immutable: self.immutable,
                    width: self.width,
                    height: self.height,
                }
            }
            fn mutable_canvas() -> Self {
                Self {
                    size_state: RenderImageSizeState::default(),
                    identity: Rc::new(()),
                    deferred_id: None,
                    deferred_gen: None,
                    immutable: false,
                    width: 16,
                    height: 16,
                }
            }
        }
        impl RenderImage for DeferredStubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.size_state
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.identity) as usize
            }
            fn deferred_image_id(&self) -> Option<u32> {
                self.deferred_id
            }
            fn deferred_image_generation(&self) -> Option<u32> {
                self.deferred_gen
            }
            fn has_immutable_content(&self) -> bool {
                self.immutable
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(self.clone())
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

        struct StubCvs {
            width: u32,
            height: u32,
            image: Rc<dyn RenderImage>,
        }
        impl RenderCanvas for StubCvs {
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

        struct TokenHost {
            token: Option<Arc<DeferredFrameCommitToken>>,
        }
        impl DeferredCanvasHost for TokenHost {
            fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
                Some(Rc::new(RefCell::new(Box::new(StubCvs {
                    width: w,
                    height: h,
                    image: Rc::new(DeferredStubImg::mutable_canvas()),
                }))))
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
            fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
                self.token.clone()
            }
        }

        struct RecordingOreSpy {
            next_id: u32,
            wrap_image_calls: usize,
            wrap_foreign_calls: usize,
            bg1_allocs: usize,
        }
        impl RecordingOreSpy {
            fn new() -> Self {
                Self {
                    next_id: 1,
                    wrap_image_calls: 0,
                    wrap_foreign_calls: 0,
                    bg1_allocs: 0,
                }
            }
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        struct CountingPass {
            binds: Rc<RefCell<usize>>,
        }
        impl nux_ore_metal::context::ActiveRenderPass for CountingPass {
            fn isFinished(&self) -> bool {
                true
            }
            fn finish(&self) {}
        }
        impl RenderPassApi for CountingPass {
            fn asAny(&self) -> &dyn Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn nux_ore_metal::context::ActiveRenderPass> {
                std::rc::Weak::<CountingPass>::new()
                    as std::rc::Weak<dyn nux_ore_metal::context::ActiveRenderPass>
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
            fn setBindGroup(
                &mut self,
                group_index: u32,
                bg: Option<&AnyResourceHandle>,
                _: Option<&[u32]>,
                _: u32,
            ) {
                if group_index == 1 && bg.is_some() {
                    *self.binds.borrow_mut() += 1;
                }
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {}
            fn finish(&mut self) {}
            fn validate(&self) {}
        }

        struct RecordingOreWithPass {
            base: Context,
            spy: Rc<RefCell<RecordingOreSpy>>,
            binds: Rc<RefCell<usize>>,
        }
        impl ContextApi for RecordingOreWithPass {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                true
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.spy.borrow_mut().alloc();
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        DeferredBuffer::new(h, g, None, None, desc.size, desc.usage),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.spy.borrow_mut().alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.spy.borrow_mut().alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.spy.borrow_mut().alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.spy.borrow_mut().alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                let mut spy = self.spy.borrow_mut();
                let (h, g) = spy.alloc();
                if desc.label == Some("nux.scene3d.bg1") {
                    spy.bg1_allocs += 1;
                }
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(CountingPass {
                    binds: Rc::clone(&self.binds),
                }))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.spy.borrow_mut().alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
                panic!("recording context must use deferred wrap helpers")
            }
            fn recordWrapCanvasImage(
                &mut self,
                _: nux_ore_metal::context::CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.spy.borrow_mut().alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn recordWrapImageView(
                &mut self,
                _: u32,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                let mut spy = self.spy.borrow_mut();
                spy.wrap_image_calls += 1;
                let (h, g) = spy.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn recordWrapForeignImageView(
                &mut self,
                _: nux_ore_metal::context::CanvasImageInfo,
            ) -> Option<AnyResourceHandle> {
                let mut spy = self.spy.borrow_mut();
                spy.wrap_foreign_calls += 1;
                let (h, g) = spy.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
        }

        struct RecordingFactory {
            inner: NullFactory,
            ore: OreContextHandle,
            host: Rc<RefCell<TokenHost>>,
        }
        impl Factory for RecordingFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
                Some(self.host.clone())
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                Ok(Box::new(StubCvs {
                    width,
                    height,
                    image: Rc::new(DeferredStubImg::mutable_canvas()),
                }))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let spy = Rc::new(RefCell::new(RecordingOreSpy::new()));
        let binds = Rc::new(RefCell::new(0usize));
        let ore: OreContextHandle = Rc::new(RefCell::new(RecordingOreWithPass {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            spy: Rc::clone(&spy),
            binds: Rc::clone(&binds),
        }));
        let host = Rc::new(RefCell::new(TokenHost { token: None }));
        let mut factory = RecordingFactory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
            host: Rc::clone(&host),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut surface = Scene3dSurfaceState::default();

        let install_custom_mat = |cache: &mut Scene3dGpuCache, ore: &OreContextHandle| {
            let mut compiled = compile_scene3d_pbr_pipelines(
                ore,
                nux_model3d::RAW_SCENE3D_PBR_RSTB,
                GpuCanvasShaderProfile::WebGpu,
                TextureFormat::rgba8unorm,
                1,
            )
            .expect("compile custom test material");
            let entries = [
                BindGroupLayoutEntry {
                    binding: 1,
                    kind: BindingKind::sampledTexture,
                    visibility: StageVisibility {
                        mask: StageVisibility::kFragment,
                    },
                    ..BindGroupLayoutEntry::default()
                },
                BindGroupLayoutEntry {
                    binding: 9,
                    kind: BindingKind::sampler,
                    visibility: StageVisibility {
                        mask: StageVisibility::kFragment,
                    },
                    ..BindGroupLayoutEntry::default()
                },
            ];
            compiled.non_instanced.group1_layout = ore.borrow_mut().makeBindGroupLayout(
                &BindGroupLayoutDesc {
                    groupIndex: 1,
                    entries: Some(&entries),
                    entryCount: entries.len() as u32,
                    label: Some("test.deferred.group1.tex"),
                },
            );
            cache.custom_materials.insert((88, 1), compiled);
        };
        install_custom_mat(&mut cache, &ore);

        let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let iface = ShaderInterface {
            hook_kind: crate::nxif::ShaderHookKind::Material3d,
            geometry: crate::nxif::ShaderGeometryKind::Quad,
            reads: crate::nxif::ShaderReadFlags::default(),
            material_flags: crate::nxif::Material3dFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
        };

        let run_draw = |cache: &mut Scene3dGpuCache,
                        factory: &mut RecordingFactory,
                        surface: &mut Scene3dSurfaceState,
                        img: &dyn RenderImage,
                        resolved_geometry: bool| {
            let tex_bindings = [ShaderHookTextureBinding {
                binding: 1,
                image: img,
            }];
            let geometry = if resolved_geometry {
                Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                }
            } else {
                Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 9999,
                    primitive_index: 0,
                    dynamic_vertex_bytes: None,
                    dynamic_vertex_revision: None,
                    deform_ubo_bytes: None,
                }
            };
            let draws = [Scene3dPassDraw {
                geometry,
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: Some(Scene3dMaterialShader {
                    asset_id: 88,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    interface: &iface,
                    inputs_ubo: &[],
                    user_textures: &tex_bindings,
                    allow_user_texture_cache: true,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            }];
            let params = Scene3dPassParams {
                pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                shadow_shader_rstb: &[],
                assets: &[],
                draws: &draws,
                width: 32,
                height: 32,
                clear_color: [0.0, 0.0, 0.0, 1.0],
                directional_shadow: false,
                contact_shadow_image: None,
                sample_count: 1,
            };
            cache
                .execute_pass(factory, surface, &params)
                .expect("deferred execute_pass")
        };

        let img_a = DeferredStubImg::deferred_immutable(10, 1);

        // 1. Skipped draw (unresolved geometry) never poisons `cached_bg1`, even
        //    if the frame commits (`token = true`), because `setBindGroup(1)` never ran!
        let tok_skip = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().token = Some(Arc::clone(&tok_skip));
        run_draw(&mut cache, &mut factory, &mut surface, &img_a, false);
        tok_skip.mark_committed();
        assert_eq!(*binds.borrow(), 0);
        assert!(
            surface.cached_bg1.is_empty(),
            "unbound draw must never populate cached_bg1 on deferred contexts"
        );

        // 2. Frame 0 with backed immutable deferred texture: wraps once, allocates 1 bg1,
        //    and reuses it within the same recording frame before commit.
        spy.borrow_mut().wrap_image_calls = 0;
        spy.borrow_mut().bg1_allocs = 0;
        let tok_f0 = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().token = Some(Arc::clone(&tok_f0));
        run_draw(&mut cache, &mut factory, &mut surface, &img_a, true);
        assert_eq!(spy.borrow().wrap_image_calls, 1);
        assert_eq!(spy.borrow().bg1_allocs, 1);
        assert_eq!(surface.cached_bg1.len(), 1);
        // Same-frame second execution reuses the in-frame Group 1 entry cleanly.
        run_draw(&mut cache, &mut factory, &mut surface, &img_a, true);
        assert_eq!(spy.borrow().wrap_image_calls, 1);
        assert_eq!(spy.borrow().bg1_allocs, 1);

        // 3. Uncommitted Frame 0 (e.g. unbacked texture at replay time or abandoned frame):
        //    next frame MUST evict the uncommitted entry and re-record cleanly!
        let tok_f1 = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().token = Some(Arc::clone(&tok_f1));
        run_draw(&mut cache, &mut factory, &mut surface, &img_a, true);
        assert_eq!(
            spy.borrow().wrap_image_calls,
            2,
            "uncommitted deferred bg1 entry must be evicted and re-wrapped on next frame"
        );
        assert_eq!(
            spy.borrow().bg1_allocs,
            2,
            "uncommitted deferred bg1 entry must rebuild BindGroup on next frame"
        );

        // 4. Commit Frame 1 (`tok_f1 = true`) -> warm Frames 2 & 3 hit `cached_bg1` with
        //    ZERO wrap calls and ZERO BindGroup allocations!
        tok_f1.mark_committed();
        for _ in 0..3 {
            let tok_warm = Arc::new(DeferredFrameCommitToken::new_pending());
            host.borrow_mut().token = Some(Arc::clone(&tok_warm));
            run_draw(&mut cache, &mut factory, &mut surface, &img_a, true);
            tok_warm.mark_committed();
        }
        assert_eq!(
            spy.borrow().wrap_image_calls,
            2,
            "warm deferred frames with committed immutable texture must do 0 image wraps"
        );
        assert_eq!(
            spy.borrow().bg1_allocs,
            2,
            "warm deferred frames with committed immutable texture must do 0 bg1 allocs"
        );

        // 5. Async failure flipping creation token back to `false` invalidates cleanly!
        tok_f1.mark_abandoned();
        let tok_f5 = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().token = Some(Arc::clone(&tok_f5));
        run_draw(&mut cache, &mut factory, &mut surface, &img_a, true);
        tok_f5.mark_committed();
        assert_eq!(spy.borrow().wrap_image_calls, 3);
        assert_eq!(spy.borrow().bg1_allocs, 3);

        // 6. Generation bump on same `(image_identity, deferred_id)` misses cleanly (zero ABA)!
        let img_a_gen2 = img_a.with_same_identity_bumped_gen(2);
        let tok_gen2 = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().token = Some(Arc::clone(&tok_gen2));
        run_draw(&mut cache, &mut factory, &mut surface, &img_a_gen2, true);
        tok_gen2.mark_committed();
        assert_eq!(
            spy.borrow().wrap_image_calls,
            4,
            "deferred image generation bump must invalidate cached_bg1"
        );
        assert_eq!(spy.borrow().bg1_allocs, 4);

        // 7. Mutable (`!has_immutable_content()`) texture on deferred context is NEVER cached!
        let mutable_canvas_img = DeferredStubImg::mutable_canvas();
        for _ in 0..2 {
            let tok_mut = Arc::new(DeferredFrameCommitToken::new_pending());
            host.borrow_mut().token = Some(Arc::clone(&tok_mut));
            run_draw(
                &mut cache,
                &mut factory,
                &mut surface,
                &mutable_canvas_img,
                true,
            );
            tok_mut.mark_committed();
        }
        assert_eq!(
            spy.borrow().wrap_foreign_calls,
            2,
            "mutable deferred textures must never cache across frames"
        );
        assert_eq!(spy.borrow().bg1_allocs, 6);
        assert!(
            surface
                .cached_bg1
                .iter()
                .all(|e| e._retained_images.is_empty()),
            "switching to mutable deferred texture must drop image-retaining cached_bg1 entries"
        );

        // 8. Bounded surface-wide LRU (`MAX_CACHED_BG1_ENTRIES`) and session-change invalidation!
        for i in 0..(MAX_CACHED_BG1_ENTRIES as u32 + 4) {
            let img = DeferredStubImg::deferred_immutable(100 + i, 1);
            let tok = Arc::new(DeferredFrameCommitToken::new_pending());
            host.borrow_mut().token = Some(Arc::clone(&tok));
            run_draw(&mut cache, &mut factory, &mut surface, &img, true);
            tok.mark_committed();
            assert!(
                surface.cached_bg1.len() <= MAX_CACHED_BG1_ENTRIES,
                "cached_bg1 must remain bounded by MAX_CACHED_BG1_ENTRIES"
            );
        }
        assert!(
            surface.cached_bg1.len() <= MAX_CACHED_BG1_ENTRIES,
            "cached_bg1 must never exceed MAX_CACHED_BG1_ENTRIES"
        );

        // New ORE context (session switch) clears `cached_bg1` completely.
        let new_ore: OreContextHandle = Rc::new(RefCell::new(RecordingOreWithPass {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            spy: Rc::new(RefCell::new(RecordingOreSpy::new())),
            binds: Rc::new(RefCell::new(0)),
        }));
        cache.clear();
        install_custom_mat(&mut cache, &new_ore);
        factory.ore = Rc::clone(&new_ore);
        let tok_new = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().token = Some(Arc::clone(&tok_new));
        run_draw(&mut cache, &mut factory, &mut surface, &img_a, true);
        tok_new.mark_committed();
        assert_eq!(
            surface.cached_bg1.len(),
            1,
            "new deferred ORE session must clear prior session cached_bg1 entries"
        );
    }

    #[test]
    fn dynamic_ubo_slab_ring_handles_250_draws_zero_warm_allocs_no_aliasing_and_no_clobber() {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, RawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderImageSizeState,
            RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::bind_group::validateSetBindGroup;
        use nux_ore_metal::bind_group_layout::validateBindGroupDesc;
        use nux_ore_metal::buffer::{Buffer, BufferApi, BufferUpdateError};
        use nux_ore_metal::context::{ActiveRenderPass, Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::{GPUResource, GpuResourcePayload, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredSampler, DeferredTexture,
            DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BufferDesc, Features,
            PipelineDesc, RenderPassDesc, SamplerDesc, ShaderModuleDesc, StageVisibility,
            TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::ffi::c_void;

        #[repr(C)]
        struct BackingBuffer {
            base: Buffer,
            id: u32,
            bytes: Rc<RefCell<Vec<u8>>>,
        }
        unsafe impl GpuResourcePayload for BackingBuffer {
            fn gpu_resource(&self) -> &GPUResource {
                self.base.gpu_resource()
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                self.base.gpu_resource_mut()
            }
        }
        impl BufferApi for BackingBuffer {
            fn size(&self) -> u32 {
                self.base.size()
            }
            fn usage(&self) -> BufferUsage {
                self.base.usage()
            }
            fn update(
                &self,
                data: &[u8],
                size: u32,
                offset: u32,
            ) -> Result<(), BufferUpdateError> {
                let end = offset
                    .checked_add(size)
                    .ok_or(BufferUpdateError::RangeOverflow)?;
                if end > self.base.size() {
                    return Err(BufferUpdateError::RangeOutOfBounds);
                }
                let src = data
                    .get(..size as usize)
                    .ok_or(BufferUpdateError::SourceTooShort)?;
                let mut dst = self.bytes.borrow_mut();
                dst[offset as usize..end as usize].copy_from_slice(src);
                Ok(())
            }
        }

        #[derive(Clone)]
        struct RecordedGroupUbo {
            buf_id: u32,
            bytes: Rc<RefCell<Vec<u8>>>,
            base_offset: u32,
            bound_size: u32,
        }

        #[derive(Clone)]
        struct RecordedDrawUniform {
            pass_label: String,
            bg0_buf_id: u32,
            bg0_dyn_offset: u32,
            bg0_bytes: Vec<u8>,
            bg1_buf_id: Option<u32>,
            bg1_dyn_offset: Option<u32>,
            bg1_bytes: Option<Vec<u8>>,
        }

        struct StubImg(RenderImageSizeState, Rc<()>, u32, u32);
        impl RenderImage for StubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.0
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.1) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self(
                    RenderImageSizeState::default(),
                    Rc::clone(&self.1),
                    self.2,
                    self.3,
                ))
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn width(&self) -> u32 {
                self.2
            }
            fn height(&self) -> u32 {
                self.3
            }
        }
        struct StubCanvas(u32, u32, Rc<dyn RenderImage>);
        impl RenderCanvas for StubCanvas {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.2)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
        }

        struct DummyToken;
        impl ActiveRenderPass for DummyToken {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }

        struct ValidatingPass {
            pass_label: String,
            alignment: u32,
            bg_ubos: Rc<RefCell<HashMap<usize, RecordedGroupUbo>>>,
            draws: Rc<RefCell<Vec<RecordedDrawUniform>>>,
            cur_bg0: Option<(RecordedGroupUbo, u32)>,
            cur_bg1: Option<(RecordedGroupUbo, u32)>,
        }
        impl RenderPassApi for ValidatingPass {
            fn asAny(&self) -> &dyn Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<DummyToken>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
            fn setBindGroup(
                &mut self,
                group_index: u32,
                bind_group: Option<&AnyResourceHandle>,
                dynamic_offsets: Option<&[u32]>,
                dynamic_offset_count: u32,
            ) {
                let bg = bind_group.expect("non-null bind group");
                let mut err = String::new();
                assert!(
                    validateSetBindGroup(
                        group_index,
                        bg.bindGroupBase(),
                        dynamic_offsets,
                        dynamic_offset_count,
                        self.alignment,
                        Some(&mut err),
                    ),
                    "validateSetBindGroup failed for group {group_index}: {err}"
                );
                let dyn_off = if dynamic_offset_count > 0 {
                    dynamic_offsets.expect("dynamic offsets")[0]
                } else {
                    0
                };
                if let Some(ubo) = self
                    .bg_ubos
                    .borrow()
                    .get(&bg.allocation_identity())
                    .cloned()
                {
                    if group_index == 0 {
                        self.cur_bg0 = Some((ubo, dyn_off));
                    } else if group_index == 1 {
                        self.cur_bg1 = Some((ubo, dyn_off));
                    }
                }
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {
                let (bg0, off0) = self.cur_bg0.as_ref().expect("group 0 must be bound");
                let start0 = (bg0.base_offset + *off0) as usize;
                let end0 = start0 + bg0.bound_size as usize;
                let bg0_bytes = bg0.bytes.borrow()[start0..end0].to_vec();
                let (bg1_buf_id, bg1_dyn_offset, bg1_bytes) =
                    if let Some((bg1, off1)) = self.cur_bg1.as_ref() {
                        let start1 = (bg1.base_offset + *off1) as usize;
                        let end1 = start1 + bg1.bound_size as usize;
                        (
                            Some(bg1.buf_id),
                            Some(*off1),
                            Some(bg1.bytes.borrow()[start1..end1].to_vec()),
                        )
                    } else {
                        (None, None, None)
                    };
                self.draws.borrow_mut().push(RecordedDrawUniform {
                    pass_label: self.pass_label.clone(),
                    bg0_buf_id: bg0.buf_id,
                    bg0_dyn_offset: *off0,
                    bg0_bytes,
                    bg1_buf_id,
                    bg1_dyn_offset,
                    bg1_bytes,
                });
            }
            fn finish(&mut self) {}
            fn validate(&self) {}
        }

        struct ValidatingOre {
            base: Context,
            alignment: u32,
            next_id: u32,
            ubo_slab_allocs: Vec<(u32, u32)>,
            bg_allocs: Vec<String>,
            buffers_by_id: HashMap<u32, Rc<RefCell<Vec<u8>>>>,
            bg_ubos: Rc<RefCell<HashMap<usize, RecordedGroupUbo>>>,
            draws: Rc<RefCell<Vec<RecordedDrawUniform>>>,
        }
        impl ValidatingOre {
            fn new(min_ubo_align: u32) -> Self {
                let mut features = Features::default();
                features.minUniformBufferOffsetAlignment = min_ubo_align;
                Self {
                    base: nux_ore_metal::new_context_backend_base(features, None),
                    alignment: min_ubo_align,
                    next_id: 1,
                    ubo_slab_allocs: Vec::new(),
                    bg_allocs: Vec::new(),
                    buffers_by_id: HashMap::new(),
                    bg_ubos: Rc::new(RefCell::new(HashMap::new())),
                    draws: Rc::new(RefCell::new(Vec::new())),
                }
            }
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
            fn reset_frame_counters(&mut self) {
                self.ubo_slab_allocs.clear();
                self.bg_allocs.clear();
                self.draws.borrow_mut().clear();
            }
        }
        impl ContextApi for ValidatingOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                true
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let (id, _) = self.alloc();
                if desc.label == Some("nux.scene3d.ubo_slab") {
                    self.ubo_slab_allocs.push((id, desc.size));
                }
                let mut data = vec![0u8; desc.size as usize];
                if let Some(src) = desc.data {
                    let n = src.len().min(data.len());
                    data[..n].copy_from_slice(&src[..n]);
                }
                let bytes = Rc::new(RefCell::new(data));
                self.buffers_by_id.insert(id, Rc::clone(&bytes));
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        BackingBuffer {
                            base: nux_ore_metal::new_buffer_backend_base_without_manager(desc.size, desc.usage),
                            id,
                            bytes,
                        },
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                let mut err = String::new();
                assert!(
                    validateBindGroupDesc(desc, Some(&mut err)),
                    "validateBindGroupDesc failed for {:?}: {err}",
                    desc.label
                );
                let (h, g) = self.alloc();
                self.bg_allocs
                    .push(desc.label.unwrap_or("<unnamed>").to_owned());
                let bg =
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase();
                if let Some(ubo) = desc.ubos.first().filter(|_| desc.uboCount > 0)
                    && let Some(buf_handle) = ubo.buffer
                    && let Some(backing) = buf_handle.downcast_ref::<BackingBuffer>()
                {
                    let bound_size = if ubo.size > 0 {
                        ubo.size
                    } else {
                        backing.size() - ubo.offset
                    };
                    self.bg_ubos.borrow_mut().insert(
                        bg.allocation_identity(),
                        RecordedGroupUbo {
                            buf_id: backing.id,
                            bytes: Rc::clone(&backing.bytes),
                            base_offset: ubo.offset,
                            bound_size,
                        },
                    );
                }
                Some(bg)
            }
            fn beginRenderPass(
                &mut self,
                desc: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(ValidatingPass {
                    pass_label: desc.label.unwrap_or("").to_owned(),
                    alignment: self.alignment,
                    bg_ubos: Rc::clone(&self.bg_ubos),
                    draws: Rc::clone(&self.draws),
                    cur_bg0: None,
                    cur_bg1: None,
                }))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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

        struct ValidatingFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for ValidatingFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                let img: Rc<dyn RenderImage> = Rc::new(StubImg(
                    RenderImageSizeState::default(),
                    Rc::new(()),
                    width,
                    height,
                ));
                Ok(Box::new(StubCanvas(width, height, img)))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        // Test BOTH standard 256B alignment and stricter 512B hardware alignment!
        for align in [256u32, 512u32] {
            let spy = Rc::new(RefCell::new(ValidatingOre::new(align)));
            let ore: OreContextHandle = spy.clone();
            let mut factory = ValidatingFactory {
                inner: NullFactory::new(),
                ore: Rc::clone(&ore),
            };
            let mut cache = Scene3dGpuCache::new();
            let mut state = Scene3dSurfaceState::default();

            // Install custom material 77 with dynamic Group 1 binding 0 UBO (minBindingSize = 48).
            let mut custom = compile_scene3d_pbr_pipelines(
                &ore,
                nux_model3d::RAW_SCENE3D_PBR_RSTB,
                GpuCanvasShaderProfile::WebGpu,
                TextureFormat::rgba8unorm,
                1,
            )
            .expect("compile custom material");
            let g1_entries = [BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::uniformBuffer,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                hasDynamicOffset: true,
                minBindingSize: 48,
                ..BindGroupLayoutEntry::default()
            }];
            custom.non_instanced.group1_layout = spy.borrow_mut().makeBindGroupLayout(
                &BindGroupLayoutDesc {
                    groupIndex: 1,
                    entries: Some(&g1_entries),
                    entryCount: 1,
                    label: Some("test.dyn.group1"),
                },
            );
            cache.custom_materials.insert((77, 1), custom);

            let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
            let indices = [0u8; 12];
            let iface = ShaderInterface {
                hook_kind: crate::nxif::ShaderHookKind::Material3d,
                geometry: crate::nxif::ShaderGeometryKind::Quad,
                reads: crate::nxif::ShaderReadFlags::default(),
                material_flags: crate::nxif::Material3dFlags::default(),
                ubo_size: 48,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
            };

            const DRAW_COUNT: usize = 250;
            let mut prev_frame_snapshots: Vec<(u32, Vec<u8>)> = Vec::new();
            let mut total_slab_allocs = 0usize;

            for frame in 0..12u32 {
                let mut main_ubos = Vec::with_capacity(DRAW_COUNT);
                let mut shadow_ubos = Vec::with_capacity(DRAW_COUNT);
                let mut mat_ubos = Vec::with_capacity(DRAW_COUNT);
                for i in 0..DRAW_COUNT {
                    let mut u = [0u8; SCENE3D_UBO_BYTE_SIZE];
                    u[0..4].copy_from_slice(&frame.to_le_bytes());
                    u[4..8].copy_from_slice(&(i as u32).to_le_bytes());
                    u[SCENE3D_UBO_BYTE_SIZE - 4..].copy_from_slice(&(0xA500_0000u32 | i as u32).to_le_bytes());
                    main_ubos.push(u);

                    let mut su = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
                    su[0..4].copy_from_slice(&frame.to_le_bytes());
                    su[4..8].copy_from_slice(&(i as u32).to_le_bytes());
                    su[SCENE3D_SHADOW_UBO_BYTE_SIZE - 4..]
                        .copy_from_slice(&(0x5A00_0000u32 | i as u32).to_le_bytes());
                    shadow_ubos.push(su);

                    let mut mu = [0u8; 48];
                    mu[0..4].copy_from_slice(&frame.to_le_bytes());
                    mu[4..8].copy_from_slice(&(i as u32).to_le_bytes());
                    mu[44..48].copy_from_slice(&(0xC300_0000u32 | i as u32).to_le_bytes());
                    mat_ubos.push(mu);
                }
                let draws: Vec<Scene3dPassDraw<'_>> = (0..DRAW_COUNT)
                    .map(|i| Scene3dPassDraw {
                        geometry: Scene3dGeometryRef::ProceduralMesh {
                            mesh_id: 1,
                            revision: 1,
                            vertex_bytes: &verts,
                            index_bytes: &indices,
                            index_count: 3,
                        },
                        ubo_bytes: &main_ubos[i],
                        shadow_ubo_bytes: &shadow_ubos[i],
                        blend_mode: Scene3dBlendMode::Opaque,
                        double_sided: false,
                        mirrored: false,
                        cast_shadow: true,
                        sort_depth: i as f32,
                        instance_bytes: None,
                        instance_cache_key: None,
                        instance_count: 1,
                        custom_material: (i % 2 == 0).then(|| Scene3dMaterialShader {
                            asset_id: 77,
                            artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                            provenance: None,
                            interface: &iface,
                            inputs_ubo: &mat_ubos[i],
                            user_textures: &[],
                            allow_user_texture_cache: true,
                        }),
                        texture_asset_id: None,
                        base_color_texture: None,
                        metallic_roughness_texture: None,
                        emissive_texture: None,
                        normal_texture: None,
                        occlusion_texture: None,
                        use_contact_shadow_texture: false,
                    })
                    .collect();
                let params = Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                    assets: &[],
                    draws: &draws,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: true,
                    contact_shadow_image: None,
                    sample_count: 1,
                };

                spy.borrow_mut().reset_frame_counters();
                cache
                    .execute_pass(&mut factory, &mut state, &params)
                    .expect("multi-draw execute_pass must succeed");

                let s = spy.borrow();
                total_slab_allocs += s.ubo_slab_allocs.len();
                if (frame as usize) >= SCENE3D_UBO_RING_SLOTS {
                    assert!(
                        s.ubo_slab_allocs.is_empty(),
                        "align={align} frame={frame}: warm frames after ring warmup must allocate 0 UBO slabs: {:?}",
                        s.ubo_slab_allocs
                    );
                    assert!(
                        s.bg_allocs.is_empty(),
                        "align={align} frame={frame}: warm frames after ring warmup must allocate 0 BindGroups: {:?}",
                        s.bg_allocs
                    );
                }

                // Verify every single shadow draw and main draw read its exact own uniform bytes
                // at distinct aligned dynamic offsets (zero cross-draw aliasing!).
                let recorded = s.draws.borrow();
                let shadow_draws: Vec<&RecordedDrawUniform> = recorded
                    .iter()
                    .filter(|d| d.pass_label == SCENE3D_SHADOW_LABEL)
                    .collect();
                let main_draws: Vec<&RecordedDrawUniform> = recorded
                    .iter()
                    .filter(|d| d.pass_label == SCENE3D_LABEL)
                    .collect();
                assert_eq!(shadow_draws.len(), DRAW_COUNT);
                assert_eq!(main_draws.len(), DRAW_COUNT);

                let mut seen_offsets = std::collections::HashSet::new();
                for (i, d) in shadow_draws.iter().enumerate() {
                    assert_eq!(d.bg0_dyn_offset % align, 0);
                    assert!(seen_offsets.insert((d.bg0_buf_id, d.bg0_dyn_offset)));
                    assert_eq!(d.bg0_bytes.as_slice(), &shadow_ubos[i]);
                }
                for (i, d) in main_draws.iter().enumerate() {
                    assert_eq!(d.bg0_dyn_offset % align, 0);
                    assert!(seen_offsets.insert((d.bg0_buf_id, d.bg0_dyn_offset)));
                    assert_eq!(d.bg0_bytes.as_slice(), &main_ubos[i]);
                    if i % 2 == 0 {
                        let off1 = d.bg1_dyn_offset.expect("custom material dynamic offset");
                        let buf1 = d.bg1_buf_id.expect("custom material slab buffer");
                        assert_eq!(off1 % align, 0);
                        assert!(seen_offsets.insert((buf1, off1)));
                        assert_eq!(
                            d.bg1_bytes.as_deref(),
                            Some(mat_ubos[i].as_slice()),
                            "draw {i} custom material UBO must match exact draw bytes"
                        );
                    }
                }

                // Verify frames `N-1` and `N-2` still in flight were NOT clobbered by frame `N`!
                let cur_buf_id = main_draws[0].bg0_buf_id;
                for &(prev_buf_id, ref prev_bytes) in
                    prev_frame_snapshots.iter().rev().take(SCENE3D_UBO_RING_SLOTS - 1)
                {
                    assert_ne!(
                        cur_buf_id, prev_buf_id,
                        "frame {frame} must write to a different ring buffer than the prior {} frames",
                        SCENE3D_UBO_RING_SLOTS - 1
                    );
                    let live = s
                        .buffers_by_id
                        .get(&prev_buf_id)
                        .expect("prior ring buffer must still exist");
                    assert_eq!(
                        live.borrow().as_slice(),
                        prev_bytes.as_slice(),
                        "frame {frame} clobbered an in-flight prior frame's UBO slab buffer!"
                    );
                }
                let snap = s
                    .buffers_by_id
                    .get(&cur_buf_id)
                    .expect("current ring buffer")
                    .borrow()
                    .clone();
                prev_frame_snapshots.push((cur_buf_id, snap));
            }

            // O(1) steady-state UBO slab allocation: exactly 1 chunk per ring slot = 3 total!
            assert_eq!(
                total_slab_allocs, SCENE3D_UBO_RING_SLOTS,
                "align={align}: 250 draws x 12 frames must allocate only {SCENE3D_UBO_RING_SLOTS} UBO slab buffers total"
            );

            // Teardown releases every UBO slab buffer and cached bind group cleanly!
            state.release_targets();
            assert_eq!(state.ubo_slab_ring.total_chunk_count(), 0);
            assert_eq!(state.ubo_slab_ring.retained_bytes(), 0);
            assert!(state.ubo_slab_ring.staging.is_empty());
            assert!(state.model_bg_cache.0.borrow().cached_bg0.is_empty());
            assert!(state.model_bg_cache.0.borrow().cached_shadow_bgs.is_empty());
            assert!(state.cached_bg1.is_empty());
        }
    }

    #[test]
    fn dynamic_ubo_slab_grows_across_chunk_boundary_reclaims_under_64mib_and_releases_cleanly() {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, RawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderImageSizeState,
            RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::bind_group::validateSetBindGroup;
        use nux_ore_metal::bind_group_layout::validateBindGroupDesc;
        use nux_ore_metal::buffer::{Buffer, BufferApi, BufferUpdateError};
        use nux_ore_metal::context::{ActiveRenderPass, Context, ContextApi, FrameDescriptor, ShaderTarget};
        use nux_ore_metal::gpu_resource::{GPUResource, GpuResourcePayload, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredSampler, DeferredTexture,
            DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
            SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::ffi::c_void;

        #[repr(C)]
        struct MemBuf {
            base: Buffer,
            id: u32,
            bytes: Rc<RefCell<Vec<u8>>>,
        }
        unsafe impl GpuResourcePayload for MemBuf {
            fn gpu_resource(&self) -> &GPUResource {
                self.base.gpu_resource()
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                self.base.gpu_resource_mut()
            }
        }
        impl BufferApi for MemBuf {
            fn size(&self) -> u32 {
                self.base.size()
            }
            fn usage(&self) -> BufferUsage {
                self.base.usage()
            }
            fn update(
                &self,
                data: &[u8],
                size: u32,
                offset: u32,
            ) -> Result<(), BufferUpdateError> {
                let end = offset
                    .checked_add(size)
                    .ok_or(BufferUpdateError::RangeOverflow)?;
                if end > self.base.size() {
                    return Err(BufferUpdateError::RangeOutOfBounds);
                }
                let src = data
                    .get(..size as usize)
                    .ok_or(BufferUpdateError::SourceTooShort)?;
                self.bytes.borrow_mut()[offset as usize..end as usize].copy_from_slice(src);
                Ok(())
            }
        }
        struct StubImg(RenderImageSizeState, Rc<()>, u32, u32);
        impl RenderImage for StubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.0
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.1) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self(
                    RenderImageSizeState::default(),
                    Rc::clone(&self.1),
                    self.2,
                    self.3,
                ))
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn width(&self) -> u32 {
                self.2
            }
            fn height(&self) -> u32 {
                self.3
            }
        }
        struct StubCvs(u32, u32, Rc<dyn RenderImage>);
        impl RenderCanvas for StubCvs {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.2)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
        }
        struct DummyTok;
        impl ActiveRenderPass for DummyTok {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }
        type ChunkBgMap = Rc<RefCell<HashMap<usize, (u32, Rc<RefCell<Vec<u8>>>, u32)>>>;
        struct ChunkPass {
            bg_info: ChunkBgMap,
            seen_chunks: Rc<RefCell<Vec<(u32, u32, u32)>>>,
            cur: Option<(u32, Rc<RefCell<Vec<u8>>>, u32, u32)>,
        }
        impl RenderPassApi for ChunkPass {
            fn asAny(&self) -> &dyn Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<DummyTok>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
            fn setBindGroup(
                &mut self,
                group_index: u32,
                bg: Option<&AnyResourceHandle>,
                offsets: Option<&[u32]>,
                count: u32,
            ) {
                let bg = bg.expect("bg");
                let mut err = String::new();
                assert!(
                    validateSetBindGroup(
                        group_index,
                        bg.bindGroupBase(),
                        offsets,
                        count,
                        256,
                        Some(&mut err),
                    ),
                    "validateSetBindGroup failed: {err}"
                );
                if group_index == 0
                    && let Some((buf_id, bytes, bound)) =
                        self.bg_info.borrow().get(&bg.allocation_identity()).cloned()
                {
                    let off = offsets.expect("dynamic offset")[0];
                    self.cur = Some((buf_id, bytes, bound, off));
                }
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {
                let (buf_id, bytes, _bound, off) = self.cur.as_ref().expect("bound bg0");
                let start = *off as usize;
                let tag = u32::from_le_bytes(bytes.borrow()[start..start + 4].try_into().unwrap());
                self.seen_chunks.borrow_mut().push((*buf_id, *off, tag));
            }
            fn finish(&mut self) {}
            fn validate(&self) {}
        }
        struct ChunkOre {
            base: Context,
            next_id: u32,
            slab_allocs: Vec<u32>,
            bg_info: ChunkBgMap,
            seen_chunks: Rc<RefCell<Vec<(u32, u32, u32)>>>,
        }
        impl ChunkOre {
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        impl ContextApi for ChunkOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                true
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let (id, _) = self.alloc();
                if desc.label == Some("nux.scene3d.ubo_slab") {
                    assert!(
                        desc.size <= SCENE3D_UBO_SLAB_MAX_CHUNK_BYTES,
                        "single chunk must remain bounded by MAX_CHUNK_BYTES ({} <= {})",
                        desc.size,
                        SCENE3D_UBO_SLAB_MAX_CHUNK_BYTES
                    );
                    self.slab_allocs.push(desc.size);
                }
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        MemBuf {
                            base: nux_ore_metal::new_buffer_backend_base_without_manager(desc.size, desc.usage),
                            id,
                            bytes: Rc::new(RefCell::new(vec![0u8; desc.size as usize])),
                        },
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                let mut err = String::new();
                assert!(validateBindGroupDesc(desc, Some(&mut err)), "{err}");
                let (h, g) = self.alloc();
                let bg =
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase();
                if let Some(ubo) = desc.ubos.first().filter(|_| desc.uboCount > 0)
                    && let Some(buf) = ubo.buffer.and_then(|b| b.downcast_ref::<MemBuf>())
                {
                    self.bg_info
                        .borrow_mut()
                        .insert(bg.allocation_identity(), (buf.id, Rc::clone(&buf.bytes), ubo.size));
                }
                Some(bg)
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(ChunkPass {
                    bg_info: Rc::clone(&self.bg_info),
                    seen_chunks: Rc::clone(&self.seen_chunks),
                    cur: None,
                }))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
        struct ChunkFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for ChunkFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                let img: Rc<dyn RenderImage> = Rc::new(StubImg(
                    RenderImageSizeState::default(),
                    Rc::new(()),
                    width,
                    height,
                ));
                Ok(Box::new(StubCvs(width, height, img)))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let spy = Rc::new(RefCell::new(ChunkOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            next_id: 1,
            slab_allocs: Vec::new(),
            bg_info: Rc::new(RefCell::new(HashMap::new())),
            seen_chunks: Rc::new(RefCell::new(Vec::new())),
        }));
        let ore: OreContextHandle = spy.clone();
        let mut factory = ChunkFactory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut state = Scene3dSurfaceState::default();

        let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];

        // 1. Start small (8 draws -> 1 chunk of 8 KiB on ring 0).
        let small_ubos: Vec<[u8; SCENE3D_UBO_BYTE_SIZE]> = (0..8u32)
            .map(|i| {
                let mut u = [0u8; SCENE3D_UBO_BYTE_SIZE];
                u[0..4].copy_from_slice(&i.to_le_bytes());
                u
            })
            .collect();
        let small_draws: Vec<Scene3dPassDraw<'_>> = small_ubos
            .iter()
            .enumerate()
            .map(|(i, u)| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: u,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        cache
            .execute_pass(
                &mut factory,
                &mut state,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &[],
                    draws: &small_draws,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("small frame");
        assert_eq!(state.ubo_slab_ring.total_chunk_count(), 1);

        // 2. Grow past 1 MiB chunk boundary: 1500 draws x 768 B = 1,152,000 B -> 2 chunks per ring slot!
        const LARGE_DRAWS: usize = 1500;
        let large_ubos: Vec<[u8; SCENE3D_UBO_BYTE_SIZE]> = (0..LARGE_DRAWS as u32)
            .map(|i| {
                let mut u = [0u8; SCENE3D_UBO_BYTE_SIZE];
                u[0..4].copy_from_slice(&(10_000 + i).to_le_bytes());
                u
            })
            .collect();
        let large_draws: Vec<Scene3dPassDraw<'_>> = large_ubos
            .iter()
            .enumerate()
            .map(|(i, u)| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: u,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        for f in 0..(SCENE3D_UBO_RING_SLOTS + 2) {
            spy.borrow_mut().slab_allocs.clear();
            spy.borrow_mut().seen_chunks.borrow_mut().clear();
            cache
                .execute_pass(
                    &mut factory,
                    &mut state,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &large_draws,
                        width: 64,
                        height: 64,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("large multi-chunk frame");
            if f >= SCENE3D_UBO_RING_SLOTS {
                assert!(
                    spy.borrow().slab_allocs.is_empty(),
                    "steady 1500-draw frame {f} must perform 0 slab allocations"
                );
            }
            let seen = spy.borrow().seen_chunks.borrow().clone();
            assert_eq!(seen.len(), LARGE_DRAWS);
            let distinct_bufs: std::collections::HashSet<u32> =
                seen.iter().map(|&(b, _, _)| b).collect();
            assert_eq!(
                distinct_bufs.len(),
                2,
                "1500 draws (1.15 MiB) must spill cleanly across exactly 2 bounded <=1 MiB chunks"
            );
            for (i, &(_, off, tag)) in seen.iter().enumerate() {
                assert_eq!(off % 256, 0);
                assert_eq!(tag, 10_000 + i as u32);
            }
        }
        assert_eq!(state.ubo_slab_ring.total_chunk_count(), SCENE3D_UBO_RING_SLOTS * 2);
        let peak_slab_bytes = state.ubo_slab_ring.retained_bytes();
        assert!(peak_slab_bytes > 3 * 1024 * 1024);

        // 3. Memory pressure: 1 draw + 63 MiB procedural mesh forces reclamation of idle
        //    tail chunks & inactive UBO ring slots so total GPU memory stays <= 64 MiB!
        let big_vb = vec![0u8; 63 * 1024 * 1024];
        let pressure_draw = [Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ProceduralMesh {
                mesh_id: 2,
                revision: 1,
                vertex_bytes: &big_vb,
                index_bytes: &indices,
                index_count: 3,
            },
            ubo_bytes: &small_ubos[0],
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided: false,
            mirrored: false,
            cast_shadow: false,
            sort_depth: 1.0,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: None,
            texture_asset_id: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        }];
        cache
            .execute_pass(
                &mut factory,
                &mut state,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &[],
                    draws: &pressure_draw,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("memory pressure frame must reclaim UBO ring slabs and stay within 64 MiB");
        assert!(
            state.ubo_slab_ring.retained_bytes() < peak_slab_bytes,
            "64 MiB memory pressure must reclaim oversized/inactive UBO slab chunks"
        );
        let retained_total = estimate_scene3d_resident_target_bytes(64, 64, false, 1, false)
            + state.ubo_slab_ring.retained_bytes()
            + state
                .procedural_meshes
                .values()
                .map(|m| u64::from(m.vertex_capacity) + u64::from(m.index_capacity))
                .sum::<u64>();
        assert!(
            retained_total <= MAX_SCENE3D_AGGREGATE_GPU_BYTES,
            "retained GPU bytes ({retained_total}) must stay within 64 MiB budget"
        );

        // 4. Clean teardown releases everything.
        state.release_targets();
        assert_eq!(state.ubo_slab_ring.total_chunk_count(), 0);
        assert_eq!(state.ubo_slab_ring.retained_bytes(), 0);
        assert!(state.ubo_slab_ring.staging.is_empty());
        assert!(state.model_bg_cache.0.borrow().cached_bg0.is_empty());
    }

    #[test]
    fn dynamic_ubo_slab_budget_accounts_for_2x_native_orphaning_backings() {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, RawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderImageSizeState,
            RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::buffer::{Buffer, BufferApi, BufferUpdateError};
        use nux_ore_metal::context::{
            ActiveRenderPass, Context, ContextApi, FrameDescriptor, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{GPUResource, GpuResourcePayload, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredSampler, DeferredTexture,
            DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc, RenderPassDesc,
            SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::cell::RefCell;
        use std::collections::HashMap;
        use std::ffi::c_void;

        #[derive(Default)]
        struct NativeMemTracker {
            frame_serial: u64,
            live_native_bytes: u64,
            peak_native_bytes: u64,
            total_slab_native_allocs: usize,
        }
        struct BackingSlot {
            serial: u64,
        }
        #[repr(C)]
        struct OrphaningBuffer {
            base: Buffer,
            is_slab: bool,
            tracker: Rc<RefCell<NativeMemTracker>>,
            pool: RefCell<Vec<BackingSlot>>,
            current_idx: RefCell<usize>,
            bound_since_update: RefCell<bool>,
        }
        impl OrphaningBuffer {
            fn mark_bound(&self) {
                let serial = self.tracker.borrow().frame_serial;
                let cur = *self.current_idx.borrow();
                self.pool.borrow_mut()[cur].serial = serial;
                *self.bound_since_update.borrow_mut() = true;
            }
        }
        impl Drop for OrphaningBuffer {
            fn drop(&mut self) {
                let count = self.pool.borrow().len() as u64;
                let bytes = u64::from(self.base.size()).saturating_mul(count);
                let mut t = self.tracker.borrow_mut();
                t.live_native_bytes = t.live_native_bytes.saturating_sub(bytes);
            }
        }
        unsafe impl GpuResourcePayload for OrphaningBuffer {
            fn gpu_resource(&self) -> &GPUResource {
                self.base.gpu_resource()
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                self.base.gpu_resource_mut()
            }
        }
        impl BufferApi for OrphaningBuffer {
            fn size(&self) -> u32 {
                self.base.size()
            }
            fn usage(&self) -> BufferUsage {
                self.base.usage()
            }
            fn update(&self, data: &[u8], size: u32, offset: u32) -> Result<(), BufferUpdateError> {
                let end = offset
                    .checked_add(size)
                    .ok_or(BufferUpdateError::RangeOverflow)?;
                if end > self.base.size() {
                    return Err(BufferUpdateError::RangeOutOfBounds);
                }
                if data.len() < size as usize {
                    return Err(BufferUpdateError::SourceTooShort);
                }
                // Model Metal/Vulkan/WebGPU `acquireFreshBacking`: when bound since the
                // previous update, scan `i != current_idx` for a GPU-completed backing;
                // otherwise allocate a fresh native backing into `pool`.
                if *self.bound_since_update.borrow() {
                    let cur = *self.current_idx.borrow();
                    let cur_serial = self.tracker.borrow().frame_serial;
                    let mut pool = self.pool.borrow_mut();
                    let mut fresh = pool.len();
                    for (i, slot) in pool.iter().enumerate() {
                        if i != cur && cur_serial.saturating_sub(slot.serial) >= 3 {
                            fresh = i;
                            break;
                        }
                    }
                    if fresh == pool.len() {
                        pool.push(BackingSlot { serial: 0 });
                        let mut t = self.tracker.borrow_mut();
                        t.live_native_bytes =
                            t.live_native_bytes.saturating_add(u64::from(self.base.size()));
                        if t.live_native_bytes > t.peak_native_bytes {
                            t.peak_native_bytes = t.live_native_bytes;
                        }
                        if self.is_slab {
                            t.total_slab_native_allocs += 1;
                        }
                    }
                    *self.current_idx.borrow_mut() = fresh;
                    *self.bound_since_update.borrow_mut() = false;
                }
                Ok(())
            }
            fn nativeBackingCount(&self) -> usize {
                self.pool.borrow().len().max(1)
            }
            fn projectedBackingCountAfterUpdate(&self) -> usize {
                let pool = self.pool.borrow();
                let len = pool.len().max(1);
                if !*self.bound_since_update.borrow() {
                    return len;
                }
                let cur = *self.current_idx.borrow();
                let cur_serial = self.tracker.borrow().frame_serial;
                let can_reuse = pool
                    .iter()
                    .enumerate()
                    .any(|(i, slot)| i != cur && cur_serial.saturating_sub(slot.serial) >= 3);
                if can_reuse { len } else { len + 1 }
            }
        }
        struct StubImg(RenderImageSizeState, Rc<()>, u32, u32);
        impl RenderImage for StubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.0
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.1) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self(
                    RenderImageSizeState::default(),
                    Rc::clone(&self.1),
                    self.2,
                    self.3,
                ))
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn width(&self) -> u32 {
                self.2
            }
            fn height(&self) -> u32 {
                self.3
            }
        }
        struct StubCvs(u32, u32, Rc<dyn RenderImage>);
        impl RenderCanvas for StubCvs {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.2)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
        }
        struct DummyTok;
        impl ActiveRenderPass for DummyTok {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }
        type BgUboMap = Rc<RefCell<HashMap<usize, AnyResourceHandle>>>;
        struct OrphanPass {
            bg_ubos: BgUboMap,
        }
        impl RenderPassApi for OrphanPass {
            fn asAny(&self) -> &dyn Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<DummyTok>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
            fn setBindGroup(
                &mut self,
                _: u32,
                bg: Option<&AnyResourceHandle>,
                _: Option<&[u32]>,
                _: u32,
            ) {
                if let Some(bg) = bg
                    && let Some(buf) = self.bg_ubos.borrow().get(&bg.allocation_identity())
                    && let Some(ob) = buf.downcast_ref::<OrphaningBuffer>()
                {
                    ob.mark_bound();
                }
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {}
            fn finish(&mut self) {}
            fn validate(&self) {}
        }
        struct OrphanOre {
            base: Context,
            next_id: u32,
            tracker: Rc<RefCell<NativeMemTracker>>,
            bg_ubos: BgUboMap,
        }
        impl OrphanOre {
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        impl ContextApi for OrphanOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                true
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let is_slab = desc.label == Some("nux.scene3d.ubo_slab");
                {
                    let mut t = self.tracker.borrow_mut();
                    t.live_native_bytes = t.live_native_bytes.saturating_add(u64::from(desc.size));
                    if t.live_native_bytes > t.peak_native_bytes {
                        t.peak_native_bytes = t.live_native_bytes;
                    }
                    if is_slab {
                        t.total_slab_native_allocs += 1;
                    }
                }
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        OrphaningBuffer {
                            base: nux_ore_metal::new_buffer_backend_base_without_manager(
                                desc.size,
                                desc.usage,
                            ),
                            is_slab,
                            tracker: Rc::clone(&self.tracker),
                            pool: RefCell::new(vec![BackingSlot { serial: 0 }]),
                            current_idx: RefCell::new(0),
                            bound_since_update: RefCell::new(false),
                        },
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                let (h, g) = self.alloc();
                let bg =
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase();
                if let Some(ubo) = desc.ubos.first().filter(|_| desc.uboCount > 0)
                    && let Some(buf) = ubo.buffer
                {
                    self.bg_ubos
                        .borrow_mut()
                        .insert(bg.allocation_identity(), buf.clone());
                }
                Some(bg)
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(OrphanPass {
                    bg_ubos: Rc::clone(&self.bg_ubos),
                }))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
        struct OrphanFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for OrphanFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                let img: Rc<dyn RenderImage> = Rc::new(StubImg(
                    RenderImageSizeState::default(),
                    Rc::new(()),
                    width,
                    height,
                ));
                Ok(Box::new(StubCvs(width, height, img)))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let tracker = Rc::new(RefCell::new(NativeMemTracker::default()));
        let bg_ubos: BgUboMap = Rc::new(RefCell::new(HashMap::new()));
        let ore: OreContextHandle = Rc::new(RefCell::new(OrphanOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            next_id: 1,
            tracker: Rc::clone(&tracker),
            bg_ubos: Rc::clone(&bg_ubos),
        }));
        let mut factory = OrphanFactory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut state = Scene3dSurfaceState::default();

        let small_vb = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];

        // Phase A: 200 draws across 12 frames -> native backings settle at `3 * 2 = 6`
        // (zero new native allocations after 2 ring cycles!).
        let steady_draws: Vec<Scene3dPassDraw<'_>> = (0..200)
            .map(|i| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &small_vb,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        for f in 1..=12u64 {
            tracker.borrow_mut().frame_serial = f;
            cache
                .execute_pass(
                    &mut factory,
                    &mut state,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &steady_draws,
                        width: 64,
                        height: 64,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("steady frame");
        }
        assert_eq!(
            tracker.borrow().total_slab_native_allocs,
            SCENE3D_UBO_RING_SLOTS * (SCENE3D_UBO_NATIVE_BACKING_MULTIPLIER as usize),
            "orphaning native pools must stabilize at 2 backings per ring slot (0 warm native allocs)"
        );

        // Phase B: Tight 64 MiB boundary with 60 MiB procedural mesh.
        // 2,900 draws * 768 B = 2.12 MiB logical -> 4.25 MiB native (2x) + 60 MiB > 64 MiB -> MUST fail!
        let mesh_60m = vec![0u8; 60 * 1024 * 1024];
        let over_draws: Vec<Scene3dPassDraw<'_>> = (0..2900)
            .map(|i| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 2,
                    revision: 1,
                    vertex_bytes: &mesh_60m,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        tracker.borrow_mut().frame_serial = 13;
        let err = match cache.execute_pass(
            &mut factory,
            &mut state,
            &Scene3dPassParams {
                pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                shadow_shader_rstb: &[],
                assets: &[],
                draws: &over_draws,
                width: 64,
                height: 64,
                clear_color: [0.0, 0.0, 0.0, 1.0],
                directional_shadow: false,
                contact_shadow_image: None,
                sample_count: 1,
            },
        ) {
            Err(e) => e,
            Ok(_) => panic!(
                "60 MiB mesh + 2.12 MiB logical (4.25 MiB 2x native) UBOs must reject >64 MiB"
            ),
        };
        assert!(err.contains("aggregate GPU budget exceeded"), "unexpected err: {err}");

        // 1,500 draws * 768 B = 1.10 MiB logical -> 2.20 MiB native (2x) + 60 MiB <= 64 MiB -> fits!
        // Run across 6 frames and prove live native GPU memory (including orphaned backings) + targets
        // NEVER exceeds 64 MiB!
        state.release_targets();
        bg_ubos.borrow_mut().clear();
        tracker.borrow_mut().peak_native_bytes = 0;
        let tight_draws = &over_draws[..1500];
        let target_bytes = estimate_scene3d_resident_target_bytes(64, 64, false, 1, false);
        for f in 14..=19u64 {
            tracker.borrow_mut().frame_serial = f;
            cache
                .execute_pass(
                    &mut factory,
                    &mut state,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: tight_draws,
                        width: 64,
                        height: 64,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("60 MiB mesh + 1.10 MiB logical (2.20 MiB native) must reclaim cleanly within 64 MiB");
            // Drop any pruned bind-group strong refs in the spy map that are no longer live in state.
            let mut live_bgs = std::collections::HashSet::new();
            for entry in state.model_bg_cache.0.borrow().cached_bg0.values() {
                live_bgs.insert(entry.bind_group.allocation_identity());
            }
            bg_ubos.borrow_mut().retain(|id, _| live_bgs.contains(id));
            let live_total = target_bytes + tracker.borrow().live_native_bytes;
            assert!(
                live_total <= MAX_SCENE3D_AGGREGATE_GPU_BYTES,
                "frame {f}: actual live native GPU memory ({live_total}) exceeded 64 MiB cap!"
            );
        }

        // Phase C: Multiple passes per GPU frame serial (3 passes sharing each serial) with
        // a 57 MiB mesh + 1,400 draws! `projectedBackingCountAfterUpdate()` sees a 3rd
        // backing would be allocated before serial completion and reclaims inactive slots
        // cleanly so actual live native GPU memory NEVER exceeds 64 MiB.
        state.release_targets();
        bg_ubos.borrow_mut().clear();
        tracker.borrow_mut().peak_native_bytes = 0;
        let mesh_57m = vec![0u8; 57 * 1024 * 1024];
        let multi_serial_draws: Vec<Scene3dPassDraw<'_>> = (0..1400)
            .map(|i| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 3,
                    revision: 1,
                    vertex_bytes: &mesh_57m,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        for pass_idx in 0..9u64 {
            tracker.borrow_mut().frame_serial = 20 + (pass_idx / 3);
            cache
                .execute_pass(
                    &mut factory,
                    &mut state,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &multi_serial_draws,
                        width: 64,
                        height: 64,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("3-passes-per-serial frame must reclaim cleanly within 64 MiB");
            let mut live_bgs = std::collections::HashSet::new();
            for entry in state.model_bg_cache.0.borrow().cached_bg0.values() {
                live_bgs.insert(entry.bind_group.allocation_identity());
            }
            bg_ubos.borrow_mut().retain(|id, _| live_bgs.contains(id));
            let live_total = target_bytes + tracker.borrow().live_native_bytes;
            assert!(
                live_total <= MAX_SCENE3D_AGGREGATE_GPU_BYTES,
                "3-passes-per-serial pass {pass_idx}: live native GPU memory ({live_total}) exceeded 64 MiB cap!"
            );
        }

        // Phase D: Exact-sized active chunk (`capacity == needed`) that accumulated 3 native
        // backings MUST be reclaimed & replaced down to a fresh 2x chunk when memory tightens
        // so the frame succeeds instead of wedging permanently!
        state.release_targets();
        bg_ubos.borrow_mut().clear();
        let exact_chunk_bytes = 1365 * 768usize;
        let mesh_tight_len = (MAX_SCENE3D_AGGREGATE_GPU_BYTES as usize)
            - (target_bytes as usize)
            - indices.len()
            - (exact_chunk_bytes * (SCENE3D_UBO_NATIVE_BACKING_MULTIPLIER as usize))
            - 128;
        let mesh_tight_exact = vec![0u8; mesh_tight_len];
        let mesh_50m = vec![0u8; 50 * 1024 * 1024];
        let exact_1365_tight: Vec<Scene3dPassDraw<'_>> = (0..1365)
            .map(|i| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 4,
                    revision: 1,
                    vertex_bytes: &mesh_tight_exact,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        // Step 1: Allocate exact-sized chunk (`1365 * 768 = 1,048,320 B`, headroom < 512 B so
        // `capacity == needed == 1,048,320`) on ring slot 0!
        tracker.borrow_mut().frame_serial = 30;
        cache
            .execute_pass(
                &mut factory,
                &mut state,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &[],
                    draws: &exact_1365_tight,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("exact-sized chunk initial allocation");
        assert_eq!(state.ubo_slab_ring.frames[0].chunks[0].capacity, 1365 * 768);

        // Step 2: Drive that exact-sized slot 0 chunk to 3 native backings (`projected == 3`)
        // using a smaller mesh across passes sharing serial 30.
        let exact_1365_50m: Vec<Scene3dPassDraw<'_>> = (0..1365)
            .map(|i| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 4,
                    revision: 2,
                    vertex_bytes: &mesh_50m,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        for _ in 0..5 {
            cache
                .execute_pass(
                    &mut factory,
                    &mut state,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &exact_1365_50m,
                        width: 64,
                        height: 64,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("warm multi-pass on serial 30");
        }
        assert_eq!(state.ubo_slab_ring.current_ring_index(), 0);
        assert!(
            state.ubo_slab_ring.frames[0].chunks[0]
                .buffer
                .projectedBackingCountAfterUpdate()
                >= 3,
            "slot 0 exact-sized chunk must project >= 3 backings before reclamation"
        );

        // Step 3: Return to the tight 64,950,000 B mesh (`64,950,000 + 2 * 1,048,320 <= 64 MiB`,
        // `64,950,000 + 3 * 1,048,320 > 64 MiB`): Step 9 MUST reclaim the exact-sized 3-backing
        // chunk down to a fresh 2x chunk so the pass succeeds instead of failing permanently!
        cache
            .execute_pass(
                &mut factory,
                &mut state,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &[],
                    draws: &exact_1365_tight,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("exact-sized 3-backing chunk must be reclaimed down to fresh 2x replacement");
        let mut live_bgs = std::collections::HashSet::new();
        for entry in state.model_bg_cache.0.borrow().cached_bg0.values() {
            live_bgs.insert(entry.bind_group.allocation_identity());
        }
        bg_ubos.borrow_mut().retain(|id, _| live_bgs.contains(id));
        let live_total = target_bytes + tracker.borrow().live_native_bytes;
        assert!(
            live_total <= MAX_SCENE3D_AGGREGATE_GPU_BYTES,
            "after exact-sized 3-backing reclamation, live GPU memory ({live_total}) must stay <= 64 MiB"
        );

        // Verify `AnyResourceHandle::size()` and `usage()` do NOT invoke backing-count queries!
        #[repr(C)]
        struct NoBackingQueryOnMetadataBuf {
            base: Buffer,
            backing_queries: Rc<RefCell<usize>>,
        }
        unsafe impl GpuResourcePayload for NoBackingQueryOnMetadataBuf {
            fn gpu_resource(&self) -> &GPUResource {
                self.base.gpu_resource()
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                self.base.gpu_resource_mut()
            }
        }
        impl BufferApi for NoBackingQueryOnMetadataBuf {
            fn size(&self) -> u32 {
                self.base.size()
            }
            fn usage(&self) -> BufferUsage {
                self.base.usage()
            }
            fn update(&self, _: &[u8], _: u32, _: u32) -> Result<(), BufferUpdateError> {
                Ok(())
            }
            fn nativeBackingCount(&self) -> usize {
                *self.backing_queries.borrow_mut() += 1;
                2
            }
            fn projectedBackingCountAfterUpdate(&self) -> usize {
                *self.backing_queries.borrow_mut() += 1;
                3
            }
        }
        let queries = Rc::new(RefCell::new(0usize));
        let handle = ResourceHandle::new_buffer(
            None,
            NoBackingQueryOnMetadataBuf {
                base: nux_ore_metal::new_buffer_backend_base_without_manager(
                    256,
                    BufferUsage::uniform,
                ),
                backing_queries: Rc::clone(&queries),
            },
        )
        .erase();
        assert_eq!(handle.size(), Some(256));
        assert_eq!(handle.usage(), Some(BufferUsage::uniform));
        assert_eq!(
            *queries.borrow(),
            0,
            "size() and usage() metadata queries must never invoke backing-count projections"
        );
        assert_eq!(handle.nativeBackingCount(), 2);
        assert_eq!(handle.projectedBackingCountAfterUpdate(), 3);
        assert!(*queries.borrow() > 0);
    }

    #[test]
    fn dynamic_ubo_slab_reconciles_reflected_min_binding_size_with_full_reclamation() {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, RawPath, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
            RenderCanvasFrame, RenderCanvasFrameMode, RenderImage, RenderImageSizeState,
            RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::buffer::{Buffer, BufferApi, BufferUpdateError};
        use nux_ore_metal::context::{
            ActiveRenderPass, Context, ContextApi, FrameDescriptor, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{GPUResource, GpuResourcePayload, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredSampler, DeferredTexture,
            DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BufferDesc, Features,
            PipelineDesc, RenderPassDesc, SamplerDesc, ShaderModuleDesc, StageVisibility,
            TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::ffi::c_void;

        #[repr(C)]
        struct StubBuf(Buffer);
        unsafe impl GpuResourcePayload for StubBuf {
            fn gpu_resource(&self) -> &GPUResource {
                self.0.gpu_resource()
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                self.0.gpu_resource_mut()
            }
        }
        impl BufferApi for StubBuf {
            fn size(&self) -> u32 {
                self.0.size()
            }
            fn usage(&self) -> BufferUsage {
                self.0.usage()
            }
            fn update(&self, data: &[u8], size: u32, offset: u32) -> Result<(), BufferUpdateError> {
                let end = offset
                    .checked_add(size)
                    .ok_or(BufferUpdateError::RangeOverflow)?;
                if end > self.0.size() {
                    return Err(BufferUpdateError::RangeOutOfBounds);
                }
                if data.len() < size as usize {
                    return Err(BufferUpdateError::SourceTooShort);
                }
                Ok(())
            }
        }
        struct StubImg(RenderImageSizeState, Rc<()>, u32, u32);
        impl RenderImage for StubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.0
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.1) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self(
                    RenderImageSizeState::default(),
                    Rc::clone(&self.1),
                    self.2,
                    self.3,
                ))
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn width(&self) -> u32 {
                self.2
            }
            fn height(&self) -> u32 {
                self.3
            }
        }
        struct StubCvs(u32, u32, Rc<dyn RenderImage>);
        impl RenderCanvas for StubCvs {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.2)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
        }
        struct DummyTok;
        impl ActiveRenderPass for DummyTok {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }
        struct NoopPass;
        impl RenderPassApi for NoopPass {
            fn asAny(&self) -> &dyn Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<DummyTok>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
            fn setBindGroup(
                &mut self,
                _: u32,
                _: Option<&AnyResourceHandle>,
                _: Option<&[u32]>,
                _: u32,
            ) {
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {}
            fn finish(&mut self) {}
            fn validate(&self) {}
        }
        struct ReconcileOre {
            base: Context,
            next_id: u32,
        }
        impl ReconcileOre {
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        impl ContextApi for ReconcileOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                true
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        StubBuf(nux_ore_metal::new_buffer_backend_base_without_manager(
                            desc.size,
                            desc.usage,
                        )),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(NoopPass))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
        struct ReconcileFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for ReconcileFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                let img: Rc<dyn RenderImage> = Rc::new(StubImg(
                    RenderImageSizeState::default(),
                    Rc::new(()),
                    width,
                    height,
                ));
                Ok(Box::new(StubCvs(width, height, img)))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let ore: OreContextHandle = Rc::new(RefCell::new(ReconcileOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            next_id: 1,
        }));
        let mut factory = ReconcileFactory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut state = Scene3dSurfaceState::default();

        // Install a custom material whose `ShaderInterface.ubo_size` is only 16 bytes
        // (so `preflight_plan` estimates 256 B/draw), while its reflected Group 1
        // layout demands `minBindingSize = 65_536` bytes (64 KiB/draw -> 128 KiB with 2x)!
        let mut compiled = compile_scene3d_pbr_pipelines(
            &ore,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
        )
        .expect("compile custom test material");
        let entries = [BindGroupLayoutEntry {
            binding: 0,
            kind: BindingKind::uniformBuffer,
            visibility: StageVisibility {
                mask: StageVisibility::kVertex | StageVisibility::kFragment,
            },
            hasDynamicOffset: true,
            minBindingSize: 65_536,
            ..BindGroupLayoutEntry::default()
        }];
        compiled.non_instanced.group1_layout = ore.borrow_mut().makeBindGroupLayout(
            &BindGroupLayoutDesc {
                groupIndex: 1,
                entries: Some(&entries),
                entryCount: 1,
                label: Some("test.reconcile.large_min_binding"),
            },
        );
        cache.custom_materials.insert((77, 1), compiled);

        let iface = ShaderInterface {
            hook_kind: crate::nxif::ShaderHookKind::Material3d,
            geometry: crate::nxif::ShaderGeometryKind::Quad,
            reads: crate::nxif::ShaderReadFlags::default(),
            material_flags: crate::nxif::Material3dFlags::default(),
            ubo_size: 16,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
        };
        let mat_ubo = [0u8; 16];
        let small_vb = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];

        // Frame 0: retain a large 54 MiB procedural mesh (`mesh_id = 10`) on `state`.
        let big_idle_mesh = vec![0u8; 54 * 1024 * 1024];
        let setup_draw = [Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ProceduralMesh {
                mesh_id: 10,
                revision: 1,
                vertex_bytes: &big_idle_mesh,
                index_bytes: &indices,
                index_count: 3,
            },
            ubo_bytes: &ubo,
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided: false,
            mirrored: false,
            cast_shadow: false,
            sort_depth: 1.0,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: None,
            texture_asset_id: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        }];
        cache
            .execute_pass(
                &mut factory,
                &mut state,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &[],
                    draws: &setup_draw,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("setup frame with 54 MiB mesh");
        assert!(state.procedural_meshes.contains_key(&10));

        // Frame 1: 128 draws with reflected `minBindingSize = 64 KiB` (~8.5 MiB logical ->
        // ~17 MiB 2x native), while `preflight_plan` only estimated ~256 KiB!
        // `54 MiB (idle mesh 10) + 17 MiB > 64 MiB` -> post-compile full reclamation MUST
        // drop unreferenced mesh 10 so total retained memory stays strictly <= 64 MiB!
        let make_custom_draws = |n: usize| -> Vec<Scene3dPassDraw<'_>> {
            (0..n)
                .map(|i| Scene3dPassDraw {
                    geometry: Scene3dGeometryRef::ProceduralMesh {
                        mesh_id: 11,
                        revision: 1,
                        vertex_bytes: &small_vb,
                        index_bytes: &indices,
                        index_count: 3,
                    },
                    ubo_bytes: &ubo,
                    shadow_ubo_bytes: &shadow_ubo,
                    blend_mode: Scene3dBlendMode::Opaque,
                    double_sided: false,
                    mirrored: false,
                    cast_shadow: false,
                    sort_depth: i as f32,
                    instance_bytes: None,
                    instance_cache_key: None,
                    instance_count: 1,
                    custom_material: Some(Scene3dMaterialShader {
                        asset_id: 77,
                        artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        provenance: None,
                        interface: &iface,
                        inputs_ubo: &mat_ubo,
                        user_textures: &[],
                        allow_user_texture_cache: true,
                    }),
                    texture_asset_id: None,
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                    use_contact_shadow_texture: false,
                })
                .collect()
        };
        let draws_128 = make_custom_draws(128);
        cache
            .execute_pass(
                &mut factory,
                &mut state,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &[],
                    draws: &draws_128,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("full post-compile reclamation must evict idle 54 MiB mesh and succeed");
        assert!(
            !state.procedural_meshes.contains_key(&10),
            "post-compile reclamation must drop unreferenced 54 MiB mesh to fit reflected minBindingSize"
        );
        let retained_total = estimate_scene3d_resident_target_bytes(64, 64, false, 1, false)
            + state.ubo_slab_ring.retained_bytes()
            + state
                .procedural_meshes
                .values()
                .map(|m| u64::from(m.vertex_capacity) + u64::from(m.index_capacity))
                .sum::<u64>();
        assert!(
            retained_total <= MAX_SCENE3D_AGGREGATE_GPU_BYTES,
            "reconciled retained bytes ({retained_total}) must stay <= 64 MiB"
        );

        // Frame 2: 520 draws with reflected `minBindingSize = 64 KiB` (~34.5 MiB logical ->
        // ~69 MiB 2x native > 64 MiB), even though `preflight_plan` (~1 MiB) passes!
        // MUST reject cleanly after resolving `actual_plan` without exceeding 64 MiB!
        let draws_520 = make_custom_draws(520);
        let err = match cache.execute_pass(
            &mut factory,
            &mut state,
            &Scene3dPassParams {
                pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                shadow_shader_rstb: &[],
                assets: &[],
                draws: &draws_520,
                width: 64,
                height: 64,
                clear_color: [0.0, 0.0, 0.0, 1.0],
                directional_shadow: false,
                contact_shadow_image: None,
                sample_count: 1,
            },
        ) {
            Err(e) => e,
            Ok(_) => panic!("reflected minBindingSize exceeding 64 MiB must fail cleanly"),
        };
        assert!(err.contains("aggregate GPU budget exceeded"), "unexpected err: {err}");
    }

    #[test]
    fn cached_bg1_supports_more_than_four_distinct_textures_sharing_one_material_layout() {
        use crate::{
            ColorInt, DeferredCanvasHost, DeferredCanvasHostHandle, FillRule, ImageDecodeError,
            NullFactory, RawPath, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderCanvas,
            RenderCanvasError, RenderCanvasFrame, RenderCanvasFrameMode, RenderImage,
            RenderImageSizeState, RenderPaint, RenderPath, RenderShader, Renderer,
        };
        use nux_ore_metal::buffer::{Buffer, BufferApi, BufferUpdateError};
        use nux_ore_metal::context::{
            ActiveRenderPass, Context, ContextApi, FrameDescriptor, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{GPUResource, GpuResourcePayload, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredSampler, DeferredTexture,
            DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BufferDesc, Features,
            PipelineDesc, RenderPassDesc, SamplerDesc, ShaderModuleDesc, StageVisibility,
            TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::cell::RefCell;
        use std::ffi::c_void;

        #[repr(C)]
        struct StubBuf(Buffer);
        unsafe impl GpuResourcePayload for StubBuf {
            fn gpu_resource(&self) -> &GPUResource {
                self.0.gpu_resource()
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                self.0.gpu_resource_mut()
            }
        }
        impl BufferApi for StubBuf {
            fn size(&self) -> u32 {
                self.0.size()
            }
            fn usage(&self) -> BufferUsage {
                self.0.usage()
            }
            fn update(&self, data: &[u8], size: u32, offset: u32) -> Result<(), BufferUpdateError> {
                let end = offset
                    .checked_add(size)
                    .ok_or(BufferUpdateError::RangeOverflow)?;
                if end > self.0.size() || data.len() < size as usize {
                    return Err(BufferUpdateError::RangeOutOfBounds);
                }
                Ok(())
            }
        }
        struct ImmImg {
            state: RenderImageSizeState,
            token: Rc<()>,
            deferred_id: u32,
            immutable: bool,
        }
        impl ImmImg {
            fn new(deferred_id: u32, immutable: bool) -> Self {
                Self {
                    state: RenderImageSizeState::default(),
                    token: Rc::new(()),
                    deferred_id,
                    immutable,
                }
            }
        }
        impl RenderImage for ImmImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.state
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.token) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self {
                    state: RenderImageSizeState::default(),
                    token: Rc::clone(&self.token),
                    deferred_id: self.deferred_id,
                    immutable: self.immutable,
                })
            }
            fn deferred_image_id(&self) -> Option<u32> {
                Some(self.deferred_id)
            }
            fn deferred_image_generation(&self) -> Option<u32> {
                Some(1)
            }
            fn has_immutable_content(&self) -> bool {
                self.immutable
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn width(&self) -> u32 {
                32
            }
            fn height(&self) -> u32 {
                32
            }
        }
        struct StubCvs(u32, u32, Rc<dyn RenderImage>);
        impl RenderCanvas for StubCvs {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.2)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
        }
        struct TokenHost(Option<Arc<DeferredFrameCommitToken>>);
        impl DeferredCanvasHost for TokenHost {
            fn make_content_canvas(&mut self, _: u32, _: u32) -> Option<RenderCanvasHandle> {
                None
            }
            fn content_canvas_image(
                &mut self,
                _: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                None
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
            fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
                self.0.clone()
            }
        }
        struct DummyTok;
        impl ActiveRenderPass for DummyTok {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }
        struct NoopPass;
        impl RenderPassApi for NoopPass {
            fn asAny(&self) -> &dyn Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<DummyTok>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
            fn setBindGroup(
                &mut self,
                _: u32,
                _: Option<&AnyResourceHandle>,
                _: Option<&[u32]>,
                _: u32,
            ) {
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {}
            fn finish(&mut self) {}
            fn validate(&self) {}
        }
        #[derive(Default)]
        struct Bg1Counts {
            wraps: usize,
            bg1_allocs: usize,
        }
        struct Bg1SpyOre {
            base: Context,
            next_id: u32,
            counts: Rc<RefCell<Bg1Counts>>,
        }
        impl Bg1SpyOre {
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        impl ContextApi for Bg1SpyOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                true
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        StubBuf(nux_ore_metal::new_buffer_backend_base_without_manager(
                            desc.size,
                            desc.usage,
                        )),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                if desc.label == Some("nux.scene3d.bg1") {
                    self.counts.borrow_mut().bg1_allocs += 1;
                }
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(NoopPass))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
            fn recordWrapImageView(
                &mut self,
                _: u32,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                self.counts.borrow_mut().wraps += 1;
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
        }
        struct Bg1Factory {
            inner: NullFactory,
            ore: OreContextHandle,
            host: Rc<RefCell<TokenHost>>,
        }
        impl Factory for Bg1Factory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
                Some(self.host.clone())
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                let img: Rc<dyn RenderImage> = Rc::new(ImmImg::new(0, false));
                Ok(Box::new(StubCvs(width, height, img)))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let counts = Rc::new(RefCell::new(Bg1Counts::default()));
        let ore: OreContextHandle = Rc::new(RefCell::new(Bg1SpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            next_id: 1,
            counts: Rc::clone(&counts),
        }));
        let host = Rc::new(RefCell::new(TokenHost(None)));
        let mut factory = Bg1Factory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
            host: Rc::clone(&host),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut surface = Scene3dSurfaceState::default();

        // Install a Material3D with BOTH a dynamic Group 1 UBO and a sampled texture.
        let mut compiled = compile_scene3d_pbr_pipelines(
            &ore,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
        )
        .expect("compile custom material");
        let entries = [
            BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::uniformBuffer,
                visibility: StageVisibility {
                    mask: StageVisibility::kVertex | StageVisibility::kFragment,
                },
                hasDynamicOffset: true,
                minBindingSize: 16,
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 1,
                kind: BindingKind::sampledTexture,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 9,
                kind: BindingKind::sampler,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
        ];
        compiled.non_instanced.group1_layout = ore.borrow_mut().makeBindGroupLayout(
            &BindGroupLayoutDesc {
                groupIndex: 1,
                entries: Some(&entries),
                entryCount: entries.len() as u32,
                label: Some("test.shared.group1.ubo_tex"),
            },
        );
        cache.custom_materials.insert((88, 1), compiled);

        let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let mat_ubo = [0u8; 16];
        let iface = ShaderInterface {
            hook_kind: crate::nxif::ShaderHookKind::Material3d,
            geometry: crate::nxif::ShaderGeometryKind::Quad,
            reads: crate::nxif::ShaderReadFlags::default(),
            material_flags: crate::nxif::Material3dFlags::default(),
            ubo_size: 16,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
        };

        // 64 simultaneous draws sharing 1 Material3D layout + dynamic UBO slab with 64
        // distinct immutable textures (64 * 3 ring slots = 192 slab BGs > 128 global cap
        // if counted per-slab, so material-keyed caching must keep ALL 64 cached with
        // 0 re-wraps on frames 1+ and 0 bg1 allocs after ring warmup!).
        const SHARED_TEX_COUNT: usize = 64;
        let imgs: Vec<ImmImg> = (1..=SHARED_TEX_COUNT as u32)
            .map(|id| ImmImg::new(id, true))
            .collect();
        let tex_vecs: Vec<[ShaderHookTextureBinding<'_>; 1]> = imgs
            .iter()
            .map(|img| [ShaderHookTextureBinding { binding: 1, image: img }])
            .collect();
        let draws: Vec<Scene3dPassDraw<'_>> = tex_vecs
            .iter()
            .enumerate()
            .map(|(i, tex)| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: Some(Scene3dMaterialShader {
                    asset_id: 88,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    interface: &iface,
                    inputs_ubo: &mat_ubo,
                    user_textures: tex,
                    allow_user_texture_cache: true,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();

        for frame in 0..(SCENE3D_UBO_RING_SLOTS + 4) {
            let tok = Arc::new(DeferredFrameCommitToken::new_pending());
            host.borrow_mut().0 = Some(Arc::clone(&tok));
            let wraps_before = counts.borrow().wraps;
            let bg1_before = counts.borrow().bg1_allocs;
            cache
                .execute_pass(
                    &mut factory,
                    &mut surface,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &draws,
                        width: 32,
                        height: 32,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("64-texture shared layout frame");
            tok.mark_committed();
            if frame >= 1 {
                assert_eq!(
                    counts.borrow().wraps - wraps_before,
                    0,
                    "frame {frame}: wrapped views must be reused across all 3 UBO ring slots (0 wraps)"
                );
            }
            if frame >= SCENE3D_UBO_RING_SLOTS {
                assert_eq!(
                    counts.borrow().bg1_allocs - bg1_before,
                    0,
                    "frame {frame}: all 64 textures sharing one layout+slab must stay cached across 3 ring slots (0 bg1 allocs)"
                );
            }
        }
        assert_eq!(surface.cached_bg1.len(), SHARED_TEX_COUNT);
        assert!(
            surface
                .cached_bg1
                .iter()
                .all(|e| e.slab_bgs.len() == SCENE3D_UBO_RING_SLOTS),
            "every material entry must retain all 3 ring-slot slab BindGroups"
        );

        // Verify global `MAX_CACHED_BG1_ENTRIES` LRU cap with >128 distinct textures in one frame.
        let many_imgs: Vec<ImmImg> = (1000..1000 + (MAX_CACHED_BG1_ENTRIES as u32) + 6)
            .map(|id| ImmImg::new(id, true))
            .collect();
        let many_tex: Vec<[ShaderHookTextureBinding<'_>; 1]> = many_imgs
            .iter()
            .map(|img| [ShaderHookTextureBinding { binding: 1, image: img }])
            .collect();
        let many_draws: Vec<Scene3dPassDraw<'_>> = many_tex
            .iter()
            .enumerate()
            .map(|(i, tex)| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: Some(Scene3dMaterialShader {
                    asset_id: 88,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    interface: &iface,
                    inputs_ubo: &mat_ubo,
                    user_textures: tex,
                    allow_user_texture_cache: true,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        let tok = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().0 = Some(Arc::clone(&tok));
        cache
            .execute_pass(
                &mut factory,
                &mut surface,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &[],
                    draws: &many_draws,
                    width: 32,
                    height: 32,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("many-texture cap frame");
        tok.mark_committed();
        assert_eq!(
            surface.cached_bg1.len(),
            MAX_CACHED_BG1_ENTRIES,
            "surface-wide cached_bg1 must cap cleanly at MAX_CACHED_BG1_ENTRIES"
        );

        // Phase 3: Large single material spanning 3 bounded <=1 MiB chunks per frame
        // (`3,072` draws * `(768 + 256)` = `3.0 MiB` -> 3 chunks/frame -> 9 Group 1
        // BindGroups across the 3-slot ring!). Must stay 100% cached after ring warmup
        // with 0 warm image wraps (frames 1+) and 0 warm bg1 allocs (frames 3+)!
        surface.release_targets();
        let big_img = ImmImg::new(7777, true);
        let big_tex = [ShaderHookTextureBinding {
            binding: 1,
            image: &big_img,
        }];
        const THREE_CHUNK_DRAWS: usize = 3072;
        let big_draws: Vec<Scene3dPassDraw<'_>> = (0..THREE_CHUNK_DRAWS)
            .map(|i| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: Some(Scene3dMaterialShader {
                    asset_id: 88,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    interface: &iface,
                    inputs_ubo: &mat_ubo,
                    user_textures: &big_tex,
                    allow_user_texture_cache: true,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        for frame in 0..(SCENE3D_UBO_RING_SLOTS + 3) {
            let tok = Arc::new(DeferredFrameCommitToken::new_pending());
            host.borrow_mut().0 = Some(Arc::clone(&tok));
            let wraps_before = counts.borrow().wraps;
            let bg1_before = counts.borrow().bg1_allocs;
            cache
                .execute_pass(
                    &mut factory,
                    &mut surface,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &big_draws,
                        width: 32,
                        height: 32,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("3-chunk material frame");
            tok.mark_committed();
            if frame >= 1 {
                assert_eq!(
                    counts.borrow().wraps - wraps_before,
                    0,
                    "frame {frame}: 3-chunk material must reuse wrapped view across all chunks & ring slots"
                );
            }
            if frame >= SCENE3D_UBO_RING_SLOTS {
                assert_eq!(
                    counts.borrow().bg1_allocs - bg1_before,
                    0,
                    "frame {frame}: 3-chunk material must retain all 9 slab BindGroups across 3 ring slots (0 warm bg1 allocs)"
                );
            }
        }
        assert_eq!(surface.cached_bg1.len(), 1);
        assert_eq!(
            surface.cached_bg1[0].slab_bgs.len(),
            3 * SCENE3D_UBO_RING_SLOTS,
            "3-chunk material must retain all 9 slab BindGroups (3 chunks x 3 ring slots)"
        );

        // Phase 4: Deferred per-chunk backing retention & recovery (Findings 2 & 3).
        // 9 small passes sharing ONE deferred commit token grow every ring chunk's
        // deferred backing estimate to 3x, which MUST persist across later single-pass
        // frames until the chunk is replaced — yet switching immediately to a large
        // single-pass scene that fits at 2x (not 3x) MUST succeed cleanly!
        surface.release_targets();
        let small_draw = [Scene3dPassDraw {
            geometry: Scene3dGeometryRef::ProceduralMesh {
                mesh_id: 2,
                revision: 1,
                vertex_bytes: &verts,
                index_bytes: &indices,
                index_count: 3,
            },
            ubo_bytes: &ubo,
            shadow_ubo_bytes: &shadow_ubo,
            blend_mode: Scene3dBlendMode::Opaque,
            double_sided: false,
            mirrored: false,
            cast_shadow: false,
            sort_depth: 1.0,
            instance_bytes: None,
            instance_cache_key: None,
            instance_count: 1,
            custom_material: None,
            texture_asset_id: None,
            base_color_texture: None,
            metallic_roughness_texture: None,
            emissive_texture: None,
            normal_texture: None,
            occlusion_texture: None,
            use_contact_shadow_texture: false,
        }];
        let tok_multi = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().0 = Some(Arc::clone(&tok_multi));
        for _ in 0..9 {
            cache
                .execute_pass(
                    &mut factory,
                    &mut surface,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &small_draw,
                        width: 32,
                        height: 32,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("9 same-token deferred passes");
        }
        tok_multi.mark_committed();
        for slot in 0..SCENE3D_UBO_RING_SLOTS {
            assert_eq!(
                surface.ubo_slab_ring.frames[slot].chunks[0].live_deferred_backings(),
                3,
                "slot {slot} must record 3 deferred native backings after 9 same-token passes"
            );
        }
        // Advance 5 single-pass frames: retained chunks MUST keep charging >= 3x (never reset to 2x)!
        for _ in 0..5 {
            let tok_single = Arc::new(DeferredFrameCommitToken::new_pending());
            host.borrow_mut().0 = Some(Arc::clone(&tok_single));
            cache
                .execute_pass(
                    &mut factory,
                    &mut surface,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &small_draw,
                        width: 32,
                        height: 32,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("subsequent single-pass deferred frame");
            tok_single.mark_committed();
        }
        for slot in 0..SCENE3D_UBO_RING_SLOTS {
            assert!(
                surface.ubo_slab_ring.frames[slot].chunks[0].live_deferred_backings() >= 3,
                "retained deferred chunk in slot {slot} must keep >= 3x backing estimate until replaced"
            );
        }
        // Immediately switch to a large single-pass scene fitting at 2x (NOT 3x):
        // 61 MiB mesh + 1,500 draws (`1.10 MiB` logical -> `2.20 MiB` at 2x <= 3 MiB remaining,
        // whereas `3.30 MiB` at 3x would overflow 64 MiB!). Must succeed on the very first try!
        let mesh_61m = vec![0u8; 61 * 1024 * 1024];
        let large_2x_draws: Vec<Scene3dPassDraw<'_>> = (0..1500)
            .map(|i| Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 99,
                    revision: 1,
                    vertex_bytes: &mesh_61m,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: i as f32,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            })
            .collect();
        let tok_big = Arc::new(DeferredFrameCommitToken::new_pending());
        host.borrow_mut().0 = Some(Arc::clone(&tok_big));
        cache
            .execute_pass(
                &mut factory,
                &mut surface,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &[],
                    draws: &large_2x_draws,
                    width: 32,
                    height: 32,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("fresh large single-pass scene fitting at 2x must not be rejected by prior small multi-pass frames");
        tok_big.mark_committed();
    }

    #[test]
    fn noncacheable_video_draw_does_not_evict_sibling_immutable_bg1_sharing_layout() {
        use crate::{
            ColorInt, DeferredCanvasHost, DeferredCanvasHostHandle, FillRule, ImageDecodeError,
            NullFactory, RawPath, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderCanvas,
            RenderCanvasError, RenderCanvasFrame, RenderCanvasFrameMode, RenderImage,
            RenderImageSizeState, RenderPaint, RenderPath, RenderShader, Renderer,
        };
        use nux_ore_metal::buffer::{Buffer, BufferApi, BufferUpdateError};
        use nux_ore_metal::context::{
            ActiveRenderPass, Context, ContextApi, FrameDescriptor, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{GPUResource, GpuResourcePayload, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredSampler, DeferredTexture,
            DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BufferDesc, Features,
            PipelineDesc, RenderPassDesc, SamplerDesc, ShaderModuleDesc, StageVisibility,
            TextureDesc, TextureViewDesc,
        };
        use std::any::Any;
        use std::cell::RefCell;
        use std::ffi::c_void;

        #[repr(C)]
        struct StubBuf(Buffer);
        unsafe impl GpuResourcePayload for StubBuf {
            fn gpu_resource(&self) -> &GPUResource {
                self.0.gpu_resource()
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                self.0.gpu_resource_mut()
            }
        }
        impl BufferApi for StubBuf {
            fn size(&self) -> u32 {
                self.0.size()
            }
            fn usage(&self) -> BufferUsage {
                self.0.usage()
            }
            fn update(&self, data: &[u8], size: u32, offset: u32) -> Result<(), BufferUpdateError> {
                let end = offset
                    .checked_add(size)
                    .ok_or(BufferUpdateError::RangeOverflow)?;
                if end > self.0.size() || data.len() < size as usize {
                    return Err(BufferUpdateError::RangeOutOfBounds);
                }
                Ok(())
            }
        }
        struct TexImg {
            state: RenderImageSizeState,
            token: Rc<()>,
            deferred_id: Option<u32>,
            immutable: bool,
        }
        impl TexImg {
            fn immutable(id: u32) -> Self {
                Self {
                    state: RenderImageSizeState::default(),
                    token: Rc::new(()),
                    deferred_id: Some(id),
                    immutable: true,
                }
            }
            fn mutable_video() -> Self {
                Self {
                    state: RenderImageSizeState::default(),
                    token: Rc::new(()),
                    deferred_id: Some(900),
                    immutable: false,
                }
            }
        }
        impl RenderImage for TexImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.state
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.token) as usize
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self {
                    state: RenderImageSizeState::default(),
                    token: Rc::clone(&self.token),
                    deferred_id: self.deferred_id,
                    immutable: self.immutable,
                })
            }
            fn deferred_image_id(&self) -> Option<u32> {
                self.deferred_id
            }
            fn deferred_image_generation(&self) -> Option<u32> {
                Some(1)
            }
            fn has_immutable_content(&self) -> bool {
                self.immutable
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn width(&self) -> u32 {
                32
            }
            fn height(&self) -> u32 {
                32
            }
        }
        struct StubCvs(u32, u32, Rc<dyn RenderImage>);
        impl RenderCanvas for StubCvs {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.2)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
        }
        struct TokenHost(Option<Arc<DeferredFrameCommitToken>>);
        impl DeferredCanvasHost for TokenHost {
            fn make_content_canvas(&mut self, _: u32, _: u32) -> Option<RenderCanvasHandle> {
                None
            }
            fn content_canvas_image(
                &mut self,
                _: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                None
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
            fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
                self.0.clone()
            }
        }
        struct DummyTok;
        impl ActiveRenderPass for DummyTok {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }
        struct NoopPass;
        impl RenderPassApi for NoopPass {
            fn asAny(&self) -> &dyn Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<DummyTok>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
            fn setBindGroup(
                &mut self,
                _: u32,
                _: Option<&AnyResourceHandle>,
                _: Option<&[u32]>,
                _: u32,
            ) {
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {}
            fn finish(&mut self) {}
            fn validate(&self) {}
        }
        #[derive(Default)]
        struct MixedCounts {
            wrapped_ids: Vec<u32>,
            bg1_allocs: usize,
        }
        struct MixedOre {
            base: Context,
            next_id: u32,
            counts: Rc<RefCell<MixedCounts>>,
        }
        impl MixedOre {
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        impl ContextApi for MixedOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                true
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                Some(
                    ResourceHandle::new_buffer(
                        None,
                        StubBuf(nux_ore_metal::new_buffer_backend_base_without_manager(
                            desc.size,
                            desc.usage,
                        )),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                if desc.label == Some("nux.scene3d.bg1") {
                    self.counts.borrow_mut().bg1_allocs += 1;
                }
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(NoopPass))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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
            fn recordWrapImageView(
                &mut self,
                id: u32,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                self.counts.borrow_mut().wrapped_ids.push(id);
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
                            None,
                            None,
                            None,
                            &TextureViewDesc::default(),
                        ),
                    )
                    .erase(),
                )
            }
            fn shaderTarget(&self) -> ShaderTarget {
                ShaderTarget::wgsl
            }
        }
        struct MixedFactory {
            inner: NullFactory,
            ore: OreContextHandle,
            host: Rc<RefCell<TokenHost>>,
        }
        impl Factory for MixedFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
                Some(self.host.clone())
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                let img: Rc<dyn RenderImage> = Rc::new(TexImg::mutable_video());
                Ok(Box::new(StubCvs(width, height, img)))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let counts = Rc::new(RefCell::new(MixedCounts::default()));
        let ore: OreContextHandle = Rc::new(RefCell::new(MixedOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            next_id: 1,
            counts: Rc::clone(&counts),
        }));
        let host = Rc::new(RefCell::new(TokenHost(None)));
        let mut factory = MixedFactory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
            host: Rc::clone(&host),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut surface = Scene3dSurfaceState::default();

        let mut compiled = compile_scene3d_pbr_pipelines(
            &ore,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
        )
        .expect("compile custom material");
        let entries = [
            BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::uniformBuffer,
                visibility: StageVisibility {
                    mask: StageVisibility::kVertex | StageVisibility::kFragment,
                },
                hasDynamicOffset: true,
                minBindingSize: 16,
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 1,
                kind: BindingKind::sampledTexture,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 9,
                kind: BindingKind::sampler,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
        ];
        compiled.non_instanced.group1_layout = ore.borrow_mut().makeBindGroupLayout(
            &BindGroupLayoutDesc {
                groupIndex: 1,
                entries: Some(&entries),
                entryCount: entries.len() as u32,
                label: Some("test.mixed.group1"),
            },
        );
        cache.custom_materials.insert((88, 1), compiled);

        let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
        let mat_ubo = [0u8; 16];
        let iface = ShaderInterface {
            hook_kind: crate::nxif::ShaderHookKind::Material3d,
            geometry: crate::nxif::ShaderGeometryKind::Quad,
            reads: crate::nxif::ShaderReadFlags::default(),
            material_flags: crate::nxif::Material3dFlags::default(),
            ubo_size: 16,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
        };

        let static_img = TexImg::immutable(42);
        let video_img = TexImg::immutable(99);
        let mutable_img = TexImg::mutable_video();
        let static_tex = [ShaderHookTextureBinding {
            binding: 1,
            image: &static_img,
        }];
        let video_tex = [ShaderHookTextureBinding {
            binding: 1,
            image: &video_img,
        }];
        let mutable_tex = [ShaderHookTextureBinding {
            binding: 1,
            image: &mutable_img,
        }];

        // Test BOTH orders:
        // Order A: static immutable draw FIRST, then live video (`allow_user_texture_cache = false`).
        // Order B: mutable texture draw FIRST (`!has_immutable_content()`), then static immutable draw.
        for &(video_first, use_mutable) in &[(false, false), (true, true)] {
            let static_draw = Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: if video_first { 2.0 } else { 1.0 },
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: Some(Scene3dMaterialShader {
                    asset_id: 88,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    interface: &iface,
                    inputs_ubo: &mat_ubo,
                    user_textures: &static_tex,
                    allow_user_texture_cache: true,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            };
            let noncache_draw = Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: if video_first { 1.0 } else { 2.0 },
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: Some(Scene3dMaterialShader {
                    asset_id: 88,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    interface: &iface,
                    inputs_ubo: &mat_ubo,
                    user_textures: if use_mutable { &mutable_tex } else { &video_tex },
                    allow_user_texture_cache: use_mutable,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            };
            let draws = if video_first {
                [noncache_draw, static_draw]
            } else {
                [static_draw, noncache_draw]
            };
            let expected_noncache_id = if use_mutable { 900 } else { 99 };

            for frame in 0..(SCENE3D_UBO_RING_SLOTS + 4) {
                let tok = Arc::new(DeferredFrameCommitToken::new_pending());
                host.borrow_mut().0 = Some(Arc::clone(&tok));
                counts.borrow_mut().wrapped_ids.clear();
                let bg1_before = counts.borrow().bg1_allocs;
                cache
                    .execute_pass(
                        &mut factory,
                        &mut surface,
                        &Scene3dPassParams {
                            pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                            shadow_shader_rstb: &[],
                            assets: &[],
                            draws: &draws,
                            width: 32,
                            height: 32,
                            clear_color: [0.0, 0.0, 0.0, 1.0],
                            directional_shadow: false,
                            contact_shadow_image: None,
                            sample_count: 1,
                        },
                    )
                    .expect("mixed static+video frame");
                tok.mark_committed();
                if frame >= SCENE3D_UBO_RING_SLOTS {
                    assert_eq!(
                        counts.borrow().wrapped_ids.as_slice(),
                        &[expected_noncache_id],
                        "video_first={video_first} frame {frame}: static immutable texture (42) must NOT be evicted or re-wrapped"
                    );
                    assert_eq!(
                        counts.borrow().bg1_allocs - bg1_before,
                        1,
                        "video_first={video_first} frame {frame}: only the 1 non-cacheable draw may allocate bg1"
                    );
                }
            }
        }

        // Phase 2: Multi-texture video material sampling BOTH a video texture (binding 1) AND
        // a shared immutable mask texture (binding 2) alongside a cacheable sibling material on
        // a DIFFERENT layout (asset_id 89) that also samples that same immutable mask texture!
        // The video draw must NEVER evict the sibling's cached immutable texture entry.
        let mut compiled_2tex = compile_scene3d_pbr_pipelines(
            &ore,
            nux_model3d::RAW_SCENE3D_PBR_RSTB,
            GpuCanvasShaderProfile::WebGpu,
            TextureFormat::rgba8unorm,
            1,
        )
        .expect("compile 2-tex material");
        let entries_2tex = [
            BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::uniformBuffer,
                visibility: StageVisibility {
                    mask: StageVisibility::kVertex | StageVisibility::kFragment,
                },
                hasDynamicOffset: true,
                minBindingSize: 16,
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 1,
                kind: BindingKind::sampledTexture,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 2,
                kind: BindingKind::sampledTexture,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
            BindGroupLayoutEntry {
                binding: 9,
                kind: BindingKind::sampler,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..BindGroupLayoutEntry::default()
            },
        ];
        compiled_2tex.non_instanced.group1_layout = ore.borrow_mut().makeBindGroupLayout(
            &BindGroupLayoutDesc {
                groupIndex: 1,
                entries: Some(&entries_2tex),
                entryCount: entries_2tex.len() as u32,
                label: Some("test.mixed.group1.video_plus_mask"),
            },
        );
        cache.custom_materials.insert((89, 1), compiled_2tex);

        let shared_mask_img = TexImg::immutable(420);
        let video_plus_mask = [
            ShaderHookTextureBinding {
                binding: 1,
                image: &mutable_img,
            },
            ShaderHookTextureBinding {
                binding: 2,
                image: &shared_mask_img,
            },
        ];
        let static_using_shared_mask = [ShaderHookTextureBinding {
            binding: 1,
            image: &shared_mask_img,
        }];
        let draws_shared_mask = [
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: Some(Scene3dMaterialShader {
                    asset_id: 88,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    interface: &iface,
                    inputs_ubo: &mat_ubo,
                    user_textures: &static_using_shared_mask,
                    allow_user_texture_cache: true,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            },
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ProceduralMesh {
                    mesh_id: 1,
                    revision: 1,
                    vertex_bytes: &verts,
                    index_bytes: &indices,
                    index_count: 3,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 2.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: Some(Scene3dMaterialShader {
                    asset_id: 89,
                    artifact_bytes: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    provenance: None,
                    interface: &iface,
                    inputs_ubo: &mat_ubo,
                    user_textures: &video_plus_mask,
                    allow_user_texture_cache: false,
                }),
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            },
        ];
        for frame in 0..(SCENE3D_UBO_RING_SLOTS + 4) {
            let tok = Arc::new(DeferredFrameCommitToken::new_pending());
            host.borrow_mut().0 = Some(Arc::clone(&tok));
            counts.borrow_mut().wrapped_ids.clear();
            let bg1_before = counts.borrow().bg1_allocs;
            cache
                .execute_pass(
                    &mut factory,
                    &mut surface,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &[],
                        draws: &draws_shared_mask,
                        width: 32,
                        height: 32,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("shared immutable mask + video material frame");
            tok.mark_committed();
            if frame >= SCENE3D_UBO_RING_SLOTS {
                // Only the video draw wraps its 2 bindings (`[900, 420]`); the sibling
                // cacheable draw on layout 88 MUST NOT be evicted or re-wrap `420`!
                assert_eq!(
                    counts.borrow().wrapped_ids.as_slice(),
                    &[900, 420],
                    "frame {frame}: sibling cacheable material sharing immutable texture 420 must not be evicted"
                );
                assert_eq!(
                    counts.borrow().bg1_allocs - bg1_before,
                    1,
                    "frame {frame}: only the 1 non-cacheable video draw may allocate bg1"
                );
            }
        }
    }

    #[test]
    fn gpu_deformed_draws_avoid_dynamic_vb_uploads_and_cpu_fallback_revision_skips_updates() {
        use crate::{
            ColorInt, FillRule, ImageDecodeError, Model3dPrimitiveDeformData, NullFactory,
            RawPath, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderCanvas,
            RenderCanvasError, RenderCanvasFrame, RenderCanvasFrameMode, RenderImage,
            RenderImageSizeState, RenderPaint, RenderPath, RenderShader,
        };
        use nux_ore_metal::buffer::{Buffer, BufferApi, BufferUpdateError};
        use nux_ore_metal::context::{
            ActiveRenderPass, Context, ContextApi, FrameDescriptor, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{GPUResource, GpuResourcePayload, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredSampler, DeferredTexture,
            DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, BufferUsage, Features, IndexFormat,
            PipelineDesc, RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc,
            TextureViewDesc,
        };
        use std::any::Any;
        use std::cell::RefCell;
        use std::ffi::c_void;

        #[derive(Default)]
        struct DeformTelemetry {
            buf_allocs: Vec<String>,
            buf_updates: Vec<String>,
            tex_allocs: Vec<String>,
            bg_allocs: usize,
            group0_dynamic_offset_counts: Vec<usize>,
        }

        #[repr(C)]
        struct TrackedBuffer {
            base: Buffer,
            label: String,
            telemetry: Rc<RefCell<DeformTelemetry>>,
        }
        unsafe impl GpuResourcePayload for TrackedBuffer {
            fn gpu_resource(&self) -> &GPUResource {
                self.base.gpu_resource()
            }
            fn gpu_resource_mut(&mut self) -> &mut GPUResource {
                self.base.gpu_resource_mut()
            }
        }
        impl BufferApi for TrackedBuffer {
            fn size(&self) -> u32 {
                self.base.size()
            }
            fn usage(&self) -> BufferUsage {
                self.base.usage()
            }
            fn update(&self, data: &[u8], size: u32, offset: u32) -> Result<(), BufferUpdateError> {
                let end = offset
                    .checked_add(size)
                    .ok_or(BufferUpdateError::RangeOverflow)?;
                if end > self.base.size() || data.len() < size as usize {
                    return Err(BufferUpdateError::RangeOutOfBounds);
                }
                self.telemetry
                    .borrow_mut()
                    .buf_updates
                    .push(self.label.clone());
                Ok(())
            }
        }

        struct DummyTok;
        impl ActiveRenderPass for DummyTok {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }
        struct TrackedPass {
            telemetry: Rc<RefCell<DeformTelemetry>>,
        }
        impl RenderPassApi for TrackedPass {
            fn asAny(&self) -> &dyn Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<DummyTok>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
            fn setBindGroup(
                &mut self,
                group: u32,
                _: Option<&AnyResourceHandle>,
                _: Option<&[u32]>,
                dynamic_offset_count: u32,
            ) {
                if group == 0 {
                    self.telemetry
                        .borrow_mut()
                        .group0_dynamic_offset_counts
                        .push(dynamic_offset_count as usize);
                }
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {}
            fn finish(&mut self) {}
            fn validate(&self) {}
        }

        struct StubImg(RenderImageSizeState, Rc<()>, u32, u32);
        impl RenderImage for StubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.0
            }
            fn as_any(&self) -> &dyn Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(Self(
                    RenderImageSizeState::default(),
                    Rc::clone(&self.1),
                    self.2,
                    self.3,
                ))
            }
            fn image_identity(&self) -> usize {
                Rc::as_ptr(&self.1) as usize
            }
            fn width(&self) -> u32 {
                self.2
            }
            fn height(&self) -> u32 {
                self.3
            }
        }
        struct StubCvs(u32, u32, Rc<dyn RenderImage>);
        impl RenderCanvas for StubCvs {
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.2)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
        }

        struct DeformSpyOre {
            base: Context,
            next_id: u32,
            telemetry: Rc<RefCell<DeformTelemetry>>,
        }
        impl DeformSpyOre {
            fn alloc(&mut self) -> (u32, u32) {
                let id = self.next_id;
                self.next_id += 1;
                (id, id)
            }
        }
        impl ContextApi for DeformSpyOre {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn isRecording(&self) -> bool {
                true
            }
            fn featuresKnown(&self) -> bool {
                true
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
            fn setLastError(&self, m: &str) {
                self.base.setLastError(m);
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let label = desc.label.unwrap_or("").to_owned();
                self.telemetry.borrow_mut().buf_allocs.push(label.clone());
                let buf = TrackedBuffer {
                    base: nux_ore_metal::new_buffer_backend_base_without_manager(
                        desc.size,
                        desc.usage,
                    ),
                    label,
                    telemetry: Rc::clone(&self.telemetry),
                };
                Some(ResourceHandle::new_buffer(None, buf).erase())
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                self.telemetry
                    .borrow_mut()
                    .tex_allocs
                    .push(desc.label.unwrap_or("").to_owned());
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new_texture(None, DeferredTexture::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(h, g, None, None, desc.texture.cloned(), desc),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(h, g, None, None)).erase())
            }
            fn makeShaderModule(
                &mut self,
                desc: &ShaderModuleDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let mut m = nux_ore_metal::new_shader_module_backend_base();
                m.applyBindingMapFromDesc(desc);
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(h, g, None, None, desc))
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
                self.telemetry.borrow_mut().bg_allocs += 1;
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroup::new(h, g, None, None, desc))
                        .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(TrackedPass {
                    telemetry: Rc::clone(&self.telemetry),
                }))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                let (h, g) = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            h,
                            g,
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

        struct DeformSpyFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for DeformSpyFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn make_render_canvas(
                &mut self,
                w: u32,
                h: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                let img: Rc<dyn RenderImage> =
                    Rc::new(StubImg(RenderImageSizeState::default(), Rc::new(()), w, h));
                Ok(Box::new(StubCvs(w, h, img)))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
        }

        let telemetry = Rc::new(RefCell::new(DeformTelemetry::default()));
        let ore: OreContextHandle = Rc::new(RefCell::new(DeformSpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            next_id: 1,
            telemetry: Rc::clone(&telemetry),
        }));
        let mut factory = DeformSpyFactory {
            inner: NullFactory::new(),
            ore: Rc::clone(&ore),
        };
        let mut cache = Scene3dGpuCache::new();
        let mut surface = Scene3dSurfaceState::default();

        let verts = [0u8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let indices = [0u8; 12];
        let skin_bytes = [0u8; 3 * SCENE3D_SKIN_STRIDE as usize];
        let morph_tex_bytes = [0u8; 16 * 1 * 16]; // 16x1 rgba32float
        let prims = [
            // Prim 0: morph-only (no skin VB -> uses shared `dummy_skin_vb`)
            Model3dMeshPrimitiveData {
                vertex_bytes: &verts,
                index_bytes: &indices,
                index_count: 3,
                deform: Some(Model3dPrimitiveDeformData {
                    vertex_count: 3,
                    prim_share_key: None,
                    undeformed_vertex_bytes: None,
                    skin_vertex_bytes: None,
                    morph_tex_width: 16,
                    morph_tex_height: 1,
                    morph_tex_rgba32f_bytes: &morph_tex_bytes,
                }),
            },
            // Prim 1: skinned + morphed (has undeformed VB + skin VB + morph tex)
            Model3dMeshPrimitiveData {
                vertex_bytes: &verts,
                index_bytes: &indices,
                index_count: 3,
                deform: Some(Model3dPrimitiveDeformData {
                    vertex_count: 3,
                    prim_share_key: None,
                    undeformed_vertex_bytes: Some(&verts),
                    skin_vertex_bytes: Some(&skin_bytes),
                    morph_tex_width: 16,
                    morph_tex_height: 1,
                    morph_tex_rgba32f_bytes: &morph_tex_bytes,
                }),
            },
        ];
        let assets = [Scene3dAssetUpload {
            asset_id: 901,
            primitives: &prims,
            images: &[],
            textures: &[],
        }];
        let ubo = [0u8; SCENE3D_UBO_BYTE_SIZE];
        let shadow_ubo = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];

        // Phase 1: Animate BOTH morph-only + skinned GPU-deformed draws with directional
        // shadows across 6 frames (mutating deform UBOs every frame).
        for frame in 0..(SCENE3D_UBO_RING_SLOTS + 3) {
            telemetry.borrow_mut().buf_allocs.clear();
            telemetry.borrow_mut().buf_updates.clear();
            telemetry.borrow_mut().tex_allocs.clear();
            telemetry.borrow_mut().bg_allocs = 0;
            telemetry.borrow_mut().group0_dynamic_offset_counts.clear();

            let mut deform_ubo0 = [0u8; SCENE3D_DEFORM_UBO_BYTE_SIZE];
            let mut deform_ubo1 = [0u8; SCENE3D_DEFORM_UBO_BYTE_SIZE];
            deform_ubo0[16..20].copy_from_slice(&(frame as f32 * 0.25).to_le_bytes());
            deform_ubo1[16..20].copy_from_slice(&(frame as f32 * 0.5 + 0.1).to_le_bytes());

            let draws = [
                Scene3dPassDraw {
                    geometry: Scene3dGeometryRef::ModelPrimitive {
                        asset_id: 901,
                        primitive_index: 0,
                        dynamic_vertex_bytes: None,
                        dynamic_vertex_revision: None,
                        deform_ubo_bytes: Some(&deform_ubo0),
                    },
                    ubo_bytes: &ubo,
                    shadow_ubo_bytes: &shadow_ubo,
                    blend_mode: Scene3dBlendMode::Opaque,
                    double_sided: false,
                    mirrored: false,
                    cast_shadow: true,
                    sort_depth: 1.0,
                    instance_bytes: None,
                    instance_cache_key: None,
                    instance_count: 1,
                    custom_material: None,
                    texture_asset_id: Some(901),
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                    use_contact_shadow_texture: false,
                },
                Scene3dPassDraw {
                    geometry: Scene3dGeometryRef::ModelPrimitive {
                        asset_id: 901,
                        primitive_index: 1,
                        dynamic_vertex_bytes: None,
                        dynamic_vertex_revision: None,
                        deform_ubo_bytes: Some(&deform_ubo1),
                    },
                    ubo_bytes: &ubo,
                    shadow_ubo_bytes: &shadow_ubo,
                    blend_mode: Scene3dBlendMode::Opaque,
                    double_sided: false,
                    mirrored: false,
                    cast_shadow: true,
                    sort_depth: 2.0,
                    instance_bytes: None,
                    instance_cache_key: None,
                    instance_count: 1,
                    custom_material: None,
                    texture_asset_id: Some(901),
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                    use_contact_shadow_texture: false,
                },
            ];
            cache
                .execute_pass(
                    &mut factory,
                    &mut surface,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: nux_model3d::RAW_SCENE3D_SHADOW_RSTB,
                        assets: &assets,
                        draws: &draws,
                        width: 64,
                        height: 64,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: true,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("GPU deformed frame succeeds");

            let tel = telemetry.borrow();
            assert!(
                !tel.buf_allocs.iter().any(|l| l == "nux.scene3d.dyn_vb"),
                "frame {frame}: GPU deformed draws must NEVER allocate dynamic vertex buffers"
            );
            assert!(
                !tel.buf_updates.iter().any(|l| l == "nux.scene3d.dyn_vb"),
                "frame {frame}: GPU deformed draws must NEVER update dynamic vertex buffers"
            );
            // Both shadow pass (2 draws) and main pass (2 draws) must bind 2 dynamic offsets on Group 0!
            assert_eq!(
                tel.group0_dynamic_offset_counts,
                vec![2, 2, 2, 2],
                "frame {frame}: both shadow and main deformed draws must bind 2 Group 0 dynamic offsets"
            );
            if frame >= SCENE3D_UBO_RING_SLOTS {
                assert!(
                    tel.buf_allocs.is_empty(),
                    "warm frame {frame}: expected 0 buffer allocs, got {:?}",
                    tel.buf_allocs
                );
                assert!(
                    tel.tex_allocs.is_empty(),
                    "warm frame {frame}: expected 0 texture allocs, got {:?}",
                    tel.tex_allocs
                );
                assert_eq!(
                    tel.bg_allocs, 0,
                    "warm frame {frame}: expected 0 bind group allocs"
                );
            }
        }

        // Verify uploaded asset gpu_bytes did NOT double-count deform buffers on Frame 0!
        {
            let uploaded = cache.uploaded_assets.0.borrow();
            let entry = uploaded.get(&901).expect("asset 901 uploaded");
            let expected_base = estimate_model_asset_gpu_bytes(&prims, &[]);
            let expected_deform: u64 = prims
                .iter()
                .filter_map(|p| p.deform.as_ref())
                .map(estimate_primitive_deform_gpu_bytes)
                .sum();
            assert_eq!(
                entry.gpu_bytes,
                expected_base + expected_deform,
                "uploaded asset gpu_bytes must equal exact base + deform bytes (no double-counting)"
            );
        }

        // Phase 2: CPU-fallback dynamic VB revision skips GPU VB upload when unchanged!
        let dyn_vb_bytes = [0xABu8; 3 * SCENE3D_VERTEX_STRIDE as usize];
        let run_cpu_fallback = |cache: &mut Scene3dGpuCache,
                                factory: &mut DeformSpyFactory,
                                surface: &mut Scene3dSurfaceState,
                                rev: u64| {
            let draw = [Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 901,
                    primitive_index: 0,
                    dynamic_vertex_bytes: Some(&dyn_vb_bytes),
                    dynamic_vertex_revision: Some(rev),
                    deform_ubo_bytes: None,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                custom_material: None,
                texture_asset_id: Some(901),
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                use_contact_shadow_texture: false,
            }];
            cache
                .execute_pass(
                    factory,
                    surface,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &assets,
                        draws: &draw,
                        width: 64,
                        height: 64,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("CPU fallback frame succeeds");
        };

        // First CPU-fallback frame (rev 100): allocates dynamic VB with initialData once.
        telemetry.borrow_mut().buf_allocs.clear();
        telemetry.borrow_mut().buf_updates.clear();
        run_cpu_fallback(&mut cache, &mut factory, &mut surface, 100);
        assert_eq!(
            telemetry
                .borrow()
                .buf_allocs
                .iter()
                .filter(|l| *l == "nux.scene3d.dyn_vb")
                .count(),
            1,
            "first CPU fallback draw must allocate dynamic VB once"
        );
        assert_eq!(
            telemetry
                .borrow()
                .buf_updates
                .iter()
                .filter(|l| *l == "nux.scene3d.dyn_vb")
                .count(),
            0,
            "first CPU fallback draw uploads via initialData, not a redundant update"
        );

        // Second frame with UNCHANGED revision (rev 100): MUST skip VB alloc AND update!
        telemetry.borrow_mut().buf_allocs.clear();
        telemetry.borrow_mut().buf_updates.clear();
        run_cpu_fallback(&mut cache, &mut factory, &mut surface, 100);
        assert_eq!(
            telemetry
                .borrow()
                .buf_allocs
                .iter()
                .filter(|l| *l == "nux.scene3d.dyn_vb")
                .count(),
            0,
            "unchanged dynamic_vertex_revision must reuse existing dynamic VB"
        );
        assert_eq!(
            telemetry
                .borrow()
                .buf_updates
                .iter()
                .filter(|l| *l == "nux.scene3d.dyn_vb")
                .count(),
            0,
            "unchanged dynamic_vertex_revision must skip GPU dynamic VB re-upload"
        );

        // Third frame with NEW revision (rev 101): MUST reuse VB and update once!
        telemetry.borrow_mut().buf_allocs.clear();
        telemetry.borrow_mut().buf_updates.clear();
        run_cpu_fallback(&mut cache, &mut factory, &mut surface, 101);
        assert_eq!(
            telemetry
                .borrow()
                .buf_allocs
                .iter()
                .filter(|l| *l == "nux.scene3d.dyn_vb")
                .count(),
            0,
            "same-size changed dynamic_vertex_revision must reuse existing dynamic VB"
        );
        assert_eq!(
            telemetry
                .borrow()
                .buf_updates
                .iter()
                .filter(|l| *l == "nux.scene3d.dyn_vb")
                .count(),
            1,
            "changed dynamic_vertex_revision must re-upload dynamic VB"
        );

        // Phase 3: Shared `prim_share_key` deduplicates GPU morph texture + undeformed VB
        // across baked rest-weight variants AND stale deform resources evict cleanly under
        // budget pressure when a subsequent frame renders static + a heavy second asset!
        let shared_prims = [
            Model3dMeshPrimitiveData {
                vertex_bytes: &verts,
                index_bytes: &indices,
                index_count: 3,
                deform: Some(Model3dPrimitiveDeformData {
                    vertex_count: 3,
                    prim_share_key: Some(42),
                    undeformed_vertex_bytes: Some(&verts),
                    skin_vertex_bytes: None,
                    morph_tex_width: 16,
                    morph_tex_height: 1,
                    morph_tex_rgba32f_bytes: &morph_tex_bytes,
                }),
            },
            Model3dMeshPrimitiveData {
                vertex_bytes: &verts,
                index_bytes: &indices,
                index_count: 3,
                deform: Some(Model3dPrimitiveDeformData {
                    vertex_count: 3,
                    prim_share_key: Some(42),
                    undeformed_vertex_bytes: Some(&verts),
                    skin_vertex_bytes: None,
                    morph_tex_width: 16,
                    morph_tex_height: 1,
                    morph_tex_rgba32f_bytes: &morph_tex_bytes,
                }),
            },
        ];
        let shared_assets = [Scene3dAssetUpload {
            asset_id: 902,
            primitives: &shared_prims,
            images: &[],
            textures: &[],
        }];
        let shared_deform_ubo = [0u8; SCENE3D_DEFORM_UBO_BYTE_SIZE];
        let shared_draws = [
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 902,
                    primitive_index: 0,
                    dynamic_vertex_bytes: None,
                    dynamic_vertex_revision: None,
                    deform_ubo_bytes: Some(&shared_deform_ubo),
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                custom_material: None,
                use_contact_shadow_texture: false,
            },
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 902,
                    primitive_index: 1,
                    dynamic_vertex_bytes: None,
                    dynamic_vertex_revision: None,
                    deform_ubo_bytes: Some(&shared_deform_ubo),
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                custom_material: None,
                use_contact_shadow_texture: false,
            },
        ];
        telemetry.borrow_mut().tex_allocs.clear();
        cache
            .execute_pass(
                &mut factory,
                &mut surface,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &shared_assets,
                    draws: &shared_draws,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("shared prim_share_key pass succeeds");
        assert_eq!(
            telemetry
                .borrow()
                .tex_allocs
                .iter()
                .filter(|l| *l == "nux.scene3d.morph_tex")
                .count(),
            1,
            "two primitives sharing prim_share_key must upload only ONE morph texture"
        );
        {
            let uploaded = cache.uploaded_assets.0.borrow();
            let entry = uploaded.get(&902).expect("asset 902 uploaded");
            let expected_base = estimate_model_asset_gpu_bytes(&shared_prims, &[]);
            let single_shared_deform = estimate_primitive_deform_gpu_bytes(
                shared_prims[0].deform.as_ref().expect("deform"),
            );
            assert_eq!(
                entry.gpu_bytes,
                expected_base + single_shared_deform,
                "shared prim_share_key must count shared morph texture + undeformed VB only once"
            );
        }

        // Simulate cache pressure: inflate asset 902's stale deform accounting so a
        // subsequent static frame referencing asset 902 + asset 903 must evict
        // asset 902's unused deform resources instead of failing the pass!
        {
            let mut uploaded = cache.uploaded_assets.0.borrow_mut();
            let e902 = uploaded.get_mut(&902).expect("asset 902");
            let extra = MAX_SHARED_MODEL3D_GPU_CACHE_BYTES - 1024;
            if let Some(base) = e902.shared_deform_bases.get_mut(&42)
                && let Some((_, _, ref mut b, _)) = base.morph_texture
            {
                *b += extra;
            }
            e902.gpu_bytes += extra;
        }
        let asset_903_prims = [Model3dMeshPrimitiveData {
            vertex_bytes: &verts,
            index_bytes: &indices,
            index_count: 3,
            deform: None,
        }];
        let static_two_assets = [
            Scene3dAssetUpload {
                asset_id: 902,
                primitives: &shared_prims,
                images: &[],
                textures: &[],
            },
            Scene3dAssetUpload {
                asset_id: 903,
                primitives: &asset_903_prims,
                images: &[],
                textures: &[],
            },
        ];
        let static_two_draws = [
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 902,
                    primitive_index: 0,
                    dynamic_vertex_bytes: None,
                    dynamic_vertex_revision: None,
                    deform_ubo_bytes: None,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                custom_material: None,
                use_contact_shadow_texture: false,
            },
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 903,
                    primitive_index: 0,
                    dynamic_vertex_bytes: None,
                    dynamic_vertex_revision: None,
                    deform_ubo_bytes: None,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                custom_material: None,
                use_contact_shadow_texture: false,
            },
        ];
        cache
            .execute_pass(
                &mut factory,
                &mut surface,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &static_two_assets,
                    draws: &static_two_draws,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("stale deform eviction must allow static multi-asset frame to succeed");
        {
            let uploaded = cache.uploaded_assets.0.borrow();
            let e902 = uploaded.get(&902).expect("asset 902 kept");
            assert_eq!(
                e902.gpu_bytes, e902.base_gpu_bytes,
                "evicting stale deform resources must restore asset 902 gpu_bytes to base_gpu_bytes"
            );
            assert!(
                e902.shared_deform_bases.is_empty(),
                "shared_deform_bases must drop when last referencing prim deform is evicted"
            );
            assert!(uploaded.contains_key(&903), "asset 903 uploaded cleanly");
        }

        // Phase 4: Independent shared bind-pose VB reclamation while shared morph
        // texture remains active for a zero-rest-weight variant!
        let mixed_rest_prims = [
            // Prim 0: zero-rest variant (needs morph_tex ONLY; uses static VB!)
            Model3dMeshPrimitiveData {
                vertex_bytes: &verts,
                index_bytes: &indices,
                index_count: 3,
                deform: Some(Model3dPrimitiveDeformData {
                    vertex_count: 3,
                    prim_share_key: Some(77),
                    undeformed_vertex_bytes: None,
                    skin_vertex_bytes: None,
                    morph_tex_width: 16,
                    morph_tex_height: 1,
                    morph_tex_rgba32f_bytes: &morph_tex_bytes,
                }),
            },
            // Prim 1: non-zero-rest variant (needs BOTH undeformed_vb AND morph_tex!)
            Model3dMeshPrimitiveData {
                vertex_bytes: &verts,
                index_bytes: &indices,
                index_count: 3,
                deform: Some(Model3dPrimitiveDeformData {
                    vertex_count: 3,
                    prim_share_key: Some(77),
                    undeformed_vertex_bytes: Some(&verts),
                    skin_vertex_bytes: None,
                    morph_tex_width: 16,
                    morph_tex_height: 1,
                    morph_tex_rgba32f_bytes: &morph_tex_bytes,
                }),
            },
        ];
        let mixed_assets = [Scene3dAssetUpload {
            asset_id: 904,
            primitives: &mixed_rest_prims,
            images: &[],
            textures: &[],
        }];
        let mixed_both_draws = [
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 904,
                    primitive_index: 0,
                    dynamic_vertex_bytes: None,
                    dynamic_vertex_revision: None,
                    deform_ubo_bytes: Some(&shared_deform_ubo),
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                custom_material: None,
                use_contact_shadow_texture: false,
            },
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 904,
                    primitive_index: 1,
                    dynamic_vertex_bytes: None,
                    dynamic_vertex_revision: None,
                    deform_ubo_bytes: Some(&shared_deform_ubo),
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                custom_material: None,
                use_contact_shadow_texture: false,
            },
        ];
        cache
            .execute_pass(
                &mut factory,
                &mut surface,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &mixed_assets,
                    draws: &mixed_both_draws,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("mixed zero/nonzero rest variants upload cleanly");
        // Inflate ONLY the shared undeformed VB accounting so a second frame animating
        // ONLY Prim 0 (zero-rest) + Asset 905 must reclaim the stale undeformed VB
        // independently while keeping Prim 0's shared morph texture alive!
        {
            let mut uploaded = cache.uploaded_assets.0.borrow_mut();
            let e904 = uploaded.get_mut(&904).expect("asset 904");
            let extra = MAX_SHARED_MODEL3D_GPU_CACHE_BYTES - 1024;
            let base = e904.shared_deform_bases.get_mut(&77).expect("shared 77");
            assert_eq!(base.undef_ref_count, 1);
            assert_eq!(base.morph_ref_count, 2);
            if let Some((_, ref mut b, _)) = base.undeformed_vertex_buffer {
                *b += extra;
            }
            e904.gpu_bytes += extra;
        }
        let mixed_plus_905_assets = [
            Scene3dAssetUpload {
                asset_id: 904,
                primitives: &mixed_rest_prims,
                images: &[],
                textures: &[],
            },
            Scene3dAssetUpload {
                asset_id: 905,
                primitives: &asset_903_prims,
                images: &[],
                textures: &[],
            },
        ];
        let [mixed_draw_0, _] = mixed_both_draws;
        let mixed_only_zero_rest_draws = [
            mixed_draw_0,
            Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 905,
                    primitive_index: 0,
                    dynamic_vertex_bytes: None,
                    dynamic_vertex_revision: None,
                    deform_ubo_bytes: None,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                custom_material: None,
                use_contact_shadow_texture: false,
            },
        ];
        cache
            .execute_pass(
                &mut factory,
                &mut surface,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &mixed_plus_905_assets,
                    draws: &mixed_only_zero_rest_draws,
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("zero-rest variant must succeed by reclaiming stale shared undeformed VB independently");
        {
            let uploaded = cache.uploaded_assets.0.borrow();
            let e904 = uploaded.get(&904).expect("asset 904 kept");
            let base = e904.shared_deform_bases.get(&77).expect("morph texture still alive");
            assert!(
                base.undeformed_vertex_buffer.is_none() && base.undef_ref_count == 0,
                "stale undeformed VB must be reclaimed independently"
            );
            assert!(
                base.morph_texture.is_some() && base.morph_ref_count == 1,
                "active zero-rest variant's shared morph texture must remain uploaded"
            );
        }

        // Phase 4b (R3-3 / R3-4): Switching from rest-weight variant Prim 0 to
        // Prim 1 under cache pressure MUST keep the shared morph texture alive
        // (zero morph texture re-uploads!) while evicting Prim 0's per-prim slot
        // and flushing cached bind groups before replacement uploads!
        let evict_gen_before = cache.uploaded_assets.eviction_generation();
        {
            let mut uploaded = cache.uploaded_assets.0.borrow_mut();
            let e904 = uploaded.get_mut(&904).expect("asset 904");
            let extra = MAX_SHARED_MODEL3D_GPU_CACHE_BYTES - 1024;
            if let Some(Some(p0)) = e904.primitives.get_mut(0)
                && let Some(ref mut d) = p0.deform
            {
                d.gpu_bytes += extra;
            }
            e904.gpu_bytes += extra;
        }
        telemetry.borrow_mut().tex_allocs.clear();
        let [_, mixed_draw_1] = mixed_both_draws;
        cache
            .execute_pass(
                &mut factory,
                &mut surface,
                &Scene3dPassParams {
                    pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                    shadow_shader_rstb: &[],
                    assets: &mixed_assets,
                    draws: &[mixed_draw_1],
                    width: 64,
                    height: 64,
                    clear_color: [0.0, 0.0, 0.0, 1.0],
                    directional_shadow: false,
                    contact_shadow_image: None,
                    sample_count: 1,
                },
            )
            .expect("switching variant Prim 0 -> Prim 1 under cache pressure succeeds");
        assert!(
            cache.uploaded_assets.eviction_generation() > evict_gen_before,
            "evicting stale Prim 0 deform slot must bump eviction_generation"
        );
        assert_eq!(
            telemetry
                .borrow()
                .tex_allocs
                .iter()
                .filter(|l| *l == "nux.scene3d.morph_tex")
                .count(),
            0,
            "switching rest-weight variants under pressure MUST protect shared morph texture from eviction/re-upload"
        );
        {
            let uploaded = cache.uploaded_assets.0.borrow();
            let e904 = uploaded.get(&904).expect("asset 904 kept");
            let base = e904.shared_deform_bases.get(&77).expect("shared 77 kept");
            assert_eq!(base.morph_ref_count, 1);
            assert_eq!(base.undef_ref_count, 1);
        }

        // Phase 5: Abandoned deferred recording frame MUST invalidate uncommitted
        // dynamic VB update revisions AND uncommitted immutable deform uploads!
        use crate::{DeferredCanvasHost, DeferredCanvasHostHandle};
        struct DeferredDeformHost {
            token: Option<Arc<DeferredFrameCommitToken>>,
        }
        impl DeferredCanvasHost for DeferredDeformHost {
            fn make_content_canvas(&mut self, _: u32, _: u32) -> Option<RenderCanvasHandle> {
                None
            }
            fn content_canvas_image(
                &mut self,
                _: &RenderCanvasHandle,
            ) -> Option<Rc<dyn crate::RenderImage>> {
                None
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: ColorInt,
            ) -> Option<Box<dyn crate::Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
            fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
                self.token.clone()
            }
        }
        struct DeferredDeformSpyFactory {
            inner: NullFactory,
            ore: OreContextHandle,
            host: DeferredCanvasHostHandle,
        }
        impl Factory for DeferredDeformSpyFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
            fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
                Some(Rc::clone(&self.host))
            }
            fn make_render_canvas(
                &mut self,
                w: u32,
                h: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                let img: Rc<dyn RenderImage> =
                    Rc::new(StubImg(RenderImageSizeState::default(), Rc::new(()), w, h));
                Ok(Box::new(StubCvs(w, h, img)))
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, st)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, st)
            }
            fn make_render_path(&mut self, p: crate::RawPath, fr: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn crate::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn crate::RenderImage>, ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }

        let def_tel = Rc::new(RefCell::new(DeformTelemetry::default()));
        let def_host = Rc::new(RefCell::new(DeferredDeformHost { token: None }));
        let def_ore: OreContextHandle = Rc::new(RefCell::new(DeformSpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            telemetry: Rc::clone(&def_tel),
            next_id: 1,
        }));
        let mut def_factory = DeferredDeformSpyFactory {
            inner: NullFactory,
            ore: def_ore,
            host: def_host.clone(),
        };
        let mut def_cache = Scene3dGpuCache::new();
        let mut def_surface = Scene3dSurfaceState::default();

        // Deferred Frame 1 (COMMITTED): uploads CPU-fallback dynamic VB pose A (rev 10).
        let tok1 = Arc::new(DeferredFrameCommitToken::new_pending());
        def_host.borrow_mut().token = Some(Arc::clone(&tok1));
        let run_def_cpu = |cache: &mut Scene3dGpuCache,
                           factory: &mut DeferredDeformSpyFactory,
                           surface: &mut Scene3dSurfaceState,
                           rev: u64,
                           also_gpu_prim1: bool| {
            let mut draws_vec = vec![Scene3dPassDraw {
                geometry: Scene3dGeometryRef::ModelPrimitive {
                    asset_id: 901,
                    primitive_index: 0,
                    dynamic_vertex_bytes: Some(&dyn_vb_bytes),
                    dynamic_vertex_revision: Some(rev),
                    deform_ubo_bytes: None,
                },
                ubo_bytes: &ubo,
                shadow_ubo_bytes: &shadow_ubo,
                blend_mode: Scene3dBlendMode::Opaque,
                double_sided: false,
                mirrored: false,
                cast_shadow: false,
                sort_depth: 1.0,
                instance_bytes: None,
                instance_cache_key: None,
                instance_count: 1,
                texture_asset_id: None,
                base_color_texture: None,
                metallic_roughness_texture: None,
                emissive_texture: None,
                normal_texture: None,
                occlusion_texture: None,
                custom_material: None,
                use_contact_shadow_texture: false,
            }];
            if also_gpu_prim1 {
                draws_vec.push(Scene3dPassDraw {
                    geometry: Scene3dGeometryRef::ModelPrimitive {
                        asset_id: 901,
                        primitive_index: 1,
                        dynamic_vertex_bytes: None,
                        dynamic_vertex_revision: None,
                        deform_ubo_bytes: Some(&shared_deform_ubo),
                    },
                    ubo_bytes: &ubo,
                    shadow_ubo_bytes: &shadow_ubo,
                    blend_mode: Scene3dBlendMode::Opaque,
                    double_sided: false,
                    mirrored: false,
                    cast_shadow: false,
                    sort_depth: 1.0,
                    instance_bytes: None,
                    instance_cache_key: None,
                    instance_count: 1,
                    texture_asset_id: None,
                    base_color_texture: None,
                    metallic_roughness_texture: None,
                    emissive_texture: None,
                    normal_texture: None,
                    occlusion_texture: None,
                    custom_material: None,
                    use_contact_shadow_texture: false,
                });
            }
            cache
                .execute_pass(
                    factory,
                    surface,
                    &Scene3dPassParams {
                        pbr_shader_rstb: nux_model3d::RAW_SCENE3D_PBR_RSTB,
                        shadow_shader_rstb: &[],
                        assets: &assets,
                        draws: &draws_vec,
                        width: 64,
                        height: 64,
                        clear_color: [0.0, 0.0, 0.0, 1.0],
                        directional_shadow: false,
                        contact_shadow_image: None,
                        sample_count: 1,
                    },
                )
                .expect("deferred frame succeeds");
        };
        run_def_cpu(&mut def_cache, &mut def_factory, &mut def_surface, 10, false);
        tok1.mark_committed();

        // Deferred Frame 2 (ABANDONED — tok2 stays false!): updates dynamic VB to
        // pose B (rev 11) AND uploads prim 1's immutable deform resources.
        let tok2 = Arc::new(DeferredFrameCommitToken::new_pending());
        def_host.borrow_mut().token = Some(Arc::clone(&tok2));
        run_def_cpu(&mut def_cache, &mut def_factory, &mut def_surface, 11, true);
        // tok2 intentionally NOT committed!

        // Deferred Frame 3 (COMMITTED): requests pose B (rev 11) + prim 1 deform!
        // Because Frame 2 was abandoned, MUST re-upload pose B via `vb.update`
        // AND re-upload prim 1's morph texture/skin VB instead of reusing stale handles!
        let tok3 = Arc::new(DeferredFrameCommitToken::new_pending());
        def_host.borrow_mut().token = Some(Arc::clone(&tok3));
        def_tel.borrow_mut().buf_updates.clear();
        def_tel.borrow_mut().tex_allocs.clear();
        def_tel.borrow_mut().buf_allocs.clear();
        run_def_cpu(&mut def_cache, &mut def_factory, &mut def_surface, 11, true);
        tok3.mark_committed();
        assert_eq!(
            def_tel
                .borrow()
                .buf_updates
                .iter()
                .filter(|l| *l == "nux.scene3d.dyn_vb")
                .count(),
            1,
            "abandoned deferred frame MUST invalidate uncommitted dynamic VB revision so pose B re-uploads"
        );
        assert_eq!(
            def_tel
                .borrow()
                .tex_allocs
                .iter()
                .filter(|l| *l == "nux.scene3d.morph_tex")
                .count(),
            1,
            "abandoned deferred frame MUST evict uncommitted immutable morph texture so Frame 3 re-uploads it"
        );
        assert_eq!(
            def_tel
                .borrow()
                .buf_allocs
                .iter()
                .filter(|l| *l == "nux.scene3d.skin_vb")
                .count(),
            1,
            "abandoned deferred frame MUST evict uncommitted immutable skin VB so Frame 3 re-uploads it"
        );
    }
}
