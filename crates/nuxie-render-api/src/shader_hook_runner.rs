//! ORE GPU executor for Primer declarative shader hooks (`Surface`,
//! `LayerEffect`, `Paint`) decoded from RSTB v4 + `NXIF` artifacts.
//!
//! Runs directly on the active [`OreContextHandle`] exposed by [`Factory::ore`]
//! across WebGPU, WebGL2, Apple Metal, and Vulkan SPIR-V — zero Luau VM, zero
//! `wgpu` dependency. On headless/recording factories (`factory.ore().is_none()`),
//! returns `Ok(None)` cleanly.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use nuxie_ore_metal::bind_group_layout::{bindingMapForStages, makeBindGroupLayoutFromBindingMap};
use nuxie_ore_metal::context::{CanvasImageInfo, ContextApi};
use nuxie_ore_metal::gpu_resource::AnyResourceHandle;
use nuxie_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nuxie_ore_metal::types::{
    BindGroupDesc, BindingKind, BlendFactor, BlendOp, BlendState, BufferDesc, BufferUsage,
    ClearColor, ColorAttachment, ColorTargetState, ColorWriteMask, CullMode, FaceWinding, Filter,
    IndexFormat, LoadOp, PipelineDesc, RenderPassDesc, SampEntry, SamplerDesc, StoreOp, TexEntry,
    TextureDataDesc, TextureDesc, TextureFormat, TextureViewDesc, UBOEntry, VertexAttribute,
    VertexBufferLayout, VertexFormat, VertexStepMode, WrapMode,
};

use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::nxif::{NuxFrameUniforms, ShaderGeometryKind, ShaderHookKind, ShaderInterface};
use crate::shader_asset::{
    RSTB_MAGIC, RstbIndex, WEBGL2_BINDING_MAP_TARGET, WEBGL2_FRAGMENT_FIXUP_TARGET,
    WEBGL2_SOURCE_TARGET, WEBGL2_VERTEX_FIXUP_TARGET, WGSL_BINDING_MAP_TARGET, WGSL_SOURCE_TARGET,
    decode_binding_map, decode_per_entry_glsl, decode_whole_module_wgsl,
};
use crate::{
    Factory, GpuCanvasAppleMetalShader, GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection,
    GpuCanvasShaderProfile, GpuCanvasShaderProvenance, GpuCanvasShaderStage,
    GpuCanvasVulkanSpirVShader, GpuCanvasWebGl2Shader, OreContextHandle, RenderCanvasHandle,
    RenderImage, canvas_texture_info,
};

const HOOK_LABEL: &str = "nuxie.shader.hook";
const ROW_ALIGNMENT: u32 = 256;
pub const PAINT_META_BYTE_SIZE: usize = 48;
pub const PAINT_VERTEX_STRIDE: u32 = 40;
/// Upper bound on `vertex_count * instance_count` for `Custom` geometry draws so
/// untrusted scene values cannot trigger GPU stalls or device loss.
pub const MAX_CUSTOM_VERTEX_INVOCATIONS: u64 = 1_000_000;

/// Per-glyph metadata uploaded to `@group(0) @binding(3)` (`NuxPaintMeta`)
/// when executing a `ShaderHookKind::Paint` pass.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintGlyphMeta {
    /// `[min_x, min_y, width, height]` in element-local (text-local) pixels.
    pub glyph_box: [f32; 4],
    pub glyph_index: u32,
    pub glyph_count: u32,
    pub line_index: u32,
    pub index_in_line: u32,
    pub run_index: u32,
}

impl PaintGlyphMeta {
    /// Default full-element metadata (`glyph_index = 0`, `glyph_count = 1`).
    pub fn full_box(logical_width: f32, logical_height: f32) -> Self {
        Self {
            glyph_box: [0.0, 0.0, logical_width, logical_height],
            glyph_index: 0,
            glyph_count: 1,
            line_index: 0,
            index_in_line: 0,
            run_index: 0,
        }
    }
}

/// One vertex of the 5-attribute (`40`-byte) `NuxPaintVert` vertex stream.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PaintVertex {
    pub clip_pos: [f32; 2],
    pub local_pos: [f32; 2],
    pub uv: [f32; 2],
    pub stroke_uv: [f32; 2],
    pub glyph_uv: [f32; 2],
}

impl PaintVertex {
    #[inline]
    pub fn write_le_bytes(&self, out: &mut Vec<u8>) {
        for f in [
            self.clip_pos[0],
            self.clip_pos[1],
            self.local_pos[0],
            self.local_pos[1],
            self.uv[0],
            self.uv[1],
            self.stroke_uv[0],
            self.stroke_uv[1],
            self.glyph_uv[0],
            self.glyph_uv[1],
        ] {
            out.extend_from_slice(&f.to_le_bytes());
        }
    }
}

/// Checks whether a `Custom` shader draw fits within [`MAX_CUSTOM_VERTEX_INVOCATIONS`].
pub fn validate_custom_draw_budget(
    vertex_count: u32,
    instance_count: u32,
) -> Result<(u32, u32), String> {
    let verts = vertex_count.max(1);
    let insts = instance_count.max(1);
    let total = u64::from(verts).saturating_mul(u64::from(insts));
    if total > MAX_CUSTOM_VERTEX_INVOCATIONS {
        return Err(format!(
            "custom shader draw ({verts} vertices x {insts} instances = {total} invocations) exceeds budget of {MAX_CUSTOM_VERTEX_INVOCATIONS}"
        ));
    }
    Ok((verts, insts))
}

/// Geometry dispatch parameters for one shader hook draw.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShaderHookDrawGeometry {
    Quad,
    Grid {
        columns: u32,
        rows: u32,
    },
    Custom {
        vertex_count: u32,
        instance_count: u32,
    },
    /// 2D paint hook (`fn paint(c: NuxPaint) -> vec4<f32>`) supplying the
    /// 5-attribute vertex stream and `NuxPaintMeta` UBO.
    Paint {
        logical_width: f32,
        logical_height: f32,
        /// Optional per-glyph metadata for text `shader-paint` draws.
        /// When `Some`, the quad covers `glyph_box` in text-local space while
        /// keeping `uv` normalized over `[0..logical_width, 0..logical_height]`
        /// and `glyph_uv` normalized over `glyph_box` (`[0..1, 0..1]`).
        glyph_meta: Option<PaintGlyphMeta>,
    },
}

/// Bound Group 1 texture input (`@group(1) @binding(slot)`).
pub struct ShaderHookTextureBinding<'a> {
    pub binding: u8,
    pub image: &'a dyn RenderImage,
}

