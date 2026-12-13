//! ORE GPU executor for native `<model3d>` glTF 2.0 metallic-roughness PBR rendering.
//!
//! Runs directly on the active [`OreContextHandle`] exposed by [`Factory::ore`]
//! across WebGPU, WebGL2, Apple Metal, and Android Vulkan SPIR-V — zero Luau VM,
//! zero `wgpu` dependency. On headless/recording factories (`factory.ore().is_none()`),
//! returns `Ok(None)` cleanly.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::rc::Rc;

use nuxie_ore_metal::bind_group_layout::{bindingMapForStages, makeBindGroupLayoutFromBindingMap};
use nuxie_ore_metal::context::ContextApi;
use nuxie_ore_metal::gpu_resource::AnyResourceHandle;
use nuxie_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nuxie_ore_metal::types::{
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
use crate::shader_hook_runner::{
    RetainedTarget, decode_hook_artifact, ensure_retained_target, wrap_image_for_sampling,
};
use crate::{
    Factory, GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection, GpuCanvasShaderProfile,
    GpuCanvasShaderProvenance, GpuCanvasShaderStage, OreContextHandle, RenderCanvasHandle,
    RenderImage,
};

const MODEL3D_LABEL: &str = "nuxie.model3d.pbr";
const MODEL3D_SHADER_ASSET_ID: u32 = u32::MAX - 1;
const MODEL3D_VERTEX_STRIDE: u32 = 48;
pub const MODEL3D_UBO_BYTE_SIZE: usize = 304;
const ROW_ALIGNMENT: u32 = 256;

/// SHA-256 of the exact repository-embedded, unsigned-enveloped
/// `crates/nuxie-model3d/shaders/model3d_pbr.rstb` binary. Only bytes matching
/// this exact digest are granted built-in native Metal/Vulkan provenance.
const BUILTIN_MODEL3D_PBR_SHA256: [u8; 32] = [
    0x25, 0xf6, 0x3d, 0x83, 0xf2, 0x8a, 0xa5, 0xc1, 0xb9, 0xfe, 0x59, 0xa7, 0x13, 0x94, 0xb1, 0x22,
    0x1d, 0xf5, 0x23, 0xb1, 0xa4, 0x52, 0xdf, 0x65, 0xa7, 0x52, 0x60, 0xdd, 0x22, 0x7c, 0xb2, 0xa0,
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
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Model3dSamplerSpec {
    pub wrap_u: Model3dAddressMode,
    pub wrap_v: Model3dAddressMode,
    pub min_filter: Model3dFilterMode,
    pub mag_filter: Model3dFilterMode,
}

/// Encoded glTF image bytes + sampler settings for one texture slot.
pub struct Model3dTextureData<'a> {
    pub image_bytes: &'a [u8],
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
    /// Squared distance from the camera to this draw's world-space centroid,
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
}

/// Inputs for executing one `<model3d>` PBR pass on ORE.
pub struct Model3dPassParams<'a> {
    pub asset_id: u32,
    pub pbr_shader_rstb: &'a [u8],
    pub primitives: &'a [Model3dMeshPrimitiveData<'a>],
    pub textures: &'a [Model3dTextureData<'a>],
    pub draws: &'a [Model3dPassDraw<'a>],
    pub width: u32,
    pub height: u32,
}

struct UploadedPrimitive {
    vertex_buffer: AnyResourceHandle,
    index_buffer: AnyResourceHandle,
    index_count: u32,
}

struct UploadedModelTexture {
    _image: Rc<dyn RenderImage>,
    view: AnyResourceHandle,
    sampler: AnyResourceHandle,
}

struct UploadedModelAsset {
    primitives: Vec<Option<UploadedPrimitive>>,
    textures: Vec<Option<UploadedModelTexture>>,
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

struct RetainedDepthTarget {
    _texture: AnyResourceHandle,
    view: AnyResourceHandle,
    width: u32,
    height: u32,
}

/// Per-`<model3d>` instance retained GPU targets (color canvas, depth buffer,
/// and per-draw UBO ring so deferred recorded passes never alias uniform data).
#[derive(Default)]
pub struct Model3dSurfaceState {
    color: Option<RetainedTarget>,
    depth: Option<RetainedDepthTarget>,
    draw_ubos: Vec<AnyResourceHandle>,
    dynamic_vbs: Vec<Option<(AnyResourceHandle, u32)>>,
}

impl Model3dSurfaceState {
    pub fn current_canvas(&self) -> Option<&RenderCanvasHandle> {
        self.color.as_ref().map(|t| &t.canvas)
    }
}

/// Shared ORE PBR pipeline and uploaded mesh/texture cache for all `<model3d>`
/// instances owned by a scene.
#[derive(Default)]
pub struct Model3dGpuCache {
    pipelines: Option<CompiledPbrPipelines>,
    uploaded_assets: HashMap<u32, UploadedModelAsset>,
    fallback_white_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
    fallback_sampler: Option<AnyResourceHandle>,
}

impl Model3dGpuCache {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn invalidate_asset(&mut self, asset_id: u32) {
        self.uploaded_assets.remove(&asset_id);
    }

