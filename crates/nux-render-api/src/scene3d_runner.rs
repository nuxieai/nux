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

use std::cmp::Ordering;

use crate::compact_hash_map::{CompactU64HashMap, CompactU64HashSet, SliceSlotInterner};
use std::rc::Rc;

use nux_ore_metal::bind_group_layout::{bindingMapForStages, makeBindGroupLayoutFromBindingMap};
use nux_ore_metal::context::{
    ContextApi, ShaderPrewarmPipelineHint, ShaderPrewarmVertexBufferHint,
};
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nux_ore_metal::types::{
    BindingKind, BlendFactor, BlendOp, BlendState, BufferUsage, ClearColor, ColorTargetState,
    ColorWriteMask, CompareFunction, CullMode, DepthStencilState, FaceWinding, IndexFormat,
    PipelineDesc, PrimitiveTopology, SampEntry, TexEntry, TextureAspect, TextureFormat, UBOEntry,
    VertexAttribute, VertexBufferLayout, VertexFormat, VertexStepMode,
};

use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::model3d_runner::{
    MAX_SHARED_MODEL3D_GPU_CACHE_BYTES, MODEL3D_MSAA_SAMPLES, Model3dAddressMode,
    Model3dFilterMode, Model3dImageData, Model3dMeshPrimitiveData, Model3dSamplerSpec,
    Model3dTextureData, RetainedDepthTarget, RetainedMsaaColorTarget, SharedModel3dAssetCache,
    UploadedModelAsset, build_color_depth_pass_desc, decode_builtin_verified_artifact,
    ensure_default_pbr_fallbacks, ensure_depth_target, ensure_depth_target_msaa,
    ensure_msaa_color_target, estimate_model_asset_gpu_bytes, make_model3d_sampler,
    ore_confirmed_max_samples, ore_supports_memoryless_render_targets, pbr_vertex_attributes,
    resolve_pbr_texture, resolve_pbr_texture_set,
    shared_model3d_cache_limit, upload_model_asset_slices, upload_rgba_texture_with_mipmaps,
};
use crate::nxif::ShaderInterface;
use crate::shader_hook_runner::{
    RetainedTarget, ShaderHookTextureBinding, build_group1_bind_group, decode_hook_artifact,
    ensure_retained_target, ensure_sized_ore_buffer, ensure_ubo_pool, make_ore_bind_group,
    make_ore_buffer, make_render_target_texture_and_view, wrap_image_for_sampling,
};
use crate::{
    Factory, GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection, GpuCanvasShaderProfile,
    GpuCanvasShaderProvenance, GpuCanvasShaderStage, OreContextHandle, RenderCanvasHandle,
};

const SCENE3D_LABEL: &str = "nuxie.scene3d.pbr";
const SCENE3D_SHADOW_LABEL: &str = "nuxie.scene3d.shadow";
const SCENE3D_PBR_SHADER_ASSET_ID: u32 = u32::MAX - 2;
const SCENE3D_SHADOW_SHADER_ASSET_ID: u32 = u32::MAX - 3;

/// Locked Group 0 `NuxScene3d` UBO byte size (45 x `vec4<f32>` = 720 bytes).
pub const SCENE3D_UBO_BYTE_SIZE: usize = 720;
/// Locked shadow-pass `ShadowGlobals` UBO byte size (`2 * mat4x4 + 3 * vec4` = 176 bytes).
pub const SCENE3D_SHADOW_UBO_BYTE_SIZE: usize = 176;
/// Locked Slot 0 interleaved `PbrVertex` stride (56 bytes).
pub const SCENE3D_VERTEX_STRIDE: u32 = 56;
/// Locked Slot 1 per-instance `InstanceData` stride (5 x `vec4<f32>` = 80 bytes).
pub const SCENE3D_INSTANCE_STRIDE: u32 = 80;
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
    0x6a, 0xb0, 0x50, 0x34, 0xfd, 0xf0, 0x30, 0x07, 0xd9, 0xc9, 0x24, 0x49, 0xa9, 0xaf, 0x2d, 0xa4,
    0x1a, 0x71, 0x86, 0xca, 0x8a, 0xba, 0x22, 0xd3, 0xce, 0xdb, 0xcd, 0x95, 0x4b, 0x13, 0x8c, 0x74,
];
const BUILTIN_SCENE3D_PBR_APPLE_METAL_SHA256: [u8; 32] = [
    0xbb, 0xf4, 0x32, 0x4f, 0xcf, 0xbd, 0x55, 0x19, 0x6c, 0x8b, 0x3a, 0x01, 0x5a, 0x4d, 0x44, 0x2a,
    0x06, 0x07, 0xb2, 0xc8, 0x83, 0x67, 0xd9, 0x4f, 0x9f, 0x6a, 0x6f, 0xa7, 0x20, 0x59, 0xc8, 0xb0,
];
const BUILTIN_SCENE3D_PBR_ANDROID_VULKAN_SHA256: [u8; 32] = [
    0x94, 0x32, 0x39, 0x59, 0x39, 0x26, 0x60, 0x76, 0x94, 0x72, 0xb3, 0x52, 0x33, 0xf2, 0xc5, 0x02,
    0x33, 0xb9, 0x38, 0xcb, 0x15, 0xf9, 0x78, 0x24, 0xf6, 0xcc, 0xdb, 0xf4, 0xe6, 0xe8, 0xfe, 0xb9,
];