/// Inputs for executing one shader hook pass on ORE.
pub struct ShaderHookPassParams<'a> {
    pub asset_id: u32,
    pub artifact_bytes: &'a [u8],
    /// Host-issued provenance authorizing native Metal/Vulkan shader execution.
    /// Required on `TrustedAppleMetal` and `TrustedVulkanSpirV` profiles.
    pub provenance: Option<GpuCanvasShaderProvenance>,
    pub interface: &'a ShaderInterface,
    pub frame: NuxFrameUniforms,
    pub inputs_ubo: &'a [u8],
    pub geometry: ShaderHookDrawGeometry,
    /// Optional custom `NuxPaintVert` triangle list overriding the default
    /// `Paint` quad (e.g. arc-length parameterized stroke ribbons with `stroke_uv`).
    pub paint_vertices: Option<&'a [PaintVertex]>,
    pub width: u32,
    pub height: u32,
    pub has_feedback: bool,
    pub layer_canvas: Option<&'a RenderCanvasHandle>,
    pub user_textures: &'a [ShaderHookTextureBinding<'a>],
}

struct CompiledHookPipeline {
    _shader: ExactGpuCanvasShaderOccurrence,
    pipeline: AnyResourceHandle,
    group0_layout: Option<AnyResourceHandle>,
    group1_layout: Option<AnyResourceHandle>,
}

pub(crate) struct RetainedTarget {
    pub(crate) canvas: RenderCanvasHandle,
    pub(crate) view: AnyResourceHandle,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

struct CachedGridMesh {
    columns: u32,
    rows: u32,
    vertex_buffer: AnyResourceHandle,
    index_buffer: AnyResourceHandle,
    index_count: u32,
}

struct CachedPaintQuad {
    logical_width_bits: u32,
    logical_height_bits: u32,
    has_glyph_meta: bool,
    glyph_box_bits: [u32; 4],
    vertex_buffer: AnyResourceHandle,
}

struct CachedPaintMesh {
    vertex_count: u32,
    vertex_buffer: AnyResourceHandle,
}

/// Per-instance retained GPU targets (front + optional ping-pong feedback + grid/paint mesh).
pub struct ShaderHookSurfaceState {
    front: Option<RetainedTarget>,
    prev: Option<RetainedTarget>,
    prev_valid: bool,
    /// `true` after a feedback pass swaps the just-rendered target into `prev`.
    last_rendered_in_prev: bool,
    frame_ubo: Option<AnyResourceHandle>,
    paint_meta_ubo: Option<AnyResourceHandle>,
    inputs_ubo: Option<AnyResourceHandle>,
    inputs_ubo_size: u32,
    grid_mesh: Option<CachedGridMesh>,
    paint_quad: Option<CachedPaintQuad>,
    paint_mesh: Option<CachedPaintMesh>,
}

impl Default for ShaderHookSurfaceState {
    fn default() -> Self {
        Self {
            front: None,
            prev: None,
            prev_valid: false,
            last_rendered_in_prev: false,
            frame_ubo: None,
            paint_meta_ubo: None,
            inputs_ubo: None,
            inputs_ubo_size: 0,
            grid_mesh: None,
            paint_quad: None,
            paint_mesh: None,
        }
    }
}

impl ShaderHookSurfaceState {
    pub fn current_canvas(&self) -> Option<&RenderCanvasHandle> {
        let slot = if self.last_rendered_in_prev {
            &self.prev
        } else {
            &self.front
        };
        slot.as_ref().map(|t| &t.canvas)
    }
}

/// Shared ORE pipeline & fallback-resource cache for all declarative shader
/// hooks owned by one scene.
#[derive(Default)]
pub struct ShaderHookGpuCache {
    pipelines: HashMap<(u32, u8), CompiledHookPipeline>,
    linear_sampler: Option<AnyResourceHandle>,
    fallback_tex: Option<(AnyResourceHandle, AnyResourceHandle)>,
}

impl ShaderHookGpuCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Invalidates any cached pipeline for `asset_id` (e.g. hot-reload).
    pub fn invalidate_asset(&mut self, asset_id: u32) {
        self.pipelines.retain(|&(id, _), _| id != asset_id);
    }

    /// Clears all GPU caches (call on device loss or scene teardown).
    pub fn clear(&mut self) {
        self.pipelines.clear();
        self.linear_sampler = None;
        self.fallback_tex = None;
    }