    pub fn clear(&mut self) {
        self.pipelines = None;
        self.uploaded_assets.clear();
        self.fallback_white_tex = None;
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
        let (profile, target_format) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
            )
        };

        if self.pipelines.is_none() {
            self.pipelines = Some(compile_pbr_pipelines(
                &ore,
                params.pbr_shader_rstb,
                profile,
                target_format,
            )?);
        }

        ensure_retained_target(factory, &ore, &mut state.color, params.width, params.height)?;

        let Some(pipelines) = self.pipelines.as_ref() else {
            return Ok(None);
        };

        // Upload mesh buffers and decode embedded glTF PBR textures for `asset_id`
        // once (preserving 1:1 indices) and reuse across all frames and instances.
        if !self.uploaded_assets.contains_key(&params.asset_id) {
            let decoded_images: Vec<Option<Rc<dyn RenderImage>>> = params
                .textures
                .iter()
                .map(|tex| {
                    if tex.image_bytes.is_empty() {
                        None
                    } else {
                        factory.decode_image(tex.image_bytes).ok().map(Rc::from)
                    }
                })
                .collect();

            let mut ctx = ore.borrow_mut();
            let mut uploaded_prims = Vec::with_capacity(params.primitives.len());
            for prim in params.primitives {
                if prim.vertex_bytes.is_empty()
                    || prim.index_bytes.is_empty()
                    || prim.index_count == 0
                {
                    uploaded_prims.push(None);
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
                    .ok_or_else(|| format!("model3d vertex buffer failed: {}", ctx.lastError()))?;
                ctx.clearLastError();
                let ib = ctx
                    .makeBuffer(&BufferDesc {
                        usage: BufferUsage::index,
                        size: prim.index_bytes.len() as u32,
                        data: Some(prim.index_bytes),
                        immutable: true,
                        label: Some("nux.model3d.ib"),
                    })
                    .ok_or_else(|| format!("model3d index buffer failed: {}", ctx.lastError()))?;
                uploaded_prims.push(Some(UploadedPrimitive {
                    vertex_buffer: vb,
                    index_buffer: ib,
                    index_count: prim.index_count,
                }));
            }

            let mut uploaded_textures = Vec::with_capacity(params.textures.len());
            for (tex, decoded) in params.textures.iter().zip(decoded_images) {
                let uploaded_tex = decoded.and_then(|image| {
                    let view = wrap_image_for_sampling(&mut *ctx, image.as_ref())?;
                    let sampler = make_model3d_sampler(&mut *ctx, tex.sampler).ok()?;
                    Some(UploadedModelTexture {
                        _image: image,
                        view,
                        sampler,
                    })
                });
                uploaded_textures.push(uploaded_tex);
            }

            self.uploaded_assets.insert(
                params.asset_id,
                UploadedModelAsset {
                    primitives: uploaded_prims,
                    textures: uploaded_textures,
                },
            );
        }

        let Some(uploaded_asset) = self.uploaded_assets.get(&params.asset_id) else {
            return Ok(None);
        };
        let uploaded = &uploaded_asset.primitives;
        if !uploaded.iter().any(Option::is_some) {
            return Ok(None);
        }

        // Order draws: opaque/masked first, then alpha-blended sorted back-to-front
        // (descending `sort_depth` = farther from camera drawn first).
        let mut ordered_indices: Vec<usize> = (0..params.draws.len()).collect();
        ordered_indices.sort_by(|&a, &b| {
            let da = &params.draws[a];
            let db = &params.draws[b];
            match da.alpha_blend.cmp(&db.alpha_blend) {
                Ordering::Equal if da.alpha_blend => db
                    .sort_depth
                    .partial_cmp(&da.sort_depth)
                    .unwrap_or(Ordering::Equal),
                other => other,
            }
        });

        let bind_groups: Vec<AnyResourceHandle> = {
            let mut ctx = ore.borrow_mut();
            ensure_depth_target(&mut *ctx, &mut state.depth, params.width, params.height)?;
            if self.fallback_white_tex.is_none() {
                self.fallback_white_tex = Some(make_fallback_white_texture(&mut *ctx)?);
            }
            if self.fallback_sampler.is_none() {
                self.fallback_sampler = Some(make_model3d_sampler(
                    &mut *ctx,
                    Model3dSamplerSpec::default(),
                )?);
            }
            let Some((_, fallback_view)) = self.fallback_white_tex.as_ref() else {
                return Ok(None);
            };
            let Some(fallback_sampler) = self.fallback_sampler.as_ref() else {
                return Ok(None);
            };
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
            if state.dynamic_vbs.len() < ordered_indices.len() {
                state
                    .dynamic_vbs
                    .resize_with(ordered_indices.len(), || None);
            }

            let mut groups = Vec::with_capacity(ordered_indices.len());
            for (slot_idx, &draw_idx) in ordered_indices.iter().enumerate() {
                let draw = &params.draws[draw_idx];
                if let Some(dyn_bytes) = draw.dynamic_vertex_bytes
                    && !dyn_bytes.is_empty()
                {
                    let byte_len = dyn_bytes.len() as u32;
                    let needs_alloc = state.dynamic_vbs[slot_idx]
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
                        state.dynamic_vbs[slot_idx] = Some((vb, byte_len));
                    } else if let Some((vb, _)) = &state.dynamic_vbs[slot_idx] {
                        let _ = vb.update(dyn_bytes, byte_len, 0);
                    }
                }

                let ubo = &state.draw_ubos[slot_idx];
                let _ = ubo.update(draw.ubo_bytes, MODEL3D_UBO_BYTE_SIZE as u32, 0);
                let ubos = [UBOEntry {
                    slot: 0,
                    buffer: Some(ubo),
                    offset: 0,
                    size: 0,
                }];
                let resolve_tex = |idx: Option<usize>| -> (&AnyResourceHandle, &AnyResourceHandle) {
                    if let Some(t) = idx
                        .and_then(|i| asset_textures.get(i))
                        .and_then(|o| o.as_ref())
                    {
                        (&t.view, &t.sampler)
                    } else {
                        (fallback_view, fallback_sampler)
                    }
                };
                let (base_view, base_samp) = resolve_tex(draw.base_color_texture);
                let (mr_view, mr_samp) = resolve_tex(draw.metallic_roughness_texture);
                let (em_view, em_samp) = resolve_tex(draw.emissive_texture);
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
                ];
                let samp_entries = [
                    SampEntry {
                        slot: 4,
                        sampler: Some(base_samp),
                    },
                    SampEntry {
                        slot: 5,
                        sampler: Some(mr_samp),
                    },
                    SampEntry {
                        slot: 6,
                        sampler: Some(em_samp),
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
        pass_desc.colorAttachments[0] = ColorAttachment {
            view: Some(&color_target.view),
            resolveTarget: None,
            loadOp: LoadOp::clear,
            storeOp: StoreOp::store,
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
                let vb = if draw.dynamic_vertex_bytes.is_some()
                    && let Some((dyn_vb, _)) =
                        state.dynamic_vbs.get(slot_idx).and_then(|s| s.as_ref())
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
    let provenance = if digest == BUILTIN_MODEL3D_PBR_SHA256 {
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

fn make_model3d_sampler(
    ctx: &mut dyn ContextApi,
    spec: Model3dSamplerSpec,
) -> Result<AnyResourceHandle, String> {
    ctx.clearLastError();
    ctx.makeSampler(&SamplerDesc {
        minFilter: map_filter_mode(spec.min_filter),
        magFilter: map_filter_mode(spec.mag_filter),
        wrapU: map_wrap_mode(spec.wrap_u),
        wrapV: map_wrap_mode(spec.wrap_v),
        maxLod: 0.0,
        ..SamplerDesc::default()
    })
    .ok_or_else(|| format!("model3d sampler failed: {}", ctx.lastError()))
}

fn make_fallback_white_texture(
    ctx: &mut dyn ContextApi,
) -> Result<(AnyResourceHandle, AnyResourceHandle), String> {
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width: 1,
            height: 1,
            format: TextureFormat::rgba8unorm,
            numMipmaps: 1,
            label: Some("nux.model3d.fallback_white"),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("model3d fallback texture failed: {}", ctx.lastError()))?;
    let mut padded = vec![0u8; ROW_ALIGNMENT as usize];
    padded[0..4].copy_from_slice(&[255, 255, 255, 255]);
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

fn ensure_depth_target(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<RetainedDepthTarget>,
    width: u32,
    height: u32,
) -> Result<(), String> {
    if slot
        .as_ref()
        .is_some_and(|d| d.width == width && d.height == height)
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
            sampleCount: 1,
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
    });
    Ok(())
}

fn compile_pbr_pipelines(
    ore: &OreContextHandle,
    rstb_bytes: &[u8],
    profile: GpuCanvasShaderProfile,
    format: TextureFormat,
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
            sampleCount: 1,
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

    #[test]
    fn embedded_pbr_rstb_decodes_on_all_four_profiles() {
        for profile in [
            GpuCanvasShaderProfile::WebGpu,
            GpuCanvasShaderProfile::WebGl2,
            GpuCanvasShaderProfile::TrustedAppleMetal,
            GpuCanvasShaderProfile::TrustedVulkanSpirV,
        ] {
            let decoded = decode_builtin_pbr_artifact(nuxie_model3d::PBR_SHADER_RSTB, profile);
            assert!(
                decoded.is_ok(),
                "embedded model3d_pbr.rstb failed to decode on {profile:?}: {:?}",
                decoded.err()
            );
        }
    }

    #[test]
    fn non_builtin_bytes_are_rejected_on_native_profiles() {
        let mut tampered = nuxie_model3d::PBR_SHADER_RSTB.to_vec();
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
}