/// SHA-256 of repository-embedded `crates/nux-model3d/shaders/scene3d_shadow.rstb`
/// (4-backend `All`, iOS `AppleMetal`, and Android `AndroidVulkan` canonical slices).
const BUILTIN_SCENE3D_SHADOW_SHA256: [u8; 32] = [
    0x43, 0x8c, 0xdd, 0x35, 0x23, 0xd4, 0x46, 0x3a, 0xae, 0x21, 0x74, 0x13, 0x3a, 0x57, 0x9a, 0x77,
    0x43, 0x76, 0x70, 0xa2, 0xc3, 0xcf, 0x4c, 0x9c, 0x5d, 0x8a, 0xd0, 0x53, 0xaa, 0xb9, 0xba, 0xbb,
];
const BUILTIN_SCENE3D_SHADOW_APPLE_METAL_SHA256: [u8; 32] = [
    0x62, 0x42, 0x58, 0xb0, 0x84, 0x3b, 0xa6, 0x76, 0x7a, 0x45, 0x50, 0x73, 0x03, 0xeb, 0x66, 0x45,
    0xf2, 0x25, 0x8e, 0xdd, 0xfb, 0x1e, 0x51, 0x2e, 0xc2, 0x6d, 0x4e, 0xd8, 0xbb, 0xfa, 0x57, 0x10,
];
const BUILTIN_SCENE3D_SHADOW_ANDROID_VULKAN_SHA256: [u8; 32] = [
    0x19, 0xf6, 0x57, 0xf1, 0x75, 0x67, 0xb0, 0xaf, 0x6a, 0xbb, 0x1f, 0x4f, 0x70, 0x7f, 0x41, 0xe6,
    0xd9, 0x3c, 0x50, 0x02, 0x8d, 0x40, 0xd2, 0x43, 0xc7, 0x69, 0x98, 0x5a, 0x7b, 0x84, 0x84, 0x61,
];