    /// Renders one shader hook pass into `state.front` on the active ORE context.
    /// Returns `Ok(Some(canvas))` when rendered on GPU, or `Ok(None)` when the
    /// factory has no live ORE context (headless/recording).
    pub fn execute_pass(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut ShaderHookSurfaceState,
        params: &ShaderHookPassParams<'_>,
    ) -> Result<Option<RenderCanvasHandle>, String> {
        if params.width == 0 || params.height == 0 {
            return Ok(None);
        }
        if let ShaderHookDrawGeometry::Custom {
            vertex_count,
            instance_count,
        } = params.geometry
        {
            validate_custom_draw_budget(vertex_count, instance_count)?;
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

        let effective_geometry = if params.interface.hook_kind == ShaderHookKind::Paint
            && !matches!(params.geometry, ShaderHookDrawGeometry::Paint { .. })
        {
            ShaderHookDrawGeometry::Paint {
                logical_width: params.frame.size[0].max(1.0),
                logical_height: params.frame.size[1].max(1.0),
                glyph_meta: None,
            }
        } else {
            params.geometry
        };

        let geom_tag = match effective_geometry {
            ShaderHookDrawGeometry::Quad => 0u8,
            ShaderHookDrawGeometry::Grid { .. } => 1u8,
            ShaderHookDrawGeometry::Custom { .. } => 2u8,
            ShaderHookDrawGeometry::Paint { .. } => 3u8,
        };
        let pipe_key = (params.asset_id, geom_tag);
        if !self.pipelines.contains_key(&pipe_key) {
            let compiled = compile_hook_pipeline(
                &ore,
                params.asset_id,
                params.artifact_bytes,
                params.provenance.clone(),
                profile,
                target_format,
                effective_geometry,
            )?;
            self.pipelines.insert(pipe_key, compiled);
        }

        // Ensure front (and optional prev feedback) render canvases match pixel size.
        let front_reallocated =
            ensure_retained_target(factory, &ore, &mut state.front, params.width, params.height)?;
        if params.has_feedback || params.interface.reads.uses_prev {
            let prev_reallocated = ensure_retained_target(
                factory,
                &ore,
                &mut state.prev,
                params.width,
                params.height,
            )?;
            if front_reallocated || prev_reallocated {
                state.prev_valid = false;
            }
        } else {
            state.prev_valid = false;
        }

        let Some(compiled) = self.pipelines.get(&pipe_key) else {
            return Ok(None);
        };

        {
            let mut ctx = ore.borrow_mut();

            // Shared linear clamp sampler and 1x1 transparent fallback texture.
            if self.linear_sampler.is_none() {
                ctx.clearLastError();
                let s = ctx
                    .makeSampler(&SamplerDesc {
                        minFilter: Filter::linear,
                        magFilter: Filter::linear,
                        wrapU: WrapMode::clampToEdge,
                        wrapV: WrapMode::clampToEdge,
                        maxLod: 0.0,
                        ..SamplerDesc::default()
                    })
                    .ok_or_else(|| format!("shader hook sampler failed: {}", ctx.lastError()))?;
                self.linear_sampler = Some(s);
            }
            if self.fallback_tex.is_none() {
                self.fallback_tex = Some(make_fallback_transparent_texture(&mut *ctx)?);
            }

            // Ensure Group 0 NuxFrame UBO (64 bytes) exists and upload current frame values.
            let frame_bytes = params.frame.to_le_bytes();
            if state.frame_ubo.is_none() {
                ctx.clearLastError();
                let buf = ctx
                    .makeBuffer(&BufferDesc {
                        usage: BufferUsage::uniform,
                        size: NuxFrameUniforms::BYTE_SIZE as u32,
                        data: Some(&frame_bytes),
                        immutable: false,
                        label: Some("nux.frame"),
                    })
                    .ok_or_else(|| format!("NuxFrame UBO failed: {}", ctx.lastError()))?;
                state.frame_ubo = Some(buf);
            } else if let Some(buf) = &state.frame_ubo {
                let _ = buf.update(&frame_bytes, NuxFrameUniforms::BYTE_SIZE as u32, 0);
            }

            // Ensure Paint metadata UBO (48 bytes) and Paint VB when executing Paint hooks.
            let mut use_paint_mesh = false;
            if let ShaderHookDrawGeometry::Paint {
                logical_width,
                logical_height,
                glyph_meta,
            } = effective_geometry
            {
                let resolved_meta = glyph_meta
                    .unwrap_or_else(|| PaintGlyphMeta::full_box(logical_width, logical_height));
                let paint_meta_bytes = pack_paint_meta_ubo(resolved_meta);
                if state.paint_meta_ubo.is_none() {
                    ctx.clearLastError();
                    let buf = ctx
                        .makeBuffer(&BufferDesc {
                            usage: BufferUsage::uniform,
                            size: PAINT_META_BYTE_SIZE as u32,
                            data: Some(&paint_meta_bytes),
                            immutable: false,
                            label: Some("nux.paint_meta"),
                        })
                        .ok_or_else(|| format!("NuxPaintMeta UBO failed: {}", ctx.lastError()))?;
                    state.paint_meta_ubo = Some(buf);
                } else if let Some(buf) = &state.paint_meta_ubo {
                    let _ = buf.update(&paint_meta_bytes, PAINT_META_BYTE_SIZE as u32, 0);
                }

                if let Some(custom_verts) = params.paint_vertices
                    && !custom_verts.is_empty()
                {
                    state.paint_mesh = Some(build_paint_mesh(&mut *ctx, custom_verts)?);
                    use_paint_mesh = true;
                } else {
                    let w_bits = logical_width.to_bits();
                    let h_bits = logical_height.to_bits();
                    let has_glyph_meta = glyph_meta.is_some();
                    let gbox_bits = resolved_meta.glyph_box.map(f32::to_bits);
                    let needs_rebuild = state.paint_quad.as_ref().is_none_or(|q| {
                        q.logical_width_bits != w_bits
                            || q.logical_height_bits != h_bits
                            || q.has_glyph_meta != has_glyph_meta
                            || q.glyph_box_bits != gbox_bits
                    });
                    if needs_rebuild {
                        state.paint_quad = Some(build_paint_quad(
                            &mut *ctx,
                            logical_width,
                            logical_height,
                            glyph_meta,
                        )?);
                    }
                }
            }

            // Ensure Group 1 Inputs UBO exists if ubo_size > 0 and upload packed uniform bytes.
            let ubo_size = params.interface.ubo_size;
            if ubo_size > 0 {
                let upload = if params.inputs_ubo.len() == ubo_size as usize {
                    params.inputs_ubo.to_vec()
                } else {
                    let mut padded = vec![0u8; ubo_size as usize];
                    let copy_len = params.inputs_ubo.len().min(ubo_size as usize);
                    padded[..copy_len].copy_from_slice(&params.inputs_ubo[..copy_len]);
                    padded
                };
                if state.inputs_ubo.is_none() || state.inputs_ubo_size != ubo_size {
                    ctx.clearLastError();
                    let buf = ctx
                        .makeBuffer(&BufferDesc {
                            usage: BufferUsage::uniform,
                            size: ubo_size,
                            data: Some(&upload),
                            immutable: false,
                            label: Some("nux.inputs"),
                        })
                        .ok_or_else(|| format!("Inputs UBO failed: {}", ctx.lastError()))?;
                    state.inputs_ubo = Some(buf);
                    state.inputs_ubo_size = ubo_size;
                } else if let Some(buf) = &state.inputs_ubo {
                    let _ = buf.update(&upload, ubo_size, 0);
                }
            }

            // Ensure subdivided grid mesh if Grid geometry is requested.
            if let ShaderHookDrawGeometry::Grid { columns, rows } = effective_geometry {
                let cols = columns.clamp(1, 256);
                let rows = rows.clamp(1, 256);
                let needs_rebuild = state
                    .grid_mesh
                    .as_ref()
                    .is_none_or(|m| m.columns != cols || m.rows != rows);
                if needs_rebuild {
                    state.grid_mesh = Some(build_grid_mesh(&mut *ctx, cols, rows)?);
                }
            }

            let sampler = self
                .linear_sampler
                .as_ref()
                .ok_or_else(|| "missing linear sampler".to_owned())?;
            let (_, fallback_view) = self
                .fallback_tex
                .as_ref()
                .ok_or_else(|| "missing fallback texture".to_owned())?;

            // Sampled canvas view for Group 0 binding 1 (`nux_layer` or `nux_prev`).
            // Uses the canvas sampling wrap (recording vs immediate) and falls back
            // to transparent until feedback history exists for the current size.
            let owned_layer_view = params
                .layer_canvas
                .and_then(|canvas| wrap_canvas_for_sampling(&mut *ctx, canvas));
            let owned_prev_view = if owned_layer_view.is_none()
                && params.interface.reads.uses_prev
                && state.prev_valid
            {
                state
                    .prev
                    .as_ref()
                    .and_then(|t| wrap_canvas_for_sampling(&mut *ctx, &t.canvas))
            } else {
                None
            };
            let group0_tex_view: &AnyResourceHandle = if let Some(ref lv) = owned_layer_view {
                lv
            } else if let Some(ref pv) = owned_prev_view {
                pv
            } else {
                fallback_view
            };

            let group0 = if let Some(ref layout0) = compiled.group0_layout {
                let mut ubos = Vec::new();
                let mut textures = Vec::new();
                let mut samplers = Vec::new();
                if let Some(base) = layout0.bindGroupLayoutBase() {
                    for entry in base.entries() {
                        match (entry.binding, entry.kind) {
                            (0, BindingKind::uniformBuffer) => {
                                if let Some(ref frame_buf) = state.frame_ubo {
                                    ubos.push(UBOEntry {
                                        slot: 0,
                                        buffer: Some(frame_buf),
                                        offset: 0,
                                        size: 0,
                                    });
                                }
                            }
                            (3, BindingKind::uniformBuffer) => {
                                if let Some(ref meta_buf) = state.paint_meta_ubo {
                                    ubos.push(UBOEntry {
                                        slot: 3,
                                        buffer: Some(meta_buf),
                                        offset: 0,
                                        size: 0,
                                    });
                                }
                            }
                            (1, BindingKind::sampledTexture) => {
                                textures.push(TexEntry {
                                    slot: 1,
                                    view: Some(group0_tex_view),
                                });
                            }
                            (2, BindingKind::sampler) => {
                                samplers.push(SampEntry {
                                    slot: 2,
                                    sampler: Some(sampler),
                                });
                            }
                            _ => {}
                        }
                    }
                }
                ctx.clearLastError();
                let bg = ctx
                    .makeBindGroup(&BindGroupDesc {
                        layout: Some(layout0),
                        ubos: &ubos,
                        uboCount: ubos.len() as u32,
                        textures: &textures,
                        textureCount: textures.len() as u32,
                        samplers: &samplers,
                        samplerCount: samplers.len() as u32,
                        label: Some("nux.group0"),
                    })
                    .ok_or_else(|| format!("Group 0 bind group failed: {}", ctx.lastError()))?;
                Some(bg)
            } else {
                None
            };

            // Import user RenderImage textures for Group 1 bindings 1..=7 through
            // ORE's image-sampling path (matching `Image:view()` across immediate
            // WebGPU/WebGL2 and deferred Metal/Vulkan).
            let mut wrapped_user_views: Vec<(u8, AnyResourceHandle)> = Vec::new();
            for slot in &params.interface.textures {
                if slot.group != 1 || !(1..=7).contains(&slot.binding) {
                    continue;
                }
                if let Some(bound) = params
                    .user_textures
                    .iter()
                    .find(|t| t.binding == slot.binding)
                    && let Some(view) = wrap_image_for_sampling(&mut *ctx, bound.image)
                {
                    wrapped_user_views.push((slot.binding, view));
                }
            }

            let group1 = if let Some(ref layout1) = compiled.group1_layout {
                let mut ubos = Vec::new();
                let mut textures = Vec::new();
                let mut samplers = Vec::new();
                if let Some(base) = layout1.bindGroupLayoutBase() {
                    for entry in base.entries() {
                        match entry.kind {
                            BindingKind::uniformBuffer if entry.binding == 0 => {
                                if let Some(ref inputs_buf) = state.inputs_ubo
                                    && ubo_size > 0
                                {
                                    ubos.push(UBOEntry {
                                        slot: 0,
                                        buffer: Some(inputs_buf),
                                        offset: 0,
                                        size: 0,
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
                ctx.clearLastError();
                let bg = ctx
                    .makeBindGroup(&BindGroupDesc {
                        layout: Some(layout1),
                        ubos: &ubos,
                        uboCount: ubos.len() as u32,
                        textures: &textures,
                        textureCount: textures.len() as u32,
                        samplers: &samplers,
                        samplerCount: samplers.len() as u32,
                        label: Some("nux.group1"),
                    })
                    .ok_or_else(|| format!("Group 1 bind group failed: {}", ctx.lastError()))?;
                Some(bg)
            } else {
                None
            };

            drop(ctx);

            let Some(front_target) = state.front.as_ref() else {
                return Ok(None);
            };
            let mut pass_desc = RenderPassDesc {
                colorCount: 1,
                label: Some(HOOK_LABEL),
                ..RenderPassDesc::default()
            };
            pass_desc.colorAttachments[0] = ColorAttachment {
                view: Some(&front_target.view),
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
                pass.setPipeline(Some(&compiled.pipeline));
                if let Some(ref bg0) = group0 {
                    pass.setBindGroup(0, Some(bg0), None, 0);
                }
                if let Some(ref bg1) = group1 {
                    pass.setBindGroup(1, Some(bg1), None, 0);
                }
                match effective_geometry {
                    ShaderHookDrawGeometry::Quad => {
                        pass.draw(3, 1, 0, 0);
                    }
                    ShaderHookDrawGeometry::Grid { .. } => {
                        if let Some(ref mesh) = state.grid_mesh {
                            pass.setVertexBuffer(0, Some(&mesh.vertex_buffer), 0);
                            pass.setIndexBuffer(Some(&mesh.index_buffer), IndexFormat::uint32, 0);
                            pass.drawIndexed(mesh.index_count, 1, 0, 0, 0);
                        }
                    }
                    ShaderHookDrawGeometry::Custom {
                        vertex_count,
                        instance_count,
                    } => {
                        pass.draw(vertex_count.max(1), instance_count.max(1), 0, 0);
                    }
                    ShaderHookDrawGeometry::Paint { .. } => {
                        if use_paint_mesh {
                            if let Some(ref mesh) = state.paint_mesh {
                                pass.setVertexBuffer(0, Some(&mesh.vertex_buffer), 0);
                                pass.draw(mesh.vertex_count, 1, 0, 0);
                            }
                        } else if let Some(ref quad) = state.paint_quad {
                            pass.setVertexBuffer(0, Some(&quad.vertex_buffer), 0);
                            pass.draw(6, 1, 0, 0);
                        }
                    }
                }
                pass.finish();
            }
        }

        // Swap ping-pong buffers after rendering when feedback is enabled so next
        // frame samples this frame's output via `nux_prev`.
        let rendered_canvas = state.front.as_ref().map(|t| t.canvas.clone());
        if params.has_feedback || params.interface.reads.uses_prev {
            std::mem::swap(&mut state.front, &mut state.prev);
            state.prev_valid = true;
            state.last_rendered_in_prev = true;
        } else {
            state.last_rendered_in_prev = false;
        }

        factory.scrub_state_after_ore();
        Ok(rendered_canvas)
    }
}

fn wrap_canvas_for_sampling(
    ctx: &mut dyn ContextApi,
    canvas: &RenderCanvasHandle,
) -> Option<AnyResourceHandle> {
    let info = canvas_texture_info(canvas);
    if ctx.isRecording() {
        ctx.recordWrapCanvasImage(info)
    } else {
        unsafe { ctx.wrapCanvasSampleView(info) }
    }
}

pub(crate) fn wrap_image_for_sampling(
    ctx: &mut dyn ContextApi,
    image: &dyn RenderImage,
) -> Option<AnyResourceHandle> {
    if ctx.isRecording() {
        if let Some(id) = image.deferred_image_id() {
            ctx.recordWrapImageView(id, image.width(), image.height())
        } else {
            ctx.recordWrapForeignImageView(CanvasImageInfo {
                identity: image.image_identity(),
                width: image.width(),
                height: image.height(),
                owner: Rc::new(image.retain_image()),
            })
        }
    } else {
        let info = image.ore_texture_info()?;
        if info.texture.is_null() {
            return None;
        }
        unsafe { ctx.wrapImageSampleView(info) }
    }
}

/// Ensures `slot` holds a render canvas target of `(width, height)`.
/// Returns `Ok(true)` if a new target was allocated (resized or first creation).
pub(crate) fn ensure_retained_target(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    slot: &mut Option<RetainedTarget>,
    width: u32,
    height: u32,
) -> Result<bool, String> {
    if slot
        .as_ref()
        .is_some_and(|t| t.width == width && t.height == height)
    {
        if let Some(t) = slot.as_ref() {
            factory.ensure_canvas_backing(&t.canvas);
        }
        return Ok(false);
    }
    let canvas = if factory.deferred_canvas_host().is_some() {
        factory.make_deferred_render_canvas(width, height)
    } else {
        factory.make_render_canvas(width, height)
    }
    .map_err(|e| format!("shader hook render canvas failed: {e}"))?;
    let canvas: RenderCanvasHandle = Rc::new(RefCell::new(canvas));
    factory.ensure_canvas_backing(&canvas);
    let info = canvas_texture_info(&canvas);
    let view = unsafe { ore.borrow_mut().wrapCanvasTextureInfo(info) }
        .ok_or_else(|| "shader hook render canvas could not be wrapped".to_owned())?;
    *slot = Some(RetainedTarget {
        canvas,
        view,
        width,
        height,
    });
    Ok(true)
}

fn compile_hook_pipeline(
    ore: &OreContextHandle,
    asset_id: u32,
    artifact_bytes: &[u8],
    provenance: Option<GpuCanvasShaderProvenance>,
    profile: GpuCanvasShaderProfile,
    format: TextureFormat,
    geometry: ShaderHookDrawGeometry,
) -> Result<CompiledHookPipeline, String> {
    let artifact = decode_hook_artifact(asset_id, artifact_bytes, provenance, profile)?;
    let shader = {
        let mut ctx = ore.borrow_mut();
        ExactGpuCanvasShaderOccurrence::compile(&mut *ctx, profile, &artifact, Rc::new(()))
            .map_err(|e| format!("shader hook compile failed: {e}"))?
    };

    let pick_entry = |stage: GpuCanvasShaderStage,
                      canonical: &str|
     -> Result<(AnyResourceHandle, String), String> {
        let entry = shader
            .entries()
            .iter()
            .find(|e| e.stage == stage && e.logical_entry_point == canonical)
            .or_else(|| shader.entries().iter().find(|e| e.stage == stage))
            .ok_or_else(|| format!("shader hook missing {stage:?} entry point"))?;
        let sel = GpuCanvasShaderEntrySelection {
            logical_entry_point: entry.logical_entry_point.clone(),
            physical_entry_point: entry.physical_entry_point.clone(),
        };
        let (module, resolved) = shader
            .module_for(stage, Some(&sel))
            .map_err(|e| format!("shader hook entry lookup failed: {e}"))?;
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
    );
    let group1_layout = makeBindGroupLayoutFromBindingMap(
        &mut *ctx,
        &binding_map,
        1,
        &[],
        vs_mod.shaderModuleBase(),
        fs_mod.shaderModuleBase(),
        Some(vs_entry.as_str()),
        Some(fs_entry.as_str()),
    );

    let mut layout_refs: Vec<Option<&AnyResourceHandle>> = Vec::new();
    if group1_layout.is_some() {
        layout_refs.push(group0_layout.as_ref());
        layout_refs.push(group1_layout.as_ref());
    } else if group0_layout.is_some() {
        layout_refs.push(group0_layout.as_ref());
    }

    let grid_attrs = [
        VertexAttribute {
            offset: 0,
            shaderSlot: 0,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 8,
            shaderSlot: 1,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
    ];
    let grid_buffers = [VertexBufferLayout {
        stride: 16,
        stepMode: VertexStepMode::vertex,
        attributes: Some(&grid_attrs),
        attributeCount: grid_attrs.len() as u32,
    }];

    let paint_attrs = [
        VertexAttribute {
            offset: 0,
            shaderSlot: 0,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 8,
            shaderSlot: 1,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 16,
            shaderSlot: 2,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 24,
            shaderSlot: 3,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
        VertexAttribute {
            offset: 32,
            shaderSlot: 4,
            format: VertexFormat::float2,
            pad: [0; 3],
        },
    ];
    let paint_buffers = [VertexBufferLayout {
        stride: PAINT_VERTEX_STRIDE,
        stepMode: VertexStepMode::vertex,
        attributes: Some(&paint_attrs),
        attributeCount: paint_attrs.len() as u32,
    }];

    let vertex_buffers: &[VertexBufferLayout<'_>] = match geometry {
        ShaderHookDrawGeometry::Grid { .. } => &grid_buffers,
        ShaderHookDrawGeometry::Paint { .. } => &paint_buffers,
        ShaderHookDrawGeometry::Quad | ShaderHookDrawGeometry::Custom { .. } => &[],
    };

    let premultiplied = BlendState {
        srcColor: BlendFactor::one,
        dstColor: BlendFactor::oneMinusSrcAlpha,
        colorOp: BlendOp::add,
        srcAlpha: BlendFactor::one,
        dstAlpha: BlendFactor::oneMinusSrcAlpha,
        alphaOp: BlendOp::add,
    };

    let mut desc = PipelineDesc {
        vertexModule: Some(&vs_mod),
        vertexEntryPoint: Some(vs_entry.as_str()),
        fragmentModule: Some(&fs_mod),
        fragmentEntryPoint: Some(fs_entry.as_str()),
        vertexBuffers: if vertex_buffers.is_empty() {
            None
        } else {
            Some(vertex_buffers)
        },
        vertexBufferCount: vertex_buffers.len() as u32,
        cullMode: CullMode::none,
        winding: FaceWinding::counterClockwise,
        colorCount: 1,
        sampleCount: 1,
        bindGroupLayouts: if layout_refs.is_empty() {
            None
        } else {
            Some(&layout_refs)
        },
        bindGroupLayoutCount: layout_refs.len() as u32,
        label: Some(HOOK_LABEL),
        ..PipelineDesc::default()
    };
    desc.colorTargets[0] = ColorTargetState {
        format,
        blendEnabled: true,
        blend: premultiplied,
        writeMask: ColorWriteMask::all,
    };

    let mut error = String::new();
    let pipeline = ctx
        .makePipeline(&desc, Some(&mut error))
        .ok_or_else(|| format!("shader hook pipeline failed: {error}"))?;

    Ok(CompiledHookPipeline {
        _shader: shader,
        pipeline,
        group0_layout,
        group1_layout,
    })
}

pub(crate) fn decode_hook_artifact(
    asset_id: u32,
    artifact_bytes: &[u8],
    provenance: Option<GpuCanvasShaderProvenance>,
    profile: GpuCanvasShaderProfile,
) -> Result<GpuCanvasShaderArtifact, String> {
    let portable_enveloped: std::borrow::Cow<'_, [u8]> =
        if artifact_bytes.starts_with(&RSTB_MAGIC.to_le_bytes()) {
            let mut framed = Vec::with_capacity(artifact_bytes.len() + 1);
            framed.push(0);
            framed.extend_from_slice(artifact_bytes);
            std::borrow::Cow::Owned(framed)
        } else {
            std::borrow::Cow::Borrowed(artifact_bytes)
        };
    match profile {
        GpuCanvasShaderProfile::WebGpu => {
            let index = RstbIndex::parse(&portable_enveloped).map_err(|e| e.to_string())?;
            let source = index
                .variant(WGSL_SOURCE_TARGET)
                .ok_or_else(|| "shader hook missing WGSL source variant".to_owned())?;
            let binding_map = index.variant(WGSL_BINDING_MAP_TARGET).unwrap_or(&[]);
            decode_whole_module_wgsl(
                HOOK_LABEL,
                source,
                binding_map,
                asset_id,
                index.texture_sampler_pairs().to_vec(),
                Arc::from(index.entry_bindings()),
            )
            .map(GpuCanvasShaderArtifact::WebGpu)
            .map_err(|e| e.to_string())
        }
        GpuCanvasShaderProfile::WebGl2 => {
            let index = RstbIndex::parse(&portable_enveloped).map_err(|e| e.to_string())?;
            let source = index
                .variant(WEBGL2_SOURCE_TARGET)
                .ok_or_else(|| "shader hook missing WebGL2 source variant".to_owned())?;
            let binding_map = index.variant(WEBGL2_BINDING_MAP_TARGET).unwrap_or(&[]);
            let (entries, sources) =
                decode_per_entry_glsl(HOOK_LABEL, source).map_err(|e| e.to_string())?;
            let bindings =
                decode_binding_map(HOOK_LABEL, binding_map).map_err(|e| e.to_string())?;
            Ok(GpuCanvasShaderArtifact::WebGl2(GpuCanvasWebGl2Shader {
                entries,
                sources,
                bindings,
                binding_map_bytes: Arc::from(binding_map),
                entry_binding_bytes: Arc::from(index.entry_bindings()),
                vertex_gl_fixup_bytes: Arc::from(
                    index.variant(WEBGL2_VERTEX_FIXUP_TARGET).unwrap_or(&[]),
                ),
                fragment_gl_fixup_bytes: Arc::from(
                    index.variant(WEBGL2_FRAGMENT_FIXUP_TARGET).unwrap_or(&[]),
                ),
                shader_asset_id: asset_id,
                texture_sampler_pairs: index.texture_sampler_pairs().to_vec(),
            }))
        }
        GpuCanvasShaderProfile::TrustedAppleMetal => {
            let provenance = provenance.ok_or_else(|| {
                "native Metal shader hook requires verified host provenance".to_owned()
            })?;
            GpuCanvasAppleMetalShader::decode(HOOK_LABEL, artifact_bytes, provenance, asset_id)
                .map(GpuCanvasShaderArtifact::TrustedAppleMetal)
                .map_err(|e| e.to_string())
        }
        GpuCanvasShaderProfile::TrustedVulkanSpirV => {
            let provenance = provenance.ok_or_else(|| {
                "native Vulkan shader hook requires verified host provenance".to_owned()
            })?;
            GpuCanvasVulkanSpirVShader::decode(HOOK_LABEL, artifact_bytes, provenance, asset_id)
                .map(GpuCanvasShaderArtifact::TrustedVulkanSpirV)
                .map_err(|e| e.to_string())
        }
    }
}

/// Packs [`PaintGlyphMeta`] into the 48-byte std140 `NuxPaintMeta` UBO layout
/// expected by the WGSL `shader-paint` prelude:
///
/// - bytes `0..16`: `glyph_box: vec4<f32>` (`[min_x, min_y, width, height]`)
/// - bytes `16..20`: `glyph_index: u32`
/// - bytes `20..24`: `glyph_count: u32`
/// - bytes `24..28`: `line_index: u32`
/// - bytes `28..32`: `index_in_line: u32`
/// - bytes `32..36`: `run_index: u32`
/// - bytes `36..48`: `_pad0.._pad2: u32` (zero)
pub fn pack_paint_meta_ubo(meta: PaintGlyphMeta) -> [u8; PAINT_META_BYTE_SIZE] {
    let mut out = [0u8; PAINT_META_BYTE_SIZE];
    for (i, f) in meta.glyph_box.iter().enumerate() {
        out[i * 4..(i + 1) * 4].copy_from_slice(&f.to_le_bytes());
    }
    out[16..20].copy_from_slice(&meta.glyph_index.to_le_bytes());
    out[20..24].copy_from_slice(&meta.glyph_count.to_le_bytes());
    out[24..28].copy_from_slice(&meta.line_index.to_le_bytes());
    out[28..32].copy_from_slice(&meta.index_in_line.to_le_bytes());
    out[32..36].copy_from_slice(&meta.run_index.to_le_bytes());
    out
}

/// Computes glyph-box-normalized `[u, v]` in `[0, 1]` for `(local_x, local_y)`,
/// safely returning `0.0` along any degenerate (`<= 0` or non-finite) axis.
#[inline]
pub fn compute_glyph_uv(local_x: f32, local_y: f32, glyph_box: [f32; 4]) -> [f32; 2] {
    let [gx, gy, gw, gh] = glyph_box;
    let gu = if gw > 0.0 && gw.is_finite() {
        ((local_x - gx) / gw).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let gv = if gh > 0.0 && gh.is_finite() {
        ((local_y - gy) / gh).clamp(0.0, 1.0)
    } else {
        0.0
    };
    [gu, gv]
}

#[inline]
fn safe_element_uv(value: f32, extent: f32) -> f32 {
    if extent > 0.0 && extent.is_finite() {
        value / extent
    } else {
        0.0
    }
}

/// Builds the 6 vertices (2 triangles) for a `Paint` quad.
///
/// - When `glyph_meta` is `None`, the quad covers `[0..logical_width, 0..logical_height]`
///   with `uv == stroke_uv == glyph_uv` spanning `(0, 0) -> (1, 1)`.
/// - When `glyph_meta` is `Some(meta)`, the quad covers `meta.glyph_box` across
///   NDC `[-1, 1]` while keeping `local_pos` in text-local pixels, `uv` normalized
///   over `[0..logical_width, 0..logical_height]`, and `glyph_uv` normalized over
///   `meta.glyph_box` (`[0..1, 0..1]`, safely `0.0` if `gw <= 0` or `gh <= 0`).
pub fn build_paint_quad_vertices(
    logical_width: f32,
    logical_height: f32,
    glyph_meta: Option<PaintGlyphMeta>,
) -> [PaintVertex; 6] {
    let make_vertex = |cx: f32, cy: f32, is_right: bool, is_bottom: bool| -> PaintVertex {
        match glyph_meta {
            Some(meta) => {
                let [gx, gy, gw, gh] = meta.glyph_box;
                let lx = if is_right { gx + gw } else { gx };
                let ly = if is_bottom { gy + gh } else { gy };
                let u = safe_element_uv(lx, logical_width);
                let v = safe_element_uv(ly, logical_height);
                let gu = if gw > 0.0 && gw.is_finite() {
                    if is_right { 1.0 } else { 0.0 }
                } else {
                    0.0
                };
                let gv = if gh > 0.0 && gh.is_finite() {
                    if is_bottom { 1.0 } else { 0.0 }
                } else {
                    0.0
                };
                PaintVertex {
                    clip_pos: [cx, cy],
                    local_pos: [lx, ly],
                    uv: [u, v],
                    stroke_uv: [u, v],
                    glyph_uv: [gu, gv],
                }
            }
            None => {
                let u = if is_right { 1.0 } else { 0.0 };
                let v = if is_bottom { 1.0 } else { 0.0 };
                let lx = if is_right { logical_width } else { 0.0 };
                let ly = if is_bottom { logical_height } else { 0.0 };
                PaintVertex {
                    clip_pos: [cx, cy],
                    local_pos: [lx, ly],
                    uv: [u, v],
                    stroke_uv: [u, v],
                    glyph_uv: [u, v],
                }
            }
        }
    };

    let tl = make_vertex(-1.0, 1.0, false, false);
    let bl = make_vertex(-1.0, -1.0, false, true);
    let tr = make_vertex(1.0, 1.0, true, false);
    let br = make_vertex(1.0, -1.0, true, true);
    [tl, bl, tr, tr, bl, br]
}

fn build_paint_quad(
    ctx: &mut dyn ContextApi,
    logical_width: f32,
    logical_height: f32,
    glyph_meta: Option<PaintGlyphMeta>,
) -> Result<CachedPaintQuad, String> {
    let verts = build_paint_quad_vertices(logical_width, logical_height, glyph_meta);
    let mut v_bytes = Vec::with_capacity(verts.len() * PAINT_VERTEX_STRIDE as usize);
    for vert in &verts {
        vert.write_le_bytes(&mut v_bytes);
    }
    ctx.clearLastError();
    let vertex_buffer = ctx
        .makeBuffer(&BufferDesc {
            usage: BufferUsage::vertex,
            size: v_bytes.len() as u32,
            data: Some(&v_bytes),
            immutable: true,
            label: Some("nux.paint.vb"),
        })
        .ok_or_else(|| format!("paint quad vertex buffer failed: {}", ctx.lastError()))?;
    let resolved_box =
        glyph_meta
            .map(|m| m.glyph_box)
            .unwrap_or([0.0, 0.0, logical_width, logical_height]);
    Ok(CachedPaintQuad {
        logical_width_bits: logical_width.to_bits(),
        logical_height_bits: logical_height.to_bits(),
        has_glyph_meta: glyph_meta.is_some(),
        glyph_box_bits: resolved_box.map(f32::to_bits),
        vertex_buffer,
    })
}

fn build_paint_mesh(
    ctx: &mut dyn ContextApi,
    verts: &[PaintVertex],
) -> Result<CachedPaintMesh, String> {
    let mut v_bytes = Vec::with_capacity(verts.len() * PAINT_VERTEX_STRIDE as usize);
    for vert in verts {
        vert.write_le_bytes(&mut v_bytes);
    }
    ctx.clearLastError();
    let vertex_buffer = ctx
        .makeBuffer(&BufferDesc {
            usage: BufferUsage::vertex,
            size: v_bytes.len() as u32,
            data: Some(&v_bytes),
            immutable: true,
            label: Some("nux.paint.mesh.vb"),
        })
        .ok_or_else(|| format!("paint mesh vertex buffer failed: {}", ctx.lastError()))?;
    Ok(CachedPaintMesh {
        vertex_count: verts.len() as u32,
        vertex_buffer,
    })
}

fn make_fallback_transparent_texture(
    ctx: &mut dyn ContextApi,
) -> Result<(AnyResourceHandle, AnyResourceHandle), String> {
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width: 1,
            height: 1,
            format: TextureFormat::rgba8unorm,
            numMipmaps: 1,
            label: Some("nux.fallback.transparent"),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("fallback texture failed: {}", ctx.lastError()))?;
    let padded = vec![0u8; ROW_ALIGNMENT as usize];
    tex.upload(&TextureDataDesc {
        data: Some(&padded),
        bytesPerRow: ROW_ALIGNMENT,
        rowsPerImage: 1,
        mipLevel: 0,
        width: 1,
        height: 1,
        ..TextureDataDesc::default()
    })
    .map_err(|e| format!("fallback texture upload failed: {e:?}"))?;
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            mipCount: 1,
            ..TextureViewDesc::default()
        })
        .ok_or_else(|| format!("fallback texture view failed: {}", ctx.lastError()))?;
    Ok((tex, view))
}

fn build_grid_mesh(
    ctx: &mut dyn ContextApi,
    columns: u32,
    rows: u32,
) -> Result<CachedGridMesh, String> {
    let mut verts: Vec<f32> = Vec::with_capacity(((columns + 1) * (rows + 1) * 4) as usize);
    for r in 0..=rows {
        let v = r as f32 / rows as f32;
        let ndc_y = 1.0 - 2.0 * v;
        for c in 0..=columns {
            let u = c as f32 / columns as f32;
            let ndc_x = 2.0 * u - 1.0;
            verts.extend_from_slice(&[ndc_x, ndc_y, u, v]);
        }
    }
    let mut indices: Vec<u32> = Vec::with_capacity((columns * rows * 6) as usize);
    let stride = columns + 1;
    for r in 0..rows {
        for c in 0..columns {
            let tl = r * stride + c;
            let tr = tl + 1;
            let bl = (r + 1) * stride + c;
            let br = bl + 1;
            indices.extend_from_slice(&[tl, bl, tr, tr, bl, br]);
        }
    }
    let v_bytes: Vec<u8> = verts.iter().flat_map(|f| f.to_le_bytes()).collect();
    let i_bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();

    ctx.clearLastError();
    let vertex_buffer = ctx
        .makeBuffer(&BufferDesc {
            usage: BufferUsage::vertex,
            size: v_bytes.len() as u32,
            data: Some(&v_bytes),
            immutable: true,
            label: Some("nux.grid.vb"),
        })
        .ok_or_else(|| format!("grid vertex buffer failed: {}", ctx.lastError()))?;
    let index_buffer = ctx
        .makeBuffer(&BufferDesc {
            usage: BufferUsage::index,
            size: i_bytes.len() as u32,
            data: Some(&i_bytes),
            immutable: true,
            label: Some("nux.grid.ib"),
        })
        .ok_or_else(|| format!("grid index buffer failed: {}", ctx.lastError()))?;

    Ok(CachedGridMesh {
        columns,
        rows,
        vertex_buffer,
        index_buffer,
        index_count: indices.len() as u32,
    })
}

/// Converts a schema [`ShaderGeometryKind`] + grid/custom parameters into a
/// [`ShaderHookDrawGeometry`].
pub fn geometry_from_params(
    kind: ShaderGeometryKind,
    grid_columns: u32,
    grid_rows: u32,
    vertex_count: u32,
    instance_count: u32,
) -> ShaderHookDrawGeometry {
    match kind {
        ShaderGeometryKind::Quad => ShaderHookDrawGeometry::Quad,
        ShaderGeometryKind::Grid => ShaderHookDrawGeometry::Grid {
            columns: grid_columns.max(1),
            rows: grid_rows.max(1),
        },
        ShaderGeometryKind::Custom => ShaderHookDrawGeometry::Custom {
            vertex_count: vertex_count.max(1),
            instance_count: instance_count.max(1),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_profiles_reject_missing_provenance() {
        let dummy = b"\x00BTSR";
        let metal_err =
            decode_hook_artifact(1, dummy, None, GpuCanvasShaderProfile::TrustedAppleMetal)
                .unwrap_err();
        assert!(metal_err.contains("provenance"), "got: {metal_err}");
        let vulkan_err =
            decode_hook_artifact(1, dummy, None, GpuCanvasShaderProfile::TrustedVulkanSpirV)
                .unwrap_err();
        assert!(vulkan_err.contains("provenance"), "got: {vulkan_err}");
    }

    #[test]
    fn custom_draw_budget_rejects_excessive_vertex_invocations() {
        assert_eq!(validate_custom_draw_budget(6, 50_000), Ok((6, 50_000)));
        let err = validate_custom_draw_budget(1_000_001, 1).unwrap_err();
        assert!(err.contains("exceeds budget"), "got: {err}");
        let err2 = validate_custom_draw_budget(10_000, 1_000).unwrap_err();
        assert!(err2.contains("exceeds budget"), "got: {err2}");
    }

    #[test]
    fn pack_paint_meta_ubo_matches_wgsl_std140_layout() {
        let meta = PaintGlyphMeta {
            glyph_box: [12.5, 24.25, 18.0, 26.5],
            glyph_index: 7,
            glyph_count: 19,
            line_index: 2,
            index_in_line: 3,
            run_index: 1,
        };
        let bytes = pack_paint_meta_ubo(meta);
        assert_eq!(bytes.len(), PAINT_META_BYTE_SIZE);

        let read_f32 = |off: usize| f32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());
        let read_u32 = |off: usize| u32::from_le_bytes(bytes[off..off + 4].try_into().unwrap());

        // NuxPaintMeta:
        // 0..16: glyph_box: vec4<f32>
        assert_eq!(read_f32(0), 12.5);
        assert_eq!(read_f32(4), 24.25);
        assert_eq!(read_f32(8), 18.0);
        assert_eq!(read_f32(12), 26.5);
        // 16..36: glyph_index, glyph_count, line_index, index_in_line, run_index
        assert_eq!(read_u32(16), 7);
        assert_eq!(read_u32(20), 19);
        assert_eq!(read_u32(24), 2);
        assert_eq!(read_u32(28), 3);
        assert_eq!(read_u32(32), 1);
        // 36..48: _pad0, _pad1, _pad2
        assert_eq!(read_u32(36), 0);
        assert_eq!(read_u32(40), 0);
        assert_eq!(read_u32(44), 0);
    }

    #[test]
    fn build_paint_quad_vertices_computes_element_uv_and_glyph_uv() {
        // Text box 200x80, glyph at x=50..70 (w=20), y=20..60 (h=40).
        let meta = PaintGlyphMeta {
            glyph_box: [50.0, 20.0, 20.0, 40.0],
            glyph_index: 3,
            glyph_count: 10,
            line_index: 1,
            index_in_line: 0,
            run_index: 1,
        };
        let verts = build_paint_quad_vertices(200.0, 80.0, Some(meta));
        // TL (idx 0)
        assert_eq!(verts[0].clip_pos, [-1.0, 1.0]);
        assert_eq!(verts[0].local_pos, [50.0, 20.0]);
        assert!((verts[0].uv[0] - 0.25).abs() < 1e-6);
        assert!((verts[0].uv[1] - 0.25).abs() < 1e-6);
        assert_eq!(verts[0].glyph_uv, [0.0, 0.0]);
        // BL (idx 1)
        assert_eq!(verts[1].clip_pos, [-1.0, -1.0]);
        assert_eq!(verts[1].local_pos, [50.0, 60.0]);
        assert!((verts[1].uv[0] - 0.25).abs() < 1e-6);
        assert!((verts[1].uv[1] - 0.75).abs() < 1e-6);
        assert_eq!(verts[1].glyph_uv, [0.0, 1.0]);
        // TR (idx 2)
        assert_eq!(verts[2].clip_pos, [1.0, 1.0]);
        assert_eq!(verts[2].local_pos, [70.0, 20.0]);
        assert!((verts[2].uv[0] - 0.35).abs() < 1e-6);
        assert!((verts[2].uv[1] - 0.25).abs() < 1e-6);
        assert_eq!(verts[2].glyph_uv, [1.0, 0.0]);
        // BR (idx 5)
        assert_eq!(verts[5].clip_pos, [1.0, -1.0]);
        assert_eq!(verts[5].local_pos, [70.0, 60.0]);
        assert!((verts[5].uv[0] - 0.35).abs() < 1e-6);
        assert!((verts[5].uv[1] - 0.75).abs() < 1e-6);
        assert_eq!(verts[5].glyph_uv, [1.0, 1.0]);

        // Zero-width/zero-height glyph box never produces NaN/Inf.
        let zero_meta = PaintGlyphMeta {
            glyph_box: [10.0, 10.0, 0.0, 0.0],
            glyph_index: 0,
            glyph_count: 1,
            line_index: 0,
            index_in_line: 0,
            run_index: 0,
        };
        let zero_verts = build_paint_quad_vertices(100.0, 50.0, Some(zero_meta));
        for v in &zero_verts {
            assert_eq!(v.glyph_uv, [0.0, 0.0]);
            assert!(v.uv[0].is_finite() && v.uv[1].is_finite());
        }
        assert_eq!(compute_glyph_uv(60.0, 40.0, meta.glyph_box), [0.5, 0.5]);
        assert_eq!(
            compute_glyph_uv(10.0, 10.0, zero_meta.glyph_box),
            [0.0, 0.0]
        );
    }
}