/// Geometry source for one `<scene3d>` draw submission.
pub enum Scene3dGeometryRef<'a> {
    ModelPrimitive {
        asset_id: u32,
        primitive_index: usize,
        dynamic_vertex_bytes: Option<&'a [u8]>,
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
                e.stage == GpuCanvasShaderStage::Vertex
                    && e.logical_entry_point == "vs_main_instanced"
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

struct PipelineVariantSet {
    group0_layout: AnyResourceHandle,
    group1_layout: Option<AnyResourceHandle>,
    vs_mod: AnyResourceHandle,
    vs_entry: String,
    fs_mod: AnyResourceHandle,
    fs_entry: String,
    format: TextureFormat,
    sample_count: u32,
    instanced: bool,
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
            self.instanced,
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
}

impl CompiledScene3dPipelines {
    fn variants(&self, instanced: bool) -> &PipelineVariantSet {
        if instanced && let Some(ref set) = self.instanced {
            set
        } else {
            &self.non_instanced
        }
    }

    fn variants_mut(&mut self, instanced: bool) -> &mut PipelineVariantSet {
        if instanced && let Some(ref mut set) = self.instanced {
            set
        } else {
            &mut self.non_instanced
        }
    }
}

struct ShadowVariantSet {
    group0_layout: AnyResourceHandle,
    vs_mod: AnyResourceHandle,
    vs_entry: String,
    fs_mod: AnyResourceHandle,
    fs_entry: String,
    instanced: bool,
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
            self.instanced,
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
}

impl CompiledShadowPipelines {
    fn variants(&self, instanced: bool) -> &ShadowVariantSet {
        if instanced && let Some(ref set) = self.instanced {
            set
        } else {
            &self.non_instanced
        }
    }

    fn variants_mut(&mut self, instanced: bool) -> &mut ShadowVariantSet {
        if instanced && let Some(ref mut set) = self.instanced {
            set
        } else {
            &mut self.non_instanced
        }
    }
}

struct RetainedShadowColorTarget {
    _texture: AnyResourceHandle,
    view: AnyResourceHandle,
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
    draw_ubos: Vec<AnyResourceHandle>,
    shadow_ubos: Vec<AnyResourceHandle>,
    material_ubos: Vec<Option<(AnyResourceHandle, u32)>>,
    dynamic_vbs: Vec<Option<(AnyResourceHandle, u32)>>,
    instance_vbs: Vec<Option<(AnyResourceHandle, u32)>>,
    cached_instance_vbs: CompactU64HashMap<u64, (AnyResourceHandle, u32, u64)>,
    last_sample_count: Option<u32>,
    last_confirmed_max_samples: Option<u32>,
    last_memoryless_targets: Option<bool>,
}

impl Scene3dSurfaceState {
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

    /// Releases all GPU render targets and dynamic scratch buffers (e.g. on `Sleep`).
    pub fn release_targets(&mut self) {
        self.color = None;
        self.msaa_color = None;
        self.depth = None;
        self.shadow_color = None;
        self.shadow_depth = None;
        self.procedural_meshes.clear();
        self.draw_ubos.clear();
        self.shadow_ubos.clear();
        self.material_ubos.clear();
        self.dynamic_vbs.clear();
        self.instance_vbs.clear();
        self.cached_instance_vbs.clear();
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
    uploaded_assets: SharedModel3dAssetCache,
    fallback_white_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
    fallback_normal_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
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

/// One exact `(blend_mode, double_sided, mirrored, instanced)` pipeline variant
/// needed for a custom `Material3d` shader on an upcoming frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CustomMaterialVariantSpec {
    pub blend_mode: Scene3dBlendMode,
    pub double_sided: bool,
    pub mirrored: bool,
    pub instanced: bool,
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
    /// used by `InstanceBatch3D` draws; when `false`, prewarm `vs_main`.
    pub instanced: bool,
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
        self.uploaded_assets.0.borrow_mut().remove(&asset_id);
    }

    pub fn invalidate_shader_asset(&mut self, asset_id: u32) {
        self.custom_materials.retain(|(id, _), _| id != asset_id);
        self.failed_custom_materials
            .retain(|(id, _)| id != asset_id);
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
            let vs_entry = if spec.instanced {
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
            let vertex_buffers = if spec.instanced {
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
                if v.instanced {
                    if let Some(inst) = pipes.instanced.as_mut()
                        && inst
                            .ensure_variant(&mut *ctx, v.blend_mode, v.double_sided, v.mirrored)
                            .is_err()
                    {
                        pipes.instanced = None;
                        self.custom_material_failure_generation =
                            self.custom_material_failure_generation.wrapping_add(1);
                        invalidated = true;
                    }
                } else if pipes
                    .non_instanced
                    .ensure_variant(&mut *ctx, v.blend_mode, v.double_sided, v.mirrored)
                    .is_err()
                {
                    drop(ctx);
                    self.custom_materials.remove(&key);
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
                if dropped_instanced {
                    self.custom_material_failure_generation =
                        self.custom_material_failure_generation.wrapping_add(1);
                }
                self.custom_materials.insert(key, compiled);
                dropped_instanced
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
        self.uploaded_assets.0.borrow_mut().clear();
        self.fallback_white_tex = None;
        self.fallback_normal_tex = None;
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

        if params.draws.len() > MAX_SCENE3D_DRAWS_PER_FRAME {
            return Err(format!(
                "scene3d per-frame draw cap exceeded ({} > {MAX_SCENE3D_DRAWS_PER_FRAME})",
                params.draws.len()
            ));
        }

        let want_shadow =
            params.directional_shadow && params.draws.iter().any(draw_casts_directional_shadow);
        if !want_shadow {
            // Release previously allocated directional shadow targets when switching
            // to contact shadows or no shadows so they never remain unaccounted in GPU memory.
            state.shadow_color = None;
            state.shadow_depth = None;
            state.shadow_ubos.clear();
        }

        let (confirmed_max_samples, memoryless_targets) = {
            let ctx = ore.borrow();
            (
                ore_confirmed_max_samples(&*ctx),
                ore_supports_memoryless_render_targets(&*ctx),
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
        let (unique_inst_streams, unique_cached_inst_streams, draw_inst_vb_slots) =
            dedup_scene3d_instance_slots(params.draws, &ordered_indices);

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
        let frame_ubo_bytes: u64 = (ordered_indices.len() as u64)
            .saturating_mul(SCENE3D_UBO_BYTE_SIZE as u64)
            .saturating_add(
                (shadow_caster_count as u64).saturating_mul(SCENE3D_SHADOW_UBO_BYTE_SIZE as u64),
            )
            .saturating_add(ordered_indices.iter().fold(0u64, |acc, &idx| {
                acc.saturating_add(
                    params.draws[idx]
                        .custom_material
                        .as_ref()
                        .map_or(0u64, |m| m.inputs_ubo.len() as u64),
                )
            }));
        let dynamic_and_instance_bytes: u64 = unique_dyn_streams
            .iter()
            .chain(unique_inst_streams.iter())
            .fold(0u64, |acc, s| acc.saturating_add(s.len() as u64))
            .saturating_add(
                unique_cached_inst_streams
                    .values()
                    .fold(0u64, |acc, &(_, s)| acc.saturating_add(s.len() as u64)),
            );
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

        // Pre-flight check static glTF geometry & texture cache budget across all
        // referenced models in this frame BEFORE allocating GPU targets or buffers.
        let mut frame_asset_bytes_by_id: CompactU64HashMap<u32, u64> = CompactU64HashMap::new();
        let mut frame_static_asset_bytes = 0u64;
        for asset in params.assets {
            if !frame_asset_bytes_by_id.contains_key(&asset.asset_id) {
                let bytes = estimate_model_asset_gpu_bytes(asset.primitives, asset.images);
                frame_asset_bytes_by_id.insert(asset.asset_id, bytes);
                frame_static_asset_bytes = frame_static_asset_bytes.saturating_add(bytes);
            }
        }
        let single_static_asset = frame_asset_bytes_by_id.len() == 1;
        let frame_static_limit = shared_model3d_cache_limit(single_static_asset);
        if frame_static_asset_bytes > frame_static_limit {
            return Err(format!(
                "scene3d static glTF GPU cache budget exceeded ({frame_static_asset_bytes} > {frame_static_limit} bytes)"
            ));
        }

        // Reclaim unused dynamic/instance/UBO pool tail slots and shrink oversized
        // retained buffers (including retained procedural meshes) if keeping them
        // would push retained GPU memory over `MAX_SCENE3D_AGGREGATE_GPU_BYTES`.
        state.dynamic_vbs.truncate(unique_dyn_streams.len());
        state.instance_vbs.truncate(unique_inst_streams.len());
        state.draw_ubos.truncate(ordered_indices.len());
        state.material_ubos.truncate(ordered_indices.len());
        state.shadow_ubos.truncate(shadow_caster_count);
        {
            let mut projected_retained = target_bytes.saturating_add(frame_ubo_bytes);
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
                .saturating_add(slice_pool_retained_bytes(
                    &state.dynamic_vbs,
                    &unique_dyn_streams,
                ))
                .saturating_add(slice_pool_retained_bytes(
                    &state.instance_vbs,
                    &unique_inst_streams,
                ));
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
            for (i, &draw_idx) in ordered_indices.iter().enumerate() {
                let needed = params.draws[draw_idx]
                    .custom_material
                    .as_ref()
                    .map_or(0u64, |m| m.inputs_ubo.len() as u64);
                let cap = state
                    .material_ubos
                    .get(i)
                    .and_then(|o| o.as_ref())
                    .map_or(0u64, |(_, c)| u64::from(*c));
                if cap > needed {
                    projected_retained = projected_retained.saturating_add(cap - needed);
                }
            }
            if projected_retained > MAX_SCENE3D_AGGREGATE_GPU_BYTES {
                let mut excess = projected_retained - MAX_SCENE3D_AGGREGATE_GPU_BYTES;
                // First drop unreferenced retained procedural meshes.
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
                shrink_slice_pool(&mut state.dynamic_vbs, &unique_dyn_streams, &mut excess);
                shrink_slice_pool(&mut state.instance_vbs, &unique_inst_streams, &mut excess);
                for (slot, &draw_idx) in state.material_ubos.iter_mut().zip(ordered_indices.iter())
                {
                    if excess == 0 {
                        break;
                    }
                    let needed = params.draws[draw_idx]
                        .custom_material
                        .as_ref()
                        .map_or(0u64, |m| m.inputs_ubo.len() as u64);
                    if let Some((_, cap)) = slot.as_ref() {
                        let cap_u64 = u64::from(*cap);
                        if cap_u64 > needed {
                            *slot = None;
                            excess = excess.saturating_sub(cap_u64 - needed);
                        }
                    }
                }
            }
        }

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
            let (resolved_draws, resolved_shadow_draws) = {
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
                let resolved_draws: Vec<usize> = ordered_indices
                    .iter()
                    .copied()
                    .filter(|&draw_idx| params.draws.get(draw_idx).is_some_and(&draw_will_resolve))
                    .collect();
                let resolved_shadow_draws: Vec<usize> = if want_shadow && !shadow_casters.is_empty()
                {
                    shadow_casters
                        .iter()
                        .map(|&(_, draw_idx)| draw_idx)
                        .filter(|&draw_idx| {
                            params.draws.get(draw_idx).is_some_and(&draw_will_resolve)
                        })
                        .collect()
                } else {
                    Vec::new()
                };
                (resolved_draws, resolved_shadow_draws)
            };
            // Pass 1: Compile any uncompiled custom Material3d shaders and ONLY
            // the exact `(blend_mode, double_sided, mirrored, instanced)`
            // variants referenced by resolved draws. If an instanced custom
            // variant fails, drop `instanced` so instanced draws fall back to
            // built-in PBR; if a non-instanced custom variant fails, evict the
            // custom material so ALL resolved draws sharing it (including
            // earlier draws in this frame) fall back cleanly to built-in PBR in
            // Pass 2.
            for &draw_idx in &resolved_draws {
                let Some(draw) = params.draws.get(draw_idx) else {
                    continue;
                };
                if let Some(ref mat) = draw.custom_material {
                    let wants_inst = effective_draw_instance_count(draw) > 0;
                    let variant = CustomMaterialVariantSpec {
                        blend_mode: draw.blend_mode,
                        double_sided: draw.double_sided,
                        mirrored: draw.mirrored,
                        instanced: wants_inst,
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
            for &draw_idx in &resolved_draws {
                let Some(draw) = params.draws.get(draw_idx) else {
                    continue;
                };
                let wants_inst = effective_draw_instance_count(draw) > 0;
                let has_surviving_custom = draw.custom_material.as_ref().is_some_and(|m| {
                    self.custom_materials
                        .get(&(m.asset_id, sample_count))
                        .is_some_and(|p| !wants_inst || p.instanced.is_some())
                });
                if !has_surviving_custom
                    && let Some(pbr_pipes) = self.pbr_pipelines.get_mut(&sample_count)
                {
                    let use_inst = wants_inst && pbr_pipes.instanced.is_some();
                    pbr_pipes.variants_mut(use_inst).ensure_variant(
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
                for &draw_idx in &resolved_shadow_draws {
                    let Some(draw) = params.draws.get(draw_idx) else {
                        continue;
                    };
                    let wants_inst = effective_draw_instance_count(draw) > 0;
                    let use_inst = wants_inst && shadow_pipes.instanced.is_some();
                    shadow_pipes.variants_mut(use_inst).ensure_variant(
                        &mut *ctx,
                        draw.double_sided,
                        draw.mirrored,
                    )?;
                }
            }
        }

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
                    ensure_shadow_targets(
                        &mut *ctx,
                        &mut state.shadow_color,
                        &mut state.shadow_depth,
                    )?;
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
                for asset in params.assets {
                    if !uploaded_assets.contains_key(&asset.asset_id) {
                        let asset_bytes = frame_asset_bytes_by_id
                            .get(&asset.asset_id)
                            .copied()
                            .unwrap_or_else(|| {
                                estimate_model_asset_gpu_bytes(asset.primitives, asset.images)
                            });
                        if cache_bytes.saturating_add(asset_bytes)
                            > MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                        {
                            let evict_ids: Vec<u32> = uploaded_assets
                                .keys()
                                .filter(|k| !frame_asset_bytes_by_id.contains_key(k))
                                .collect();
                            for k in evict_ids {
                                if cache_bytes.saturating_add(asset_bytes)
                                    <= MAX_SHARED_MODEL3D_GPU_CACHE_BYTES
                                {
                                    break;
                                }
                                if let Some(removed) = uploaded_assets.remove(&k) {
                                    cache_bytes = cache_bytes.saturating_sub(removed.gpu_bytes);
                                }
                            }
                            if cache_bytes.saturating_add(asset_bytes) > frame_static_limit {
                                return Err(format!(
                                    "scene3d static glTF GPU cache budget exceeded ({} > {frame_static_limit} bytes)",
                                    cache_bytes.saturating_add(asset_bytes)
                                ));
                            }
                        }
                        let uploaded = upload_scene3d_asset(&mut *ctx, asset, asset_bytes)?;
                        cache_bytes = cache_bytes.saturating_add(uploaded.gpu_bytes);
                        uploaded_assets.insert(asset.asset_id, uploaded);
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
            if state.dynamic_vbs.len() < unique_dyn_streams.len() {
                state
                    .dynamic_vbs
                    .resize_with(unique_dyn_streams.len(), || None);
            }
            for (vb_slot, dyn_bytes) in unique_dyn_streams.iter().enumerate() {
                ensure_dynamic_vertex_buffer(
                    &mut *ctx,
                    &mut state.dynamic_vbs[vb_slot],
                    dyn_bytes,
                    "nux.scene3d.dyn_vb",
                )?;
            }

            if state.instance_vbs.len() < unique_inst_streams.len() {
                state
                    .instance_vbs
                    .resize_with(unique_inst_streams.len(), || None);
            }
            for (ib_slot, inst_bytes) in unique_inst_streams.iter().enumerate() {
                ensure_dynamic_vertex_buffer(
                    &mut *ctx,
                    &mut state.instance_vbs[ib_slot],
                    inst_bytes,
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
                let needs_alloc = state
                    .cached_instance_vbs
                    .get(&batch_id)
                    .is_none_or(|(_, cap, _)| *cap < byte_len);
                if needs_alloc {
                    state.cached_instance_vbs.remove(&batch_id);
                    let vb = make_ore_buffer(
                        &mut *ctx,
                        BufferUsage::vertex,
                        inst_bytes,
                        false,
                        "nux.scene3d.cached_inst_vb",
                        "nux.scene3d.cached_inst_vb alloc",
                    )?;
                    state
                        .cached_instance_vbs
                        .insert(batch_id, (vb, byte_len, rev));
                } else if let Some((vb, _, cached_rev)) =
                    state.cached_instance_vbs.get_mut(&batch_id)
                {
                    let _ = vb.update(inst_bytes, byte_len, 0);
                    *cached_rev = rev;
                }
            }
        }

        let uploaded_assets = self.uploaded_assets.0.borrow();

        // ---- Pass 0: Optional 1024x1024 directional shadow map ----
        if want_shadow
            && let Some(ref shadow_pipes) = self.shadow_pipelines
            && let (Some(shadow_color), Some(shadow_depth)) =
                (state.shadow_color.as_ref(), state.shadow_depth.as_ref())
        {
            let shadow_pipes: &CompiledShadowPipelines = shadow_pipes;

            let shadow_bgs: Vec<AnyResourceHandle> = {
                let mut ctx = ore.borrow_mut();
                let Some((_, fallback_white_view)) = self.fallback_white_tex.as_ref() else {
                    return Ok(None);
                };
                let Some(fallback_sampler) = self.fallback_sampler.as_ref() else {
                    return Ok(None);
                };
                let zero = [0u8; SCENE3D_SHADOW_UBO_BYTE_SIZE];
                ensure_ubo_pool(
                    &mut *ctx,
                    &mut state.shadow_ubos,
                    shadow_casters.len(),
                    &zero,
                    "nux.scene3d.shadow_ubo",
                    "scene3d shadow UBO",
                )?;
                let mut bgs = Vec::with_capacity(shadow_casters.len());
                for (si, &(_, draw_idx)) in shadow_casters.iter().enumerate() {
                    let draw = &params.draws[draw_idx];
                    let eff_inst = effective_draw_instance_count(draw);
                    let is_inst = eff_inst > 0 && shadow_pipes.instanced.is_some();
                    let variant_set = shadow_pipes.variants(is_inst);
                    let ubo = &state.shadow_ubos[si];
                    let _ = ubo.update(
                        draw.shadow_ubo_bytes,
                        SCENE3D_SHADOW_UBO_BYTE_SIZE as u32,
                        0,
                    );
                    let asset_opt = draw
                        .texture_asset_id
                        .and_then(|aid| uploaded_assets.get(&aid));
                    let (base_view, base_samp) = resolve_pbr_texture(
                        asset_opt,
                        draw.base_color_texture,
                        fallback_white_view,
                        fallback_sampler,
                    );
                    let ubos = [UBOEntry {
                        slot: 0,
                        buffer: Some(ubo),
                        offset: 0,
                        size: 0,
                    }];
                    let textures = [TexEntry {
                        slot: 1,
                        view: Some(base_view),
                    }];
                    let samplers = [SampEntry {
                        slot: 2,
                        sampler: Some(base_samp),
                    }];
                    let bg = make_ore_bind_group(
                        &mut *ctx,
                        &variant_set.group0_layout,
                        &ubos,
                        &textures,
                        &samplers,
                        "nux.scene3d.shadow_bg0",
                        "scene3d shadow bind group",
                    )?;
                    bgs.push(bg);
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
                    let Some((vb, ib, index_count)) = resolve_draw_buffers(
                        &uploaded_assets,
                        draw,
                        draw_dyn_vb_slots.get(slot_idx).copied().flatten(),
                        &state.dynamic_vbs,
                        &state.procedural_meshes,
                    ) else {
                        continue;
                    };
                    let inst_vb = resolve_instance_vb(
                        draw_inst_vb_slots.get(slot_idx).copied().flatten(),
                        &state.instance_vbs,
                        &state.cached_instance_vbs,
                    );
                    let eff_inst = effective_draw_instance_count(draw);
                    let use_inst =
                        inst_vb.is_some() && eff_inst > 0 && shadow_pipes.instanced.is_some();
                    let variant_set = shadow_pipes.variants(use_inst);
                    let Some(pipeline) = variant_set.pipeline_for(draw.double_sided, draw.mirrored)
                    else {
                        continue;
                    };
                    pass.setPipeline(Some(pipeline));
                    pass.setBindGroup(0, Some(&shadow_bgs[si]), None, 0);
                    pass.setVertexBuffer(0, Some(vb), 0);
                    if use_inst && let Some(ivb) = inst_vb {
                        pass.setVertexBuffer(1, Some(ivb), 0);
                    }
                    pass.setIndexBuffer(Some(ib), IndexFormat::uint32, 0);
                    let instances = if use_inst { eff_inst } else { 1 };
                    pass.drawIndexed(index_count, instances, 0, 0, 0);
                }
                pass.finish();
            }
        }

        // ---- Pass 1: Main color + depth PBR / Material3D pass ----
        let Some(pbr_pipes) = self.pbr_pipelines.get(&sample_count) else {
            return Ok(None);
        };

        let draw_bind_groups: Vec<(
            AnyResourceHandle,
            Option<AnyResourceHandle>,
            Option<u32>,
            bool,
        )> = {
            let mut ctx = ore.borrow_mut();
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
            let shadow_view = if want_shadow && let Some(ref sc) = state.shadow_color {
                &sc.view
            } else {
                fallback_white_view
            };

            let zero = [0u8; SCENE3D_UBO_BYTE_SIZE];
            ensure_ubo_pool(
                &mut *ctx,
                &mut state.draw_ubos,
                ordered_indices.len(),
                &zero,
                "nux.scene3d.globals",
                "scene3d UBO",
            )?;
            if state.material_ubos.len() < ordered_indices.len() {
                state
                    .material_ubos
                    .resize_with(ordered_indices.len(), || None);
            }

            let mut groups = Vec::with_capacity(ordered_indices.len());
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                let draw = &params.draws[draw_idx];
                let wants_inst = effective_draw_instance_count(draw) > 0;
                // If an instanced batch references a custom Material3D shader that lacks
                // `vs_main_instanced`, fall back to the built-in instanced PBR pipeline
                // rather than silently collapsing the batch to a single draw.
                let custom_mat_id =
                    draw.custom_material
                        .as_ref()
                        .map(|m| m.asset_id)
                        .filter(|&aid| {
                            self.custom_materials
                                .get(&(aid, sample_count))
                                .is_some_and(|p| !wants_inst || p.instanced.is_some())
                        });
                let pipes = custom_mat_id
                    .and_then(|aid| self.custom_materials.get(&(aid, sample_count)))
                    .unwrap_or(pbr_pipes);
                let use_inst = wants_inst && pipes.instanced.is_some();
                let variant_set = pipes.variants(use_inst);

                let ubo = &state.draw_ubos[slot_idx];
                let _ = ubo.update(draw.ubo_bytes, SCENE3D_UBO_BYTE_SIZE as u32, 0);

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

                let bg0 = build_scene3d_group0_bind_group(
                    &mut *ctx,
                    &variant_set.group0_layout,
                    ubo,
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
                )?;

                let bg1 = if custom_mat_id.is_some()
                    && let (Some(layout1), Some(mat)) = (
                        variant_set.group1_layout.as_ref(),
                        draw.custom_material.as_ref(),
                    ) {
                    let ubo_bytes = mat.inputs_ubo;
                    let needs_ubo = layout1.bindGroupLayoutBase().is_some_and(|b| {
                        b.entries()
                            .iter()
                            .any(|e| e.binding == 0 && e.kind == BindingKind::uniformBuffer)
                    });
                    if needs_ubo {
                        let mut padded = [0u8; 16];
                        let src: &[u8] = if ubo_bytes.len() >= 16 {
                            ubo_bytes
                        } else {
                            padded[..ubo_bytes.len()].copy_from_slice(ubo_bytes);
                            &padded
                        };
                        ensure_sized_ore_buffer(
                            &mut *ctx,
                            &mut state.material_ubos[slot_idx],
                            BufferUsage::uniform,
                            src,
                            false,
                            "nux.scene3d.material_ubo",
                            "scene3d material UBO",
                        )?;
                    }

                    let mut wrapped_views: Vec<(u8, AnyResourceHandle)> =
                        Vec::with_capacity(mat.user_textures.len());
                    for tex in mat.user_textures {
                        if let Some(view) = wrap_image_for_sampling(&mut *ctx, tex.image) {
                            wrapped_views.push((tex.binding, view));
                        }
                    }

                    let mat_ubo = state.material_ubos[slot_idx].as_ref().map(|(b, _)| b);
                    Some(build_group1_bind_group(
                        &mut *ctx,
                        layout1,
                        mat_ubo,
                        &wrapped_views,
                        fallback_white_view,
                        fallback_sampler,
                        "nux.scene3d.bg1",
                        "scene3d Group 1 bind group",
                    )?)
                } else {
                    None
                };

                groups.push((bg0, bg1, custom_mat_id, use_inst));
            }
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
                let Some((vb, ib, index_count)) = resolve_draw_buffers(
                    &uploaded_assets,
                    draw,
                    draw_dyn_vb_slots.get(slot_idx).copied().flatten(),
                    &state.dynamic_vbs,
                    &state.procedural_meshes,
                ) else {
                    continue;
                };
                let (ref bg0, ref bg1, custom_mat_id, use_inst) = draw_bind_groups[slot_idx];
                let pipes = custom_mat_id
                    .and_then(|aid| self.custom_materials.get(&(aid, sample_count)))
                    .unwrap_or(pbr_pipes);
                let variant_set = pipes.variants(use_inst);
                let Some(pipeline) =
                    variant_set.pipeline_for(draw.blend_mode, draw.double_sided, draw.mirrored)
                else {
                    continue;
                };
                pass.setPipeline(Some(pipeline));
                pass.setBindGroup(0, Some(bg0), None, 0);
                if let Some(bg1) = bg1 {
                    pass.setBindGroup(1, Some(bg1), None, 0);
                }
                pass.setVertexBuffer(0, Some(vb), 0);
                let eff_inst = effective_draw_instance_count(draw);
                let instances = if use_inst
                    && eff_inst > 0
                    && let Some(ivb) = resolve_instance_vb(
                        draw_inst_vb_slots.get(slot_idx).copied().flatten(),
                        &state.instance_vbs,
                        &state.cached_instance_vbs,
                    ) {
                    pass.setVertexBuffer(1, Some(ivb), 0);
                    eff_inst
                } else {
                    1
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

fn resolve_draw_buffers<'a>(
    uploaded_assets: &'a CompactU64HashMap<u32, UploadedModelAsset>,
    draw: &Scene3dPassDraw<'_>,
    dyn_vb_slot: Option<usize>,
    dynamic_vbs: &'a [Option<(AnyResourceHandle, u32)>],
    procedural_meshes: &'a CompactU64HashMap<u64, UploadedProceduralMesh>,
) -> Option<(&'a AnyResourceHandle, &'a AnyResourceHandle, u32)> {
    match draw.geometry {
        Scene3dGeometryRef::ModelPrimitive {
            asset_id,
            primitive_index,
            ..
        } => {
            let asset = uploaded_assets.get(&asset_id)?;
            let prim = asset.primitives.get(primitive_index)?.as_ref()?;
            let vb = if let Some(slot) = dyn_vb_slot
                && let Some((dyn_vb, _)) = dynamic_vbs.get(slot).and_then(|o| o.as_ref())
            {
                dyn_vb
            } else {
                &prim.vertex_buffer
            };
            Some((vb, &prim.index_buffer, prim.index_count))
        }
        Scene3dGeometryRef::ProceduralMesh { mesh_id, .. } => {
            let mesh = procedural_meshes.get(&mesh_id)?;
            Some((&mesh.vertex_buffer, &mesh.index_buffer, mesh.index_count))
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

fn build_scene3d_group0_bind_group(
    ctx: &mut dyn ContextApi,
    layout0: &AnyResourceHandle,
    ubo: &AnyResourceHandle,
    views: [&AnyResourceHandle; 6],
    samplers_in: [&AnyResourceHandle; 6],
) -> Result<AnyResourceHandle, String> {
    let mut ubos = Vec::with_capacity(1);
    let mut textures = Vec::with_capacity(6);
    let mut samplers = Vec::with_capacity(6);
    if let Some(base) = layout0.bindGroupLayoutBase() {
        for entry in base.entries() {
            match (entry.binding, entry.kind) {
                (0, BindingKind::uniformBuffer) => {
                    ubos.push(UBOEntry {
                        slot: 0,
                        buffer: Some(ubo),
                        offset: 0,
                        size: 0,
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
                _ => {}
            }
        }
    } else {
        ubos.push(UBOEntry {
            slot: 0,
            buffer: Some(ubo),
            offset: 0,
            size: 0,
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
    total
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

fn ensure_dynamic_vertex_buffer(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<(AnyResourceHandle, u32)>,
    bytes: &[u8],
    label: &str,
) -> Result<(), String> {
    // Release the old buffer before allocating its replacement so peak GPU
    // memory stays within the aggregate Scene3D budget.
    ensure_sized_ore_buffer(ctx, slot, BufferUsage::vertex, bytes, true, label, label)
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

fn instance_vertex_attributes() -> [VertexAttribute; 5] {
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

#[allow(clippy::too_many_arguments)]
fn build_color_variant_set(
    ctx: &mut dyn ContextApi,
    vs_mod: &AnyResourceHandle,
    vs_entry: &str,
    fs_mod: &AnyResourceHandle,
    fs_entry: &str,
    format: TextureFormat,
    sample_count: u32,
    instanced: bool,
    label: &str,
) -> Result<PipelineVariantSet, String> {
    let binding_map = bindingMapForStages(vs_mod.shaderModuleBase(), fs_mod.shaderModuleBase());
    let group0_layout = makeBindGroupLayoutFromBindingMap(
        ctx,
        &binding_map,
        0,
        &[],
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
        &[],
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
        instanced,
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
    instanced: bool,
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
    let (vb_slice, vb_count): (&[VertexBufferLayout<'_>], u32) = if instanced {
        (&buffers_inst, 2)
    } else {
        (&buffers_single, 1)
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

    let mut ctx = ore.borrow_mut();
    let non_instanced = build_color_variant_set(
        &mut *ctx,
        &vs_mod,
        &vs_entry,
        &fs_mod,
        &fs_entry,
        format,
        sample_count,
        false,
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
            true,
            label,
        )?)
    } else {
        None
    };

    Ok(CompiledScene3dPipelines {
        _shader: shader,
        non_instanced,
        instanced,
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
        if v.instanced {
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
    instanced: bool,
) -> Result<ShadowVariantSet, String> {
    let binding_map = bindingMapForStages(vs_mod.shaderModuleBase(), fs_mod.shaderModuleBase());
    let group0_layout = makeBindGroupLayoutFromBindingMap(
        ctx,
        &binding_map,
        0,
        &[],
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
        instanced,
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
    instanced: bool,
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
    let (vb_slice, vb_count): (&[VertexBufferLayout<'_>], u32) = if instanced {
        (&buffers_inst, 2)
    } else {
        (&buffers_single, 1)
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

    let mut ctx = ore.borrow_mut();
    let non_instanced =
        build_shadow_variant_set(&mut *ctx, &vs_mod, &vs_entry, &fs_mod, &fs_entry, false)?;
    let instanced = if let Some((vs_im, vs_ie)) = vs_inst {
        Some(build_shadow_variant_set(
            &mut *ctx, &vs_im, &vs_ie, &fs_mod, &fs_entry, true,
        )?)
    } else {
        None
    };

    Ok(CompiledShadowPipelines {
        _shader: shader,
        non_instanced,
        instanced,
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
) -> (Vec<&'a [u8]>, Vec<Option<usize>>) {
    let mut interner = SliceSlotInterner::new();
    let mut draw_slots: Vec<Option<usize>> = Vec::with_capacity(ordered_indices.len());
    for &draw_idx in ordered_indices {
        let slot = match draws[draw_idx].geometry {
            Scene3dGeometryRef::ModelPrimitive {
                dynamic_vertex_bytes: Some(bytes),
                ..
            } if !bytes.is_empty() => Some(interner.intern(bytes)),
            _ => None,
        };
        draw_slots.push(slot);
    }
    (interner.into_unique(), draw_slots)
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
            pbr.variants_mut(false)
                .ensure_variant(&mut *ctx, Scene3dBlendMode::Opaque, false, false)
                .expect("opaque ccw");
            pbr.variants_mut(false)
                .ensure_variant(&mut *ctx, Scene3dBlendMode::Opaque, false, false)
                .expect("cached opaque ccw");
        }
        assert_eq!(ctx_concrete.borrow().pipeline_compiles, 1);
        assert!(
            pbr.variants(false)
                .pipeline_for(Scene3dBlendMode::Opaque, false, false)
                .is_some()
        );
        assert!(
            pbr.variants(false)
                .pipeline_for(Scene3dBlendMode::AlphaBlend, false, false)
                .is_none()
        );
        assert!(
            pbr.variants(true)
                .pipeline_for(Scene3dBlendMode::Opaque, false, false)
                .is_none()
        );

        // Distinct blend/cull/winding/instancing combinations compile once each.
        {
            let mut ctx = ctx_concrete.borrow_mut();
            pbr.variants_mut(false)
                .ensure_variant(&mut *ctx, Scene3dBlendMode::AlphaBlend, true, true)
                .expect("blend double-sided cw");
            pbr.variants_mut(true)
                .ensure_variant(&mut *ctx, Scene3dBlendMode::Additive, false, true)
                .expect("instanced additive cw");
            shadow
                .variants_mut(false)
                .ensure_variant(&mut *ctx, false, false)
                .expect("shadow ccw");
            shadow
                .variants_mut(false)
                .ensure_variant(&mut *ctx, false, false)
                .expect("cached shadow ccw");
            shadow
                .variants_mut(true)
                .ensure_variant(&mut *ctx, true, true)
                .expect("instanced shadow double-sided cw");
        }
        assert_eq!(ctx_concrete.borrow().pipeline_compiles, 5);
        assert!(shadow.variants(false).pipeline_for(false, false).is_some());
        assert!(shadow.variants(false).pipeline_for(true, false).is_none());
        assert!(shadow.variants(true).pipeline_for(true, true).is_some());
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
}
