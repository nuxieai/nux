//! ORE GPU executor for Primer declarative shader hooks (`Surface`,
//! `LayerEffect`, `Paint`) decoded from RSTB v4 + `NXIF` artifacts.
//!
//! Runs directly on the active [`OreContextHandle`] exposed by [`Factory::ore`]
//! across WebGPU, WebGL2, Apple Metal, and Vulkan SPIR-V — zero Luau VM, zero
//! `wgpu` dependency. On headless/recording factories (`factory.ore().is_none()`),
//! returns `Ok(None)` cleanly.

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::{Rc, Weak};
use std::sync::{Arc, Weak as SyncWeak};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

use crate::compact_hash_map::{CompactStringHashMap, CompactStringHashSet, CompactU64HashMap};

use nux_ore_metal::bind_group_layout::{bindingMapForEntries, makeBindGroupLayoutFromBindingMap};
use nux_ore_metal::context::{
    CanvasImageInfo, ContextApi, ShaderPrewarmPipelineHint, ShaderPrewarmVertexBufferHint,
    ShaderTarget,
};
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::ore_deferred_render_pass::beginRecordedRenderPass;
use nux_ore_metal::types::{
    BindGroupDesc, BindingKind, BlendFactor, BlendOp, BlendState, BufferDesc, BufferUsage,
    ClearColor, ColorAttachment, ColorTargetState, ColorWriteMask, CompareFunction, CullMode,
    DepthStencilAttachment, DepthStencilState, FaceWinding, Filter, IndexFormat, LoadOp,
    PipelineDesc, RenderPassDesc, SampEntry, SamplerDesc, StoreOp, TexEntry, TextureAspect,
    TextureDesc, TextureFormat, TextureViewDesc, TextureViewDimension, UBOEntry, VertexAttribute,
    VertexBufferLayout, VertexFormat, VertexStepMode, WrapMode,
};

use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::nxif::{
    NUX_PASS_INPUT_LAYER, NUX_PASS_INPUT_PREV, NuxFrameUniforms, ShaderGeometryKind,
    ShaderHookKind, ShaderInterface, ShaderPassSpec, parse_pass_prev_read,
};
use crate::shader_asset::{
    RSTB_MAGIC, RstbIndex, WEBGL2_BINDING_MAP_TARGET, WEBGL2_FRAGMENT_FIXUP_TARGET,
    WEBGL2_SOURCE_TARGET, WEBGL2_VERTEX_FIXUP_TARGET, WGSL_BINDING_MAP_TARGET, WGSL_SOURCE_TARGET,
    decode_binding_map, decode_per_entry_glsl, decode_whole_module_wgsl,
};
use crate::{
    DeferredFrameCommitToken, DeferredFrameLeases, Factory, GpuCanvasAppleMetalShader,
    GpuCanvasShaderArtifact, GpuCanvasShaderEntrySelection, GpuCanvasShaderProfile,
    GpuCanvasShaderProvenance, GpuCanvasShaderStage, GpuCanvasVulkanSpirVShader,
    GpuCanvasWebGl2Shader, OreContextHandle, RenderCanvasHandle, RenderCanvasPool, RenderImage,
    WeakOreContextHandle, canvas_texture_info, stable_ore_weak, weak_ore_matches,
};

const HOOK_LABEL: &str = "nuxie.shader.hook";
pub const PAINT_META_BYTE_SIZE: usize = 48;
pub const PAINT_VERTEX_STRIDE: u32 = 40;
/// Upper bound on `vertex_count * instance_count` for `Custom` geometry draws so
/// untrusted scene values cannot trigger GPU stalls or device loss.
pub const MAX_CUSTOM_VERTEX_INVOCATIONS: u64 = 1_000_000;
/// Unified per-instance GPU render-target memory ceiling (64 MiB) across color,
/// feedback ping-pong, multi-pass intermediate targets, and optional depth buffers.
pub const MAX_SHADER_AGGREGATE_TARGET_BYTES: u64 = 64 * 1024 * 1024;

/// Computes clamped pixel dimensions `(width, height)` for one `@pass` stage
/// scaled by `scale` (clamped to `0.0625..=2.0`, dimensions clamped `1..=4096`).
pub fn multipass_target_dimensions(base_w: u32, base_h: u32, scale: f32) -> (u32, u32) {
    let s = if scale.is_finite() {
        scale.clamp(0.0625, 2.0)
    } else {
        1.0
    };
    let w = ((base_w as f32 * s).round() as u32).clamp(1, 4096);
    let h = ((base_h as f32 * s).round() as u32).clamp(1, 4096);
    (w, h)
}

/// Returns the ORE [`DepthStencilState`] configured for a shader hook pipeline.
///
/// When `depth == true`, enables a `depth32float` depth buffer with `Less`
/// comparison and depth writes enabled (matching `nux-model3d` on ORE).
/// When `depth == false`, returns the default disabled sentinel state.
pub fn hook_pipeline_depth_stencil(depth: bool) -> DepthStencilState {
    if depth {
        DepthStencilState {
            format: TextureFormat::depth32float,
            depthCompare: CompareFunction::less,
            depthWriteEnabled: true,
            ..DepthStencilState::default()
        }
    } else {
        DepthStencilState::default()
    }
}

/// Returns the ORE [`DepthStencilAttachment`] for a shader hook render pass.
///
/// When `depth_view` is `Some`, binds it with `depthLoadOp: Clear(1.0)` and
/// `depthStoreOp: Discard`.
pub fn hook_render_pass_depth_attachment<'a>(
    depth_view: Option<&'a AnyResourceHandle>,
) -> DepthStencilAttachment<'a> {
    match depth_view {
        Some(view) => DepthStencilAttachment {
            view: Some(view),
            depthLoadOp: LoadOp::clear,
            depthStoreOp: StoreOp::discard,
            depthClearValue: 1.0,
            stencilLoadOp: LoadOp::clear,
            stencilStoreOp: StoreOp::discard,
            stencilClearValue: 0,
        },
        None => DepthStencilAttachment::default(),
    }
}

#[inline]
fn pass_reads_upstream_pass(spec: &ShaderPassSpec) -> bool {
    spec.reads.iter().any(|r| {
        r != NUX_PASS_INPUT_LAYER
            && r != NUX_PASS_INPUT_PREV
            && parse_pass_prev_read(r) != Some(spec.name.as_str())
    })
}

/// Estimates aggregate GPU render-target memory bytes for a single-pass or
/// named `@pass` multi-pass shader hook, counting ONLY reachable (non-pruned)
/// passes, per-pass and final ping-pong feedback surfaces, and optional
/// `depth32float` depth buffers.
pub fn estimate_multipass_target_bytes(
    base_w: u32,
    base_h: u32,
    interface: &ShaderInterface,
    has_feedback: bool,
    depth: bool,
) -> Result<u64, String> {
    if interface.passes.is_empty() {
        let surfaces: u64 = if has_feedback || interface.reads.uses_prev {
            2
        } else {
            1
        };
        let color_bytes = u64::from(base_w)
            .saturating_mul(u64::from(base_h))
            .saturating_mul(4)
            .saturating_mul(surfaces);
        let depth_bytes = if depth {
            u64::from(base_w)
                .saturating_mul(u64::from(base_h))
                .saturating_mul(4)
        } else {
            0
        };
        return Ok(color_bytes.saturating_add(depth_bytes));
    }

    let plan = interface.plan_passes()?;
    let final_pass_idx = interface.passes.len() - 1;
    let final_uses_feedback =
        has_feedback || plan.uses_prev || plan.feedback_passes.contains(&final_pass_idx);
    let mut total: u64 = 0;
    for &pass_idx in &plan.execution_order {
        let spec = &interface.passes[pass_idx];
        let (pw, ph) = multipass_target_dimensions(base_w, base_h, spec.scale);
        let is_final = pass_idx == final_pass_idx;
        let has_pass_feedback = if is_final {
            final_uses_feedback
        } else {
            plan.feedback_passes.contains(&pass_idx)
        };
        let surfaces: u64 = if has_pass_feedback { 2 } else { 1 };
        total = total.saturating_add(
            u64::from(pw)
                .saturating_mul(u64::from(ph))
                .saturating_mul(4)
                .saturating_mul(surfaces),
        );
        if depth && !pass_reads_upstream_pass(spec) {
            total = total.saturating_add(
                u64::from(pw)
                    .saturating_mul(u64::from(ph))
                    .saturating_mul(4),
            );
        }
    }
    Ok(total)
}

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
    /// When `true`, allocates/reuses a `depth32float` depth texture and configures
    /// the ORE pipeline with `DepthStencil { format: depth32float, compare: less, write: true }`
    /// and `depthLoadOp: Clear(1.0)`.
    pub depth: bool,
    pub layer_canvas: Option<&'a RenderCanvasHandle>,
    pub user_textures: &'a [ShaderHookTextureBinding<'a>],
    /// Optional active-pixel scissor rectangle `[x, y, width, height]` restricting
    /// fragment shading to the visible on-screen portion of a single-pass shader.
    pub scissor_rect: Option<[u32; 4]>,
    /// When `true`, single-pass non-feedback non-depth targets >= 64px may reuse a
    /// larger retained backing canvas via sub-viewport rendering (`setViewport` +
    /// `setScissorRect`) instead of reallocating on every resize frame.
    pub allow_capacity_reuse: bool,
    /// When `true`, Group 1 wrapped texture views and bind groups may be cached
    /// across frames keyed by texture identity and dimensions.
    pub allow_user_texture_cache: bool,
}

/// Parameters for one direct-to-screen surface `<shader>` draw batched into a
/// single `targetView()` render pass (zero intermediate offscreen `RenderCanvas`
/// allocation and zero Rive full-screen image-mesh compositing).
pub struct DirectSurfaceBatchDraw<'a> {
    pub asset_id: u32,
    pub artifact_bytes: &'a [u8],
    pub provenance: Option<GpuCanvasShaderProvenance>,
    pub interface: &'a ShaderInterface,
    pub frame: NuxFrameUniforms,
    pub inputs_ubo: &'a [u8],
    pub user_textures: &'a [ShaderHookTextureBinding<'a>],
    pub allow_user_texture_cache: bool,
    /// Target viewport in surface pixels `[x, y, width, height]`.
    pub viewport: [f32; 4],
    /// Target scissor rect in surface pixels `[x, y, width, height]`.
    pub scissor: [u32; 4],
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct HookPipelineKey {
    asset_id: u32,
    format: u8,
    geom_tag: u8,
    depth: bool,
    vs_entry: String,
    fs_entry: String,
}

/// Selects the vertex entry point for a shader hook pass.
///
/// - When `requires_quad_vs` is `true` (a post-processing pass in a `Grid`,
///   `Paint`, or `Custom` shader that draws a 3-vertex fullscreen quad with no
///   vertex buffers), requires a dedicated fullscreen vertex entry (`vs_{name}`,
///   `vs_quad`, `vs_fullscreen`, or `vs_pass`) instead of pairing a quad draw
///   with an incompatible vertex-attribute `vs_main`.
/// - When `requires_quad_vs` is `false`, prefers `vs_{name}` if present, else
///   `vs_main`, else the first vertex entry.
pub fn select_pass_vertex_entry<'a>(
    entries: &'a [crate::GpuCanvasShaderEntry],
    pass_name: Option<&str>,
    requires_quad_vs: bool,
) -> Result<&'a crate::GpuCanvasShaderEntry, String> {
    let find_vs = |name: &str| {
        entries
            .iter()
            .find(|e| e.stage == GpuCanvasShaderStage::Vertex && e.logical_entry_point == name)
    };
    if let Some(pname) = pass_name {
        let per_pass = format!("vs_{pname}");
        if let Some(entry) = find_vs(&per_pass) {
            return Ok(entry);
        }
    }
    if requires_quad_vs {
        for candidate in ["vs_quad", "vs_fullscreen", "vs_pass"] {
            if let Some(entry) = find_vs(candidate) {
                return Ok(entry);
            }
        }
        let pass_label = pass_name.unwrap_or("post");
        return Err(format!(
            "post-processing pass '{pass_label}' requires a fullscreen vertex entry point ('vs_{pass_label}', 'vs_quad', 'vs_fullscreen', or 'vs_pass') because primary geometry uses vertex buffers or custom vertex pulling"
        ));
    }
    find_vs("vs_main")
        .or_else(|| {
            entries
                .iter()
                .find(|e| e.stage == GpuCanvasShaderStage::Vertex)
        })
        .ok_or_else(|| "shader hook missing Vertex entry point".to_owned())
}

struct CompiledHookPipeline {
    _shader: ExactGpuCanvasShaderOccurrence,
    pipeline: AnyResourceHandle,
    group0_layout: Option<AnyResourceHandle>,
    group1_layout: Option<AnyResourceHandle>,
}

pub(crate) type WeakRenderCanvas = Weak<RefCell<Box<dyn crate::RenderCanvas>>>;

/// Stable resource identity key combining the handle's pointer address with any
/// deferred ORE `(client_handle, generation)` pair so recycled deferred slots
/// can never collide (zero ABA / zero stale-handle risk).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct OreResourceKey {
    addr: usize,
    pub(crate) deferred_handle: u32,
    deferred_generation: u32,
}

#[inline]
pub(crate) fn ore_resource_key(handle: &AnyResourceHandle) -> OreResourceKey {
    let (deferred_handle, deferred_generation) =
        nux_ore_metal::ore_cmd::ore_deferred_resource::deferredResource(handle)
            .map_or((0, 0), |d| (d.clientHandle(), d.generation()));
    OreResourceKey {
        addr: handle.allocation_identity(),
        deferred_handle,
        deferred_generation,
    }
}

/// Returns `true` when BindGroup / wrapped-view caching is safe on the current
/// ORE context. Immediate contexts execute inline; deferred recording contexts
/// require a host `deferred_frame_commit_token` so abandoned or failed frames
/// evict uncommitted entries instead of pinning unresolved handles.
#[inline]
pub(crate) fn can_cache_deferred_bg(
    is_recording: bool,
    current_token: Option<&Arc<DeferredFrameCommitToken>>,
) -> bool {
    !is_recording || current_token.is_some()
}

/// Returns `true` when wrapped `RenderCanvas` sample views (`wrap_canvas_for_sampling`)
/// may be cached across frames on `ctx`.
///
/// Metal, WebGPU, and WebGL2 track write-to-read hazards natively across passes,
/// and deferred replay resolves `WrapCanvasView` once into `OreResident`.
/// Vulkan (`ShaderTarget::spirv`) emits `prepareForFragmentShaderRead` inside
/// `wrapRiveTexture` on the active command buffer, which is required for
/// intra-command-buffer ORE-to-ORE and immediate Rive-to-ORE canvas reads, so
/// Vulkan wraps canvas sample views fresh while still caching internal ORE
/// scratch/UBO/immutable-image bind groups.
#[inline]
pub(crate) fn can_cache_canvas_sample_views(
    ctx: &dyn ContextApi,
    current_token: Option<&Arc<DeferredFrameCommitToken>>,
) -> bool {
    can_cache_deferred_bg(ctx.isRecording(), current_token)
        && ctx.shaderTarget() != ShaderTarget::spirv
}

/// Bounded weak-keyed cache entry for a `RenderCanvasHandle` sample view.
///
/// Stores `WeakRenderCanvas` instead of a strong `Rc` so `OffscreenTargetPool`
/// still observes `Rc::strong_count == 1` at frame start and reuses pooled
/// canvases without pinning them, while keeping the `Rc` control block address
/// occupied until pruned (zero pointer-ABA hazard).
pub(crate) struct CachedCanvasSampleView {
    // Drop consumer-before-producer: wrapped view drops before weak metadata.
    pub(crate) view: AnyResourceHandle,
    pub(crate) canvas: WeakRenderCanvas,
    image_identity: usize,
    width: u32,
    height: u32,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

/// Weakly registered observer stored on `OreContext::sharedCache` so pooled
/// canvas eviction (`OffscreenTargetPool` begin_frame/acquire/clear) or new
/// frames immediately release cached BindGroups and wrapped canvas views held
/// by culled/idle `FilterSurfaceState` and `ShaderHookSurfaceState` instances.
pub(crate) trait DeadCanvasCacheSweeper {
    /// Drops cached BindGroups first and wrapped canvas sample views second
    /// whenever any referenced `WeakRenderCanvas` has expired (`strong_count() == 0`).
    fn sweep_dead_canvases(&self);
}

static POOLED_CANVAS_EVICTION_EPOCH: AtomicU64 = AtomicU64::new(0);

/// Monotonic counter incremented whenever an `OffscreenTargetPool` evicts or
/// drops pooled offscreen canvases, allowing scenes and tables to skip
/// dead-canvas BindGroup sweeps in O(1) on steady-state frames with zero
/// evictions.
#[inline]
pub fn pooled_canvas_eviction_epoch() -> u64 {
    POOLED_CANVAS_EVICTION_EPOCH.load(Ordering::Relaxed)
}

/// Records that one or more pooled offscreen canvases were evicted/dropped so
/// the next eviction-gated sweep on each `OreContext` immediately releases
/// any dead-canvas BindGroups and wrapped sample views held by culled surfaces.
#[inline]
pub fn notify_pooled_canvas_evicted() {
    POOLED_CANVAS_EVICTION_EPOCH.fetch_add(1, Ordering::Relaxed);
}

#[derive(Default)]
pub(crate) struct SharedCanvasBindGroupRegistry {
    sweepers: Vec<(usize, Weak<dyn DeadCanvasCacheSweeper>)>,
    index_by_id: HashMap<usize, usize>,
    last_sweep_token: Option<SyncWeak<DeferredFrameCommitToken>>,
    last_sweep_frame_id: Option<u64>,
    last_eviction_sweep_epoch: u64,
    immediate_cursor: usize,
}

impl SharedCanvasBindGroupRegistry {
    fn register(&mut self, sweeper: Weak<dyn DeadCanvasCacheSweeper>) {
        let id = sweeper.as_ptr() as *const () as usize;
        if let Some(&idx) = self.index_by_id.get(&id) {
            self.sweepers[idx].1 = sweeper;
        } else {
            let idx = self.sweepers.len();
            self.sweepers.push((id, sweeper));
            self.index_by_id.insert(id, idx);
        }
    }

    fn swap_remove_at(&mut self, idx: usize) {
        let (removed_id, _) = self.sweepers.swap_remove(idx);
        self.index_by_id.remove(&removed_id);
        if let Some(&(moved_id, _)) = self.sweepers.get(idx) {
            self.index_by_id.insert(moved_id, idx);
        }
    }

    fn collect_all_live(&mut self) -> Vec<Rc<dyn DeadCanvasCacheSweeper>> {
        let mut out = Vec::with_capacity(self.sweepers.len());
        let mut idx = 0usize;
        while idx < self.sweepers.len() {
            if let Some(rc) = self.sweepers[idx].1.upgrade() {
                out.push(rc);
                idx += 1;
            } else {
                self.swap_remove_at(idx);
            }
        }
        out
    }

    fn collect_window_live(&mut self, window: usize) -> Vec<Rc<dyn DeadCanvasCacheSweeper>> {
        let mut out = Vec::with_capacity(window);
        let mut visited = 0usize;
        while visited < window && !self.sweepers.is_empty() {
            let idx = self.immediate_cursor % self.sweepers.len();
            visited += 1;
            if let Some(rc) = self.sweepers[idx].1.upgrade() {
                out.push(rc);
                self.immediate_cursor = idx.wrapping_add(1);
            } else {
                self.swap_remove_at(idx);
                // Keep `immediate_cursor` at `idx` so the swapped-in tail is visited next.
                self.immediate_cursor = idx;
            }
        }
        out
    }
}

pub(crate) fn register_canvas_bg_sweeper(
    ore: &OreContextHandle,
    sweeper: Weak<dyn DeadCanvasCacheSweeper>,
) -> Weak<RefCell<SharedCanvasBindGroupRegistry>> {
    let registry = ore
        .borrow()
        .contextBase()
        .sharedCache::<SharedCanvasBindGroupRegistry>();
    registry.borrow_mut().register(sweeper);
    Rc::downgrade(&registry)
}

/// Immediately sweeps all `FilterSurfaceState` and `ShaderHookSurfaceState`
/// canvas-referencing BindGroup and sample-view caches registered on `ore`,
/// releasing native GPU texture backings for any evicted/dropped pooled canvas
/// even when the caching surface is culled or idle.
pub fn sweep_dead_canvas_bind_groups(ore: &OreContextHandle) {
    let epoch = pooled_canvas_eviction_epoch();
    let registry = ore
        .borrow()
        .contextBase()
        .sharedCache::<SharedCanvasBindGroupRegistry>();
    let live = {
        let mut reg = registry.borrow_mut();
        reg.last_eviction_sweep_epoch = epoch;
        if reg.sweepers.is_empty() {
            return;
        }
        reg.collect_all_live()
    };
    for sweeper in live {
        sweeper.sweep_dead_canvases();
    }
}

/// Sweeps dead-canvas BindGroup caches on `ore` ONLY if one or more pooled
/// canvases have been evicted since `ore`'s last sweep (O(1) no-op on steady-state
/// frames and across N sibling scenes sharing `ore`).
pub fn sweep_dead_canvas_bind_groups_if_evicted(ore: &OreContextHandle) {
    let epoch = pooled_canvas_eviction_epoch();
    let registry = ore
        .borrow()
        .contextBase()
        .sharedCache::<SharedCanvasBindGroupRegistry>();
    let live = {
        let mut reg = registry.borrow_mut();
        if reg.last_eviction_sweep_epoch == epoch {
            return;
        }
        reg.last_eviction_sweep_epoch = epoch;
        if reg.sweepers.is_empty() {
            return;
        }
        reg.collect_all_live()
    };
    for sweeper in live {
        sweeper.sweep_dead_canvases();
    }
}

pub(crate) fn maybe_sweep_dead_canvas_bind_groups_for_frame(
    ore: &OreContextHandle,
    current_token: Option<&Arc<DeferredFrameCommitToken>>,
    render_frame_id: Option<u64>,
) {
    let epoch = pooled_canvas_eviction_epoch();
    let registry = ore
        .borrow()
        .contextBase()
        .sharedCache::<SharedCanvasBindGroupRegistry>();
    let live = {
        let mut reg = registry.borrow_mut();
        if reg.sweepers.is_empty() {
            reg.last_eviction_sweep_epoch = epoch;
            return;
        }
        if let Some(tok) = current_token {
            let same_frame = reg.last_sweep_token.as_ref().is_some_and(|prev| {
                prev.strong_count() > 0 && std::ptr::eq(prev.as_ptr(), Arc::as_ptr(tok))
            });
            if same_frame && reg.last_eviction_sweep_epoch == epoch {
                return;
            }
            reg.last_sweep_token = Some(Arc::downgrade(tok));
            reg.last_eviction_sweep_epoch = epoch;
            reg.collect_all_live()
        } else if let Some(fid) = render_frame_id {
            if reg.last_sweep_frame_id == Some(fid) && reg.last_eviction_sweep_epoch == epoch {
                return;
            }
            reg.last_sweep_frame_id = Some(fid);
            reg.last_eviction_sweep_epoch = epoch;
            reg.collect_all_live()
        } else if reg.sweepers.len() > 32 && reg.last_eviction_sweep_epoch == epoch {
            // Amortized O(1) window sweep for large stateless/mock immediate
            // callers without a per-context frame clock or commit token.
            const WINDOW: usize = 8;
            reg.collect_window_live(WINDOW)
        } else {
            reg.last_eviction_sweep_epoch = epoch;
            reg.collect_all_live()
        }
    };
    for sweeper in live {
        sweeper.sweep_dead_canvases();
    }
}

pub(crate) fn prune_cached_canvas_views(
    entries: &mut Vec<CachedCanvasSampleView>,
    is_recording: bool,
    current_token: Option<&Arc<DeferredFrameCommitToken>>,
) {
    if !can_cache_deferred_bg(is_recording, current_token) {
        entries.clear();
        return;
    }
    let effective_token = if is_recording { current_token } else { None };
    entries.retain(|e| {
        e.canvas.strong_count() > 0 && deferred_token_live(e.commit_token.as_ref(), effective_token)
    });
}

pub(crate) fn lookup_cached_canvas_view(
    entries: &mut [CachedCanvasSampleView],
    canvas: &RenderCanvasHandle,
    is_recording: bool,
) -> Option<AnyResourceHandle> {
    let (width, height, is_backed, image_identity) = {
        let c = canvas.borrow();
        (
            c.width(),
            c.height(),
            c.is_backed(),
            c.render_image().image_identity(),
        )
    };
    if !is_recording && !is_backed {
        return None;
    }
    let ptr = Rc::as_ptr(canvas);
    let pos = entries.iter().position(|e| {
        e.canvas.strong_count() > 0
            && e.canvas.as_ptr() == ptr
            && e.image_identity == image_identity
            && e.width == width
            && e.height == height
    })?;
    if pos != 0 {
        entries[..=pos].rotate_right(1);
    }
    Some(entries[0].view.clone())
}

pub(crate) fn insert_cached_canvas_view(
    entries: &mut Vec<CachedCanvasSampleView>,
    max_entries: usize,
    canvas: &RenderCanvasHandle,
    view: AnyResourceHandle,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
) {
    let (width, height, image_identity) = {
        let c = canvas.borrow();
        (c.width(), c.height(), c.render_image().image_identity())
    };
    let ptr = Rc::as_ptr(canvas);
    entries.retain(|e| e.canvas.strong_count() > 0 && e.canvas.as_ptr() != ptr);
    let cap = max_entries.max(1);
    while entries.len() >= cap {
        entries.pop();
    }
    entries.insert(
        0,
        CachedCanvasSampleView {
            view,
            canvas: Rc::downgrade(canvas),
            image_identity,
            width,
            height,
            commit_token,
        },
    );
}

pub(crate) const MAX_CACHED_SHARED_CANVAS_VIEWS: usize = 256;

/// Weak-keyed cache of wrapped ORE canvas sample and color-attachment views
/// shared across surfaces in a scene GPU cache (`FilterGpuCache` or
/// `ShaderHookGpuCache`). Stores only `WeakRenderCanvas` so `OffscreenTargetPool`
/// still sees `Rc::strong_count == 1` on frame start and reuses canvases without
/// pinning them, while `DeadCanvasCacheSweeper` immediately releases native views
/// whenever a pooled canvas is evicted or dropped.
#[derive(Default)]
pub(crate) struct SharedCanvasViewCache {
    pub(crate) sample_views: Vec<CachedCanvasSampleView>,
    pub(crate) color_views: Vec<CachedCanvasSampleView>,
}

impl SharedCanvasViewCache {
    pub(crate) fn clear(&mut self) {
        self.sample_views.clear();
        self.color_views.clear();
    }

    pub(crate) fn prune(
        &mut self,
        is_recording: bool,
        can_cache_views: bool,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) {
        if !can_cache_views {
            self.clear();
            return;
        }
        prune_cached_canvas_views(&mut self.sample_views, is_recording, current_token);
        prune_cached_canvas_views(&mut self.color_views, is_recording, current_token);
    }

    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.sample_views.is_empty() && self.color_views.is_empty()
    }
}

impl DeadCanvasCacheSweeper for RefCell<SharedCanvasViewCache> {
    fn sweep_dead_canvases(&self) {
        if let Ok(mut cache) = self.try_borrow_mut() {
            cache
                .sample_views
                .retain(|entry| entry.canvas.strong_count() > 0);
            cache
                .color_views
                .retain(|entry| entry.canvas.strong_count() > 0);
        }
    }
}

/// Resolves (or caches) an ORE color-attachment view (`wrapCanvasTextureInfo`)
/// for a pooled [`RenderCanvasHandle`]. Disabled on Vulkan (`ShaderTarget::spirv`)
/// via `can_cache_views` so cross-role Rive↔ORE pooled canvases always wrap with
/// fresh `vk::ImageLayout::UNDEFINED` tracking.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_cached_canvas_color_view(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    view_cache: &Rc<RefCell<SharedCanvasViewCache>>,
    sweeper_registry: &mut Option<Weak<RefCell<SharedCanvasBindGroupRegistry>>>,
    canvas: &RenderCanvasHandle,
    is_recording: bool,
    can_cache_views: bool,
    commit_token: Option<&Arc<DeferredFrameCommitToken>>,
    err_msg: &str,
) -> Result<AnyResourceHandle, String> {
    factory.ensure_canvas_backing(canvas);
    if can_cache_views
        && let Some(hit) =
            lookup_cached_canvas_view(&mut view_cache.borrow_mut().color_views, canvas, is_recording)
    {
        if !sweeper_registry
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0)
        {
            let weak: Weak<dyn DeadCanvasCacheSweeper> = Rc::downgrade(view_cache) as _;
            *sweeper_registry = Some(register_canvas_bg_sweeper(ore, weak));
        }
        return Ok(hit);
    }
    let info = canvas_texture_info(canvas);
    let view = unsafe { ore.borrow_mut().wrapCanvasTextureInfo(info) }
        .ok_or_else(|| err_msg.to_owned())?;
    if can_cache_views {
        insert_cached_canvas_view(
            &mut view_cache.borrow_mut().color_views,
            MAX_CACHED_SHARED_CANVAS_VIEWS,
            canvas,
            view.clone(),
            commit_token.cloned(),
        );
        if !sweeper_registry
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0)
        {
            let weak: Weak<dyn DeadCanvasCacheSweeper> = Rc::downgrade(view_cache) as _;
            *sweeper_registry = Some(register_canvas_bg_sweeper(ore, weak));
        }
    }
    Ok(view)
}

pub(crate) fn recycle_retained_target<'p>(
    target: RetainedTarget,
    pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
) {
    // Drop ORE view BEFORE recycling or dropping the underlying canvas.
    let RetainedTarget {
        view,
        canvas,
        domain,
        last_deferred_leases,
        shared_immutable,
        ..
    } = target;
    drop(view);
    if !shared_immutable
        && let Some(p) = pool
    {
        p.recycle_retained_canvas(canvas, Some(&domain), last_deferred_leases);
    }
}

/// Output of a declarative shader hook pass (`execute_pass_with_pool`).
///
/// When bucketed capacity reuse is active, `canvas` may have backing dimensions
/// larger than `(active_width, active_height)`; callers MUST composite strictly
/// the top-left `[0..active_width, 0..active_height]` sub-rectangle.
#[derive(Clone)]
pub struct ShaderHookPassOutput {
    pub canvas: RenderCanvasHandle,
    pub active_width: u32,
    pub active_height: u32,
}

pub(crate) struct RetainedTarget {
    // Drop consumer-before-producer: ORE target view drops before underlying canvas.
    pub(crate) view: AnyResourceHandle,
    pub(crate) canvas: RenderCanvasHandle,
    pub(crate) domain: crate::CanvasDomainTag,
    /// Deferred frame commit token of the recording frame that emitted
    /// `WrapCanvasView` for `view` (`None` on immediate contexts or sessionless
    /// recorders). Kept separate from read/write `last_deferred_leases` so a
    /// detached target whose creating frame was abandoned re-wraps its color
    /// view before reuse on `Scene3d`, `Model3d`, `Filter`, and `ShaderHook`.
    pub(crate) view_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    /// Non-owning handles to every open deferred frame that wrote or sampled
    /// this retained canvas, preserved across `recycle_retained_canvas` so
    /// mid-frame eviction/sleep/retire (including when overlapping frames A and
    /// B both read the canvas and B is abandoned first) never returns an
    /// in-flight canvas to `available` before all outstanding frames finish.
    pub(crate) last_deferred_leases: DeferredFrameLeases,
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) active_width: u32,
    pub(crate) active_height: u32,
    pub(crate) shrink_streak: u16,
    /// `true` once `canvas` has been published into a cross-node shared static
    /// cache, guaranteeing copy-on-write isolation (never rewritten in place or
    /// recycled into a transient output pool where another consumer could alias
    /// an overlapping deferred frame's shared reader).
    pub(crate) shared_immutable: bool,
}

impl RetainedTarget {
    #[inline]
    pub(crate) fn record_deferred_use(&mut self, token: &Arc<DeferredFrameCommitToken>) {
        self.last_deferred_leases.record(token);
    }
}

const MAX_GROUP1_USER_TEXTURES: usize = 7;
const MAX_CACHED_HOOK_CANVAS_VIEWS: usize = 20;
const MAX_CACHED_GROUP0_ENTRIES: usize = 24;
const MAX_CACHED_GROUP1_ENTRIES: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedGroup0Key {
    layout: OreResourceKey,
    frame_ubo: Option<OreResourceKey>,
    paint_meta_ubo: Option<OreResourceKey>,
    sampler: OreResourceKey,
    read_count: u8,
    read_bindings: [u32; crate::nxif::MAX_NXIF_PASS_READS],
    read_views: [Option<OreResourceKey>; crate::nxif::MAX_NXIF_PASS_READS],
}

struct CachedGroup0Entry {
    key: CachedGroup0Key,
    // Drop consumer-before-producer: bind group -> wrapped canvas views -> weak canvas refs.
    bind_group: AnyResourceHandle,
    _wrapped_views: Vec<AnyResourceHandle>,
    canvas_weaks: Vec<WeakRenderCanvas>,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedGroup1TextureKey {
    binding: u8,
    image_identity: usize,
    deferred_id: Option<u32>,
    deferred_generation: Option<u32>,
    width: u32,
    height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CachedGroup1Key {
    layout: OreResourceKey,
    inputs_ubo: Option<OreResourceKey>,
    sampler: OreResourceKey,
    fallback_view: OreResourceKey,
    user_textures: [Option<CachedGroup1TextureKey>; MAX_GROUP1_USER_TEXTURES],
}

struct CachedGroup1Entry {
    key: CachedGroup1Key,
    // Drop consumer-before-producer: bind group -> wrapped views -> retained images
    // so deferred DestroyResource commands release dependents before their backing.
    bind_group: AnyResourceHandle,
    _wrapped_views: Vec<(u8, AnyResourceHandle)>,
    _retained_images: Vec<Rc<dyn RenderImage>>,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

struct RetainedDepthTarget {
    // Drop consumer-before-producer: depth view drops before depth texture.
    view: AnyResourceHandle,
    _texture: AnyResourceHandle,
    width: u32,
    height: u32,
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

#[derive(Default)]
struct HookGroup0CanvasCache {
    // Consumer-before-producer drop order:
    // 1. Group 0 bind groups (reference UBOs, wrapped canvas views, fallback/sampler)
    cached_group0: Vec<CachedGroup0Entry>,
    // 2. Wrapped canvas sample views (weak-keyed, zero pool pinning)
    cached_canvas_views: Vec<CachedCanvasSampleView>,
}

impl DeadCanvasCacheSweeper for RefCell<HookGroup0CanvasCache> {
    fn sweep_dead_canvases(&self) {
        if let Ok(mut cache) = self.try_borrow_mut() {
            // Consumer-before-producer: drop dead-canvas bind groups before wrapped views.
            cache
                .cached_group0
                .retain(|entry| entry.canvas_weaks.iter().all(|w| w.strong_count() > 0));
            cache
                .cached_canvas_views
                .retain(|entry| entry.canvas.strong_count() > 0);
        }
    }
}

/// Per-instance retained GPU targets (front + optional ping-pong feedback +
/// optional depth buffer + multi-pass named intermediate targets + grid/paint mesh).
pub struct ShaderHookSurfaceState {
    last_asset_id: Option<u32>,
    ore: Option<WeakOreContextHandle>,
    ore_format: Option<TextureFormat>,
    resources_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    bg_sweeper_registry: Option<Weak<RefCell<SharedCanvasBindGroupRegistry>>>,
    // Consumer-before-producer drop order:
    // 1. Group 0 bind groups + wrapped canvas sample views (weakly registered on OreContext)
    group0_cache: Rc<RefCell<HookGroup0CanvasCache>>,
    // 2. Group 1 bind groups (reference inputs UBO, wrapped user image views, retained images)
    cached_group1: Vec<CachedGroup1Entry>,
    // 3. Retained targets, depth buffers, UBOs, and meshes
    front: Option<RetainedTarget>,
    prev: Option<RetainedTarget>,
    prev_valid: bool,
    /// `true` after a feedback pass swaps the just-rendered target into `prev`.
    last_rendered_in_prev: bool,
    depth: Option<RetainedDepthTarget>,
    named_pass_targets: CompactStringHashMap<RetainedTarget>,
    named_pass_prev_targets: CompactStringHashMap<RetainedTarget>,
    named_pass_prev_valid: CompactStringHashSet,
    named_pass_depths: CompactStringHashMap<RetainedDepthTarget>,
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
            last_asset_id: None,
            ore: None,
            ore_format: None,
            resources_commit_token: None,
            bg_sweeper_registry: None,
            group0_cache: Rc::new(RefCell::new(HookGroup0CanvasCache::default())),
            cached_group1: Vec::new(),
            front: None,
            prev: None,
            prev_valid: false,
            last_rendered_in_prev: false,
            depth: None,
            named_pass_targets: CompactStringHashMap::new(),
            named_pass_prev_targets: CompactStringHashMap::new(),
            named_pass_prev_valid: CompactStringHashSet::new(),
            named_pass_depths: CompactStringHashMap::new(),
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
    fn clear_bind_group_caches(&mut self) {
        {
            let mut g0 = self.group0_cache.borrow_mut();
            g0.cached_group0.clear();
            g0.cached_canvas_views.clear();
        }
        self.cached_group1.clear();
    }

    /// Returns `true` when this surface holds cached Group 1 bind groups that
    /// may retain user texture images or wrapped texture views.
    #[inline]
    pub fn has_cached_user_textures(&self) -> bool {
        !self.cached_group1.is_empty()
    }

    /// Releases cached Group 1 bind groups (and any retained user image assets /
    /// wrapped user texture views) without discarding Group 0 UBOs.
    pub fn release_user_texture_caches(&mut self) {
        self.cached_group1.clear();
    }

    fn clear_gpu_resources(&mut self) {
        self.clear_bind_group_caches();
        self.front = None;
        self.prev = None;
        self.prev_valid = false;
        self.last_rendered_in_prev = false;
        self.depth = None;
        self.named_pass_targets.clear();
        self.named_pass_prev_targets.clear();
        self.named_pass_prev_valid.clear();
        self.named_pass_depths.clear();
        self.frame_ubo = None;
        self.paint_meta_ubo = None;
        self.inputs_ubo = None;
        self.inputs_ubo_size = 0;
        self.grid_mesh = None;
        self.paint_quad = None;
        self.paint_mesh = None;
        self.resources_commit_token = None;
    }

    fn evict_canvas_ptr(&mut self, canvas_ptr: *const RefCell<Box<dyn crate::RenderCanvas>>) {
        let mut g0 = self.group0_cache.borrow_mut();
        g0.cached_group0
            .retain(|e| !e.canvas_weaks.iter().any(|w| w.as_ptr() == canvas_ptr));
        g0.cached_canvas_views
            .retain(|e| e.canvas.as_ptr() != canvas_ptr);
    }

    fn ensure_sweeper_registered(&mut self, ore: &OreContextHandle) {
        if self
            .bg_sweeper_registry
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0)
        {
            return;
        }
        let weak: Weak<dyn DeadCanvasCacheSweeper> = Rc::downgrade(&self.group0_cache) as _;
        self.bg_sweeper_registry = Some(register_canvas_bg_sweeper(ore, weak));
    }

    /// Drops cached Group 1 bind groups that retain user `RenderImage`s and
    /// wrapped GPU texture views so superseded images are released immediately.
    pub fn clear_user_texture_bind_groups(&mut self) {
        self.cached_group1.retain(|e| e._retained_images.is_empty());
    }

    /// Marks the currently retained output target as published into a shared
    /// immutable cache so future mutations detach a fresh target instead of
    /// overwriting or pool-recycling a backing potentially read by other nodes.
    pub fn mark_front_shared_immutable(&mut self) {
        let slot = if self.last_rendered_in_prev {
            &mut self.prev
        } else {
            &mut self.front
        };
        if let Some(target) = slot.as_mut() {
            target.shared_immutable = true;
        }
    }

    /// Returns `true` if the currently retained output target has been
    /// published into a cross-node shared static cache.
    pub fn is_front_shared_immutable(&self) -> bool {
        let slot = if self.last_rendered_in_prev {
            &self.prev
        } else {
            &self.front
        };
        slot.as_ref().is_some_and(|t| t.shared_immutable)
    }

    pub fn current_canvas(&self) -> Option<&RenderCanvasHandle> {
        let slot = if self.last_rendered_in_prev {
            &self.prev
        } else {
            &self.front
        };
        slot.as_ref().map(|t| &t.canvas)
    }

    /// Records that the currently active deferred frame sampled this surface's
    /// retained output canvas (e.g. a warm static shader cache hit), keeping it
    /// leased in `in_use` if later evicted, slept, or retired in the same frame.
    pub fn record_deferred_use(&mut self, token: Option<&Arc<DeferredFrameCommitToken>>) {
        let Some(tok) = token else {
            return;
        };
        let slot = if self.last_rendered_in_prev {
            &mut self.prev
        } else {
            &mut self.front
        };
        if let Some(target) = slot.as_mut() {
            target.record_deferred_use(tok);
        }
    }

    /// Returns the active rendered pixel dimensions `(width, height)` inside the
    /// current backing canvas (which may be smaller than the backing texture when
    /// sub-viewport capacity reuse is active).
    pub fn active_dimensions(&self) -> Option<(u32, u32)> {
        let slot = if self.last_rendered_in_prev {
            &self.prev
        } else {
            &self.front
        };
        slot.as_ref().map(|t| (t.active_width, t.active_height))
    }

    /// Returns the full backing texture dimensions `(width, height)` of the
    /// current retained canvas (used to bypass static caching until any settled
    /// oversized backing target shrinks back to exact `active_dimensions`).
    pub fn backing_dimensions(&self) -> Option<(u32, u32)> {
        let slot = if self.last_rendered_in_prev {
            &self.prev
        } else {
            &self.front
        };
        slot.as_ref().map(|t| (t.width, t.height))
    }

    /// Invalidates retained feedback history (`prev_valid` and per-pass
    /// `<pass>.prev` validity) without releasing GPU targets, so the next
    /// frame samples the 1x1 transparent fallback instead of stale output.
    pub fn invalidate_feedback_history(&mut self) {
        self.prev_valid = false;
        self.last_rendered_in_prev = false;
        self.named_pass_prev_valid.clear();
    }

    /// Releases all retained offscreen color, feedback, multi-pass intermediate,
    /// and depth GPU targets (called on `Sleep` or budget fallback).
    pub fn release_targets(&mut self) {
        self.last_asset_id = None;
        self.clear_bind_group_caches();
        self.front = None;
        self.prev = None;
        self.prev_valid = false;
        self.last_rendered_in_prev = false;
        self.depth = None;
        self.named_pass_targets.clear();
        self.named_pass_prev_targets.clear();
        self.named_pass_prev_valid.clear();
        self.named_pass_depths.clear();
    }

    /// Releases all retained offscreen targets like [`Self::release_targets`],
    /// recycling their underlying [`RenderCanvasHandle`]s back into `pool`
    /// (after dropping dependent bind groups and ORE target views) so waking
    /// or newly mounted shaders reuse existing GPU textures with zero allocs.
    pub fn release_targets_into_pool(&mut self, pool: &mut dyn RenderCanvasPool) {
        self.last_asset_id = None;
        self.clear_bind_group_caches();
        if let Some(front) = self.front.take() {
            recycle_retained_target(front, Some(pool));
        }
        if let Some(prev) = self.prev.take() {
            recycle_retained_target(prev, Some(pool));
        }
        self.prev_valid = false;
        self.last_rendered_in_prev = false;
        self.depth = None;
        for (_, target) in self.named_pass_targets.drain_pairs() {
            recycle_retained_target(target, Some(pool));
        }
        for (_, target) in self.named_pass_prev_targets.drain_pairs() {
            recycle_retained_target(target, Some(pool));
        }
        self.named_pass_prev_valid.clear();
        self.named_pass_depths.clear();
    }

    /// Returns `true` if any offscreen render target or depth buffer is currently retained.
    pub fn has_retained_targets(&self) -> bool {
        self.front.is_some()
            || self.prev.is_some()
            || self.depth.is_some()
            || !self.named_pass_targets.is_empty()
            || !self.named_pass_prev_targets.is_empty()
            || !self.named_pass_depths.is_empty()
    }

    /// Returns sorted names of currently retained intermediate multi-pass targets.
    pub fn retained_named_pass_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self.named_pass_targets.keys().map(String::as_str).collect();
        crate::compact_sort::sort_unstable(&mut names);
        names
    }

    /// Returns sorted names of currently retained per-pass temporal feedback (`<pass>.prev`) targets.
    pub fn retained_named_pass_prev_names(&self) -> Vec<&str> {
        let mut names: Vec<&str> = self
            .named_pass_prev_targets
            .keys()
            .map(String::as_str)
            .collect();
        crate::compact_sort::sort_unstable(&mut names);
        names
    }

    /// Returns `true` when intermediate pass `name` has a valid previous-frame
    /// feedback buffer ready for `<name>.prev` sampling.
    pub fn has_valid_named_pass_prev(&self, name: &str) -> bool {
        self.named_pass_prev_valid.contains(name)
    }
}

/// Default bounded LRU capacity for the per-`OreContext` shared shader-hook
/// pipeline cache. Bounds retained compiled shader modules & ORE pipelines
/// across multi-route transitions and repeated scenes while preventing
/// unbounded cross-session growth.
pub const DEFAULT_SHARED_SHADER_HOOK_CACHE_CAPACITY: usize = 128;

#[inline]
pub(crate) fn deferred_token_live(
    entry: Option<&Arc<DeferredFrameCommitToken>>,
    current: Option<&Arc<DeferredFrameCommitToken>>,
) -> bool {
    match (entry, current) {
        (None, None) => true,
        (None, Some(_)) => false,
        (Some(prev), Some(cur)) => prev.is_committed() || Arc::ptr_eq(prev, cur),
        (Some(prev), None) => prev.is_committed(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SharedHookPipelineKey {
    artifact_sha256: [u8; 32],
    artifact_len: usize,
    profile: u8,
    format: u8,
    geom_tag: u8,
    depth: bool,
    vs_entry: String,
    fs_entry: String,
}

struct SharedHookPipelineEntry {
    compiled: Rc<CompiledHookPipeline>,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

type CachedSamplerEntry = (AnyResourceHandle, Option<Arc<DeferredFrameCommitToken>>);
type CachedFallbackTexEntry = (
    (AnyResourceHandle, AnyResourceHandle),
    Option<Arc<DeferredFrameCommitToken>>,
);

struct SharedShaderHookCache {
    max_entries: usize,
    entries: HashMap<SharedHookPipelineKey, SharedHookPipelineEntry>,
    lru: VecDeque<SharedHookPipelineKey>,
    linear_sampler: Option<CachedSamplerEntry>,
    fallback_tex: Option<CachedFallbackTexEntry>,
}

impl Default for SharedShaderHookCache {
    fn default() -> Self {
        Self {
            max_entries: DEFAULT_SHARED_SHADER_HOOK_CACHE_CAPACITY,
            entries: HashMap::new(),
            lru: VecDeque::new(),
            linear_sampler: None,
            fallback_tex: None,
        }
    }
}

impl SharedShaderHookCache {
    fn prune_abandoned(&mut self, current_token: Option<&Arc<DeferredFrameCommitToken>>) -> bool {
        let mut pruned = false;
        let before = self.entries.len();
        self.entries
            .retain(|_, e| deferred_token_live(e.commit_token.as_ref(), current_token));
        if self.entries.len() != before {
            self.lru.retain(|k| self.entries.contains_key(k));
            pruned = true;
        }
        if self
            .linear_sampler
            .as_ref()
            .is_some_and(|(_, tok)| !deferred_token_live(tok.as_ref(), current_token))
        {
            self.linear_sampler = None;
            pruned = true;
        }
        if self
            .fallback_tex
            .as_ref()
            .is_some_and(|(_, tok)| !deferred_token_live(tok.as_ref(), current_token))
        {
            self.fallback_tex = None;
            pruned = true;
        }
        pruned
    }

    fn set_capacity(&mut self, max_entries: usize) {
        self.max_entries = max_entries;
        while self.entries.len() > self.max_entries {
            if let Some(oldest) = self.lru.pop_front() {
                self.entries.remove(&oldest);
            } else {
                self.entries.clear();
                break;
            }
        }
    }

    fn get(
        &mut self,
        key: &SharedHookPipelineKey,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) -> Option<(Rc<CompiledHookPipeline>, Option<Arc<DeferredFrameCommitToken>>)> {
        let found = self.entries.get(key).and_then(|entry| {
            deferred_token_live(entry.commit_token.as_ref(), current_token)
                .then(|| (Rc::clone(&entry.compiled), entry.commit_token.clone()))
        });
        if found.is_some()
            && let Some(pos) = self.lru.iter().position(|k| k == key)
            && let Some(moved) = self.lru.remove(pos)
        {
            self.lru.push_back(moved);
        }
        found
    }

    fn insert(
        &mut self,
        key: SharedHookPipelineKey,
        compiled: Rc<CompiledHookPipeline>,
        commit_token: Option<Arc<DeferredFrameCommitToken>>,
    ) {
        if self.max_entries == 0 {
            return;
        }
        if let Some(existing) = self.entries.get_mut(&key) {
            existing.compiled = compiled;
            existing.commit_token = commit_token;
            if let Some(pos) = self.lru.iter().position(|k| k == &key)
                && let Some(moved) = self.lru.remove(pos)
            {
                self.lru.push_back(moved);
            }
            return;
        }
        while self.entries.len() >= self.max_entries {
            if let Some(oldest) = self.lru.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        self.entries.insert(
            key.clone(),
            SharedHookPipelineEntry {
                compiled,
                commit_token,
            },
        );
        self.lru.push_back(key);
    }
}

#[inline]
fn profile_tag(profile: GpuCanvasShaderProfile) -> u8 {
    match profile {
        GpuCanvasShaderProfile::WebGpu => 0,
        GpuCanvasShaderProfile::WebGl2 => 1,
        GpuCanvasShaderProfile::TrustedAppleMetal => 2,
        GpuCanvasShaderProfile::TrustedVulkanSpirV => 3,
    }
}

/// Computes the canonical artifact content hash + length for shared-cache lookup,
/// returning `None` when a native profile (`TrustedAppleMetal` / `TrustedVulkanSpirV`)
/// lacks verified matching [`GpuCanvasShaderProvenance`] so unauthorized calls never
/// hit a cached native pipeline.
fn shared_artifact_identity(
    artifact_bytes: &[u8],
    provenance: Option<&GpuCanvasShaderProvenance>,
    profile: GpuCanvasShaderProfile,
) -> Option<([u8; 32], usize)> {
    match profile {
        GpuCanvasShaderProfile::TrustedAppleMetal | GpuCanvasShaderProfile::TrustedVulkanSpirV => {
            let digest = provenance?.verified_digest(artifact_bytes)?;
            Some((digest, artifact_bytes.len()))
        }
        GpuCanvasShaderProfile::WebGpu | GpuCanvasShaderProfile::WebGl2 => {
            let mut hasher = Sha256::new();
            let canonical_len = if artifact_bytes.starts_with(&RSTB_MAGIC.to_le_bytes()) {
                hasher.update([0u8]);
                hasher.update(artifact_bytes);
                artifact_bytes.len().saturating_add(1)
            } else {
                hasher.update(artifact_bytes);
                artifact_bytes.len()
            };
            Some((hasher.finalize().into(), canonical_len))
        }
    }
}

struct LocalPipelineEntry {
    key: HookPipelineKey,
    compiled: Rc<CompiledHookPipeline>,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

struct AssetPipelines {
    first: LocalPipelineEntry,
    extra: Vec<LocalPipelineEntry>,
}

impl AssetPipelines {
    fn get(
        &self,
        key: &HookPipelineKey,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) -> Option<Rc<CompiledHookPipeline>> {
        if &self.first.key == key {
            return deferred_token_live(self.first.commit_token.as_ref(), current_token)
                .then(|| Rc::clone(&self.first.compiled));
        }
        self.extra
            .iter()
            .find(|e| &e.key == key)
            .and_then(|e| {
                deferred_token_live(e.commit_token.as_ref(), current_token)
                    .then(|| Rc::clone(&e.compiled))
            })
    }
}

/// ORE pipeline & fallback-resource cache for all declarative shader hooks
/// owned by one scene, backed by a bounded LRU cache shared on `OreContext` so
/// route transitions and repeated scenes reuse compiled shader libraries &
/// pipelines with zero recompilation.
#[derive(Default)]
pub struct ShaderHookGpuCache {
    ore: Option<WeakOreContextHandle>,
    view_sweeper_registry: Option<Weak<RefCell<SharedCanvasBindGroupRegistry>>>,
    view_cache: Rc<RefCell<SharedCanvasViewCache>>,
    pipelines: CompactU64HashMap<u64, AssetPipelines>,
    linear_sampler: Option<CachedSamplerEntry>,
    fallback_tex: Option<CachedFallbackTexEntry>,
}

impl ShaderHookGpuCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// Configures the bounded LRU capacity of the shared shader-hook pipeline
    /// cache stored on `ore`, immediately evicting excess oldest entries if lower.
    pub fn set_shared_cache_capacity(ore: &OreContextHandle, max_entries: usize) {
        let shared = ore
            .borrow()
            .contextBase()
            .sharedCache::<SharedShaderHookCache>();
        shared.borrow_mut().set_capacity(max_entries);
    }

    /// Returns the number of compiled shader-hook pipelines currently retained
    /// in the bounded LRU cache shared on `ore`.
    pub fn shared_cache_len(ore: &OreContextHandle) -> usize {
        let shared = ore
            .borrow()
            .contextBase()
            .sharedCache::<SharedShaderHookCache>();
        shared.borrow().entries.len()
    }

    /// Invalidates any local cached pipeline for `asset_id` (e.g. hot-reload).
    pub fn invalidate_asset(&mut self, asset_id: u32) {
        self.pipelines.remove(&u64::from(asset_id));
    }

    fn ensure_ore(&mut self, ore: &OreContextHandle) {
        let same = self
            .ore
            .as_ref()
            .is_some_and(|w| weak_ore_matches(w, ore));
        if !same {
            self.clear();
            self.ore = Some(stable_ore_weak(ore));
        }
    }

    fn get_pipeline(
        &self,
        key: &HookPipelineKey,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) -> Option<Rc<CompiledHookPipeline>> {
        self.pipelines
            .get(&u64::from(key.asset_id))
            .and_then(|bucket| bucket.get(key, current_token))
    }

    fn insert_pipeline(
        &mut self,
        key: HookPipelineKey,
        compiled: Rc<CompiledHookPipeline>,
        commit_token: Option<Arc<DeferredFrameCommitToken>>,
    ) {
        let asset_key = u64::from(key.asset_id);
        let entry = LocalPipelineEntry {
            key,
            compiled,
            commit_token,
        };
        if let Some(bucket) = self.pipelines.get_mut(&asset_key) {
            if bucket.first.key == entry.key {
                bucket.first = entry;
            } else if let Some(existing) = bucket.extra.iter_mut().find(|e| e.key == entry.key) {
                *existing = entry;
            } else {
                bucket.extra.push(entry);
            }
        } else {
            self.pipelines.insert(
                asset_key,
                AssetPipelines {
                    first: entry,
                    extra: Vec::new(),
                },
            );
        }
    }

    /// Clears this scene's local GPU cache references (call on device loss or
    /// scene teardown). Committed pipelines cached on `OreContext` remain
    /// available to sibling scenes sharing that context.
    pub fn clear(&mut self) {
        self.view_cache.borrow_mut().clear();
        self.view_sweeper_registry = None;
        self.ore = None;
        self.pipelines.clear();
        self.linear_sampler = None;
        self.fallback_tex = None;
    }

    /// Sweeps dead-canvas BindGroup and sample-view caches registered on the
    /// active `OreContext`, immediately releasing native GPU textures for
    /// evicted pooled canvases even on culled or idle surfaces.
    pub fn sweep_dead_canvas_caches(&self) {
        if let Some(ore) = self.ore.as_ref().and_then(Weak::upgrade) {
            sweep_dead_canvas_bind_groups(&ore);
        }
    }

    /// Eviction-gated variant of [`Self::sweep_dead_canvas_caches`]: O(1) no-op
    /// unless a pooled canvas was evicted since the active `OreContext`'s last sweep.
    pub fn sweep_dead_canvas_caches_if_evicted(&self) {
        if let Some(ore) = self.ore.as_ref().and_then(Weak::upgrade) {
            sweep_dead_canvas_bind_groups_if_evicted(&ore);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_or_compile_pipeline(
        &mut self,
        ore: &OreContextHandle,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
        local_key: HookPipelineKey,
        artifact_id: Option<([u8; 32], usize)>,
        asset_id: u32,
        artifact_bytes: &[u8],
        provenance: Option<GpuCanvasShaderProvenance>,
        profile: GpuCanvasShaderProfile,
        target_format: TextureFormat,
        geometry: ShaderHookDrawGeometry,
        depth: bool,
        pass_name: Option<&str>,
        requires_quad_vs: bool,
        fs_entry: &str,
        exact_fs_entry: bool,
    ) -> Result<Rc<CompiledHookPipeline>, String> {
        if let Some(hit) = self.get_pipeline(&local_key, current_token) {
            return Ok(hit);
        }
        let shared = ore
            .borrow()
            .contextBase()
            .sharedCache::<SharedShaderHookCache>();
        let pruned = shared.borrow_mut().prune_abandoned(current_token);
        if pruned {
            ore.borrow().clearInternedBindGroupLayouts();
        }
        let shared_key = artifact_id.map(|(artifact_sha256, artifact_len)| SharedHookPipelineKey {
            artifact_sha256,
            artifact_len,
            profile: profile_tag(profile),
            format: target_format as u8,
            geom_tag: local_key.geom_tag,
            depth: local_key.depth,
            vs_entry: local_key.vs_entry.clone(),
            fs_entry: local_key.fs_entry.clone(),
        });
        if let Some(ref skey) = shared_key
            && let Some((compiled, entry_token)) = shared.borrow_mut().get(skey, current_token)
        {
            self.insert_pipeline(local_key, Rc::clone(&compiled), entry_token);
            return Ok(compiled);
        }
        let compiled = Rc::new(compile_hook_pipeline(
            ore,
            asset_id,
            artifact_bytes,
            provenance,
            profile,
            target_format,
            geometry,
            depth,
            pass_name,
            requires_quad_vs,
            fs_entry,
            exact_fs_entry,
        )?);
        if let Some(skey) = shared_key {
            shared
                .borrow_mut()
                .insert(skey, Rc::clone(&compiled), current_token.cloned());
        }
        self.insert_pipeline(local_key, Rc::clone(&compiled), current_token.cloned());
        Ok(compiled)
    }

    /// Enqueues asynchronous background shader/PSO pre-compilation for a
    /// registered non-`Material3d` shader asset when `ore` supports background
    /// prewarming (e.g. Apple Metal `ContextMetal`).
    ///
    /// Returns `true` when every required pass pipeline was admitted (or the
    /// asset is non-retryable / skipped on this backend), and `false` when
    /// bounded prewarm capacity declined admission so the caller may retry on a
    /// subsequent frame.
    #[allow(clippy::too_many_arguments)]
    pub fn prewarm_asset_async(
        ore: &OreContextHandle,
        asset_id: u32,
        artifact_bytes: &[u8],
        provenance: Option<GpuCanvasShaderProvenance>,
        interface: &ShaderInterface,
        geometry_override: Option<ShaderGeometryKind>,
        depth: bool,
        speculative: bool,
    ) -> bool {
        if interface.hook_kind == ShaderHookKind::Material3d {
            return true;
        }
        let (supports, has_capacity, profile, target_format) = {
            let ctx = ore.borrow();
            let cap = if speculative {
                ctx.hasSpeculativeShaderPrewarmCapacity()
            } else {
                ctx.hasShaderPrewarmCapacity()
            };
            (
                ctx.supportsShaderPrewarm(),
                cap,
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
            )
        };
        if !supports || !has_capacity {
            return false;
        }
        let Ok(artifact) = decode_hook_artifact(asset_id, artifact_bytes, provenance, profile)
        else {
            // Corrupt, unauthorized, or unsupported artifacts are not retryable.
            return true;
        };
        let source_bytes: &[u8] = match &artifact {
            GpuCanvasShaderArtifact::TrustedAppleMetal(s) => s.source().as_bytes(),
            GpuCanvasShaderArtifact::WebGpu(s) => s.source.as_bytes(),
            GpuCanvasShaderArtifact::TrustedVulkanSpirV(s) => s.code(),
            GpuCanvasShaderArtifact::WebGl2(_) => return true,
        };
        let effective_geometry = if interface.hook_kind == ShaderHookKind::Paint {
            ShaderHookDrawGeometry::Paint {
                logical_width: 1.0,
                logical_height: 1.0,
                glyph_meta: None,
            }
        } else {
            geometry_from_params(
                geometry_override.unwrap_or(interface.geometry),
                16,
                16,
                3,
                1,
            )
        };
        let allow_depth =
            depth && !matches!(effective_geometry, ShaderHookDrawGeometry::Paint { .. });

        if interface.passes.is_empty() {
            let Some(hint) = build_hook_prewarm_hint(
                &artifact,
                effective_geometry,
                allow_depth,
                None,
                false,
                "fs_main",
                false,
                target_format,
                speculative,
            ) else {
                return true;
            };
            return ore
                .borrow_mut()
                .prewarmShaderSource(source_bytes, Some(&hint));
        }

        let Ok(plan) = interface.plan_passes() else {
            return true;
        };
        for &pass_idx in &plan.execution_order {
            let Some(spec) = interface.passes.get(pass_idx) else {
                continue;
            };
            let upstream = pass_reads_upstream_pass(spec);
            let step_geom = if upstream {
                ShaderHookDrawGeometry::Quad
            } else {
                effective_geometry
            };
            let requires_quad_vs =
                upstream && !matches!(effective_geometry, ShaderHookDrawGeometry::Quad);
            let step_depth = allow_depth && !upstream;
            let Some(hint) = build_hook_prewarm_hint(
                &artifact,
                step_geom,
                step_depth,
                Some(spec.name.as_str()),
                requires_quad_vs,
                spec.entry_point.as_str(),
                true,
                target_format,
                speculative,
            ) else {
                continue;
            };
            let ok = ore
                .borrow_mut()
                .prewarmShaderSource(source_bytes, Some(&hint));
            if !ok {
                return false;
            }
        }
        true
    }

    /// Pre-compiles and caches ORE pipelines for a registered shader asset so
    /// mounting it later during an animation does not stall mid-frame on shader
    /// library / pipeline creation. Reuses the bounded `OreContext` shared
    /// pipeline cache across scenes. No-op when `factory.ore()` is `None`.
    pub fn prewarm_asset(
        &mut self,
        factory: &mut dyn Factory,
        asset_id: u32,
        artifact_bytes: &[u8],
        provenance: Option<GpuCanvasShaderProvenance>,
        interface: &ShaderInterface,
        depth: bool,
    ) {
        self.prewarm_asset_with_geometry(
            factory,
            asset_id,
            artifact_bytes,
            provenance,
            interface,
            None,
            depth,
        );
    }

    /// Variant of [`Self::prewarm_asset`] accepting an optional node-level
    /// [`ShaderGeometryKind`] override.
    #[allow(clippy::too_many_arguments)]
    pub fn prewarm_asset_with_geometry(
        &mut self,
        factory: &mut dyn Factory,
        asset_id: u32,
        artifact_bytes: &[u8],
        provenance: Option<GpuCanvasShaderProvenance>,
        interface: &ShaderInterface,
        geometry_override: Option<ShaderGeometryKind>,
        depth: bool,
    ) {
        if interface.hook_kind == ShaderHookKind::Material3d {
            return;
        }
        let Some(ore) = factory.ore() else {
            return;
        };
        self.ensure_ore(&ore);
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        let (profile, target_format) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
            )
        };
        let artifact_id = shared_artifact_identity(artifact_bytes, provenance.as_ref(), profile);
        let effective_geometry = if interface.hook_kind == ShaderHookKind::Paint {
            ShaderHookDrawGeometry::Paint {
                logical_width: 1.0,
                logical_height: 1.0,
                glyph_meta: None,
            }
        } else {
            geometry_from_params(
                geometry_override.unwrap_or(interface.geometry),
                16,
                16,
                3,
                1,
            )
        };
        let allow_depth =
            depth && !matches!(effective_geometry, ShaderHookDrawGeometry::Paint { .. });
        let geom_tag_for = |geom: ShaderHookDrawGeometry| -> u8 {
            match geom {
                ShaderHookDrawGeometry::Quad => 0u8,
                ShaderHookDrawGeometry::Grid { .. } => 1u8,
                ShaderHookDrawGeometry::Custom { .. } => 2u8,
                ShaderHookDrawGeometry::Paint { .. } => 3u8,
            }
        };

        if interface.passes.is_empty() {
            let key = HookPipelineKey {
                asset_id,
                format: target_format as u8,
                geom_tag: geom_tag_for(effective_geometry),
                depth: allow_depth,
                vs_entry: "vs_main".to_owned(),
                fs_entry: "fs_main".to_owned(),
            };
            let _ = self.resolve_or_compile_pipeline(
                &ore,
                current_token.as_ref(),
                key,
                artifact_id,
                asset_id,
                artifact_bytes,
                provenance,
                profile,
                target_format,
                effective_geometry,
                allow_depth,
                None,
                false,
                "fs_main",
                false,
            );
            return;
        }

        let Ok(plan) = interface.plan_passes() else {
            return;
        };
        for &pass_idx in &plan.execution_order {
            let Some(spec) = interface.passes.get(pass_idx) else {
                continue;
            };
            let upstream = pass_reads_upstream_pass(spec);
            let step_geom = if upstream {
                ShaderHookDrawGeometry::Quad
            } else {
                effective_geometry
            };
            let requires_quad_vs =
                upstream && !matches!(effective_geometry, ShaderHookDrawGeometry::Quad);
            let step_depth = allow_depth && !upstream;
            let vs_cache_key = if requires_quad_vs {
                format!("quad:{}", spec.name)
            } else {
                format!("pass:{}", spec.name)
            };
            let key = HookPipelineKey {
                asset_id,
                format: target_format as u8,
                geom_tag: geom_tag_for(step_geom),
                depth: step_depth,
                vs_entry: vs_cache_key,
                fs_entry: spec.entry_point.clone(),
            };
            let _ = self.resolve_or_compile_pipeline(
                &ore,
                current_token.as_ref(),
                key,
                artifact_id,
                asset_id,
                artifact_bytes,
                provenance.clone(),
                profile,
                target_format,
                step_geom,
                step_depth,
                Some(spec.name.as_str()),
                requires_quad_vs,
                spec.entry_point.as_str(),
                true,
            );
        }
    }

    /// Renders one shader hook (single-pass or pruned, topologically-ordered
    /// multi-pass `@pass` DAG) into `state.front` on the active ORE context.
    /// Returns `Ok(Some(canvas))` when rendered on GPU, or `Ok(None)` when the
    /// factory has no live ORE context (headless/recording).
    pub fn execute_pass(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut ShaderHookSurfaceState,
        params: &ShaderHookPassParams<'_>,
    ) -> Result<Option<RenderCanvasHandle>, String> {
        self.execute_pass_with_pool(factory, state, params, None, true)
            .map(|opt| opt.map(|out| out.canvas))
    }

    /// Executes a declarative shader hook pass using `output_pool` for transient
    /// per-frame output canvases (when `!retain_output` and the shader has no
    /// temporal feedback) and for non-feedback multi-pass `@pass` intermediate
    /// targets, as well as adopting/recycling canvases on retained targets.
    ///
    /// Falls back cleanly to per-surface [`RetainedTarget`]s whenever `output_pool`
    /// is `None`, has no `canvas_content_host()`, or is at its live same-frame
    /// byte ceiling so visible shader effects are never dropped.
    pub fn execute_pass_with_pool<'p>(
        &mut self,
        factory: &mut dyn Factory,
        state: &mut ShaderHookSurfaceState,
        params: &ShaderHookPassParams<'_>,
        mut output_pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        retain_output: bool,
    ) -> Result<Option<ShaderHookPassOutput>, String> {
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
        let allow_depth =
            params.depth && !matches!(effective_geometry, ShaderHookDrawGeometry::Paint { .. });

        let layer_capture_bytes = params.layer_canvas.map_or(0u64, |c| {
            let b = c.borrow();
            u64::from(b.width())
                .saturating_mul(u64::from(b.height()))
                .saturating_mul(4)
        });
        let estimated_bytes = estimate_multipass_target_bytes(
            params.width,
            params.height,
            params.interface,
            params.has_feedback,
            allow_depth,
        )?;
        let total_estimated_bytes = estimated_bytes.saturating_add(layer_capture_bytes);
        if total_estimated_bytes > MAX_SHADER_AGGREGATE_TARGET_BYTES {
            if let Some(pool) = output_pool.as_deref_mut() {
                state.release_targets_into_pool(pool);
            } else {
                state.release_targets();
            }
            return Err(format!(
                "shader target allocation ({total_estimated_bytes} bytes) exceeds per-instance budget of {MAX_SHADER_AGGREGATE_TARGET_BYTES} bytes"
            ));
        }

        // Invalidate feedback history and bind-group caches whenever the bound shader
        // asset changes so same-named/same-sized feedback passes never sample a prior
        // shader's output.
        if state.last_asset_id != Some(params.asset_id) {
            state.invalidate_feedback_history();
            state.clear_bind_group_caches();
            state.last_asset_id = Some(params.asset_id);
        }

        let Some(ore) = factory.ore() else {
            return Ok(None);
        };
        self.ensure_ore(&ore);
        if let Some(pool) = output_pool.as_deref_mut() {
            pool.sync_render_domain(factory);
        }
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        maybe_sweep_dead_canvas_bind_groups_for_frame(
            &ore,
            current_token.as_ref(),
            factory.render_frame_id(),
        );
        let (profile, target_format, is_recording, can_cache_canvas_views) = {
            let ctx = ore.borrow();
            (
                profile_for_target(ctx.shaderTarget()),
                ctx.canvasTargetFormat(),
                ctx.isRecording(),
                can_cache_canvas_sample_views(&*ctx, current_token.as_ref()),
            )
        };
        let can_cache_bg = can_cache_deferred_bg(is_recording, current_token.as_ref());
        let effective_token = if is_recording {
            current_token.as_ref()
        } else {
            None
        };
        let entry_token = effective_token.cloned();

        // Ensure per-surface retained GPU resources belong to this exact OreContext
        // and target format, and evict deferred resources created in an abandoned frame.
        let same_surface_ore = state
            .ore
            .as_ref()
            .is_some_and(|w| weak_ore_matches(w, &ore))
            && state.ore_format == Some(target_format);
        if !same_surface_ore {
            state.clear_gpu_resources();
            state.ore = Some(stable_ore_weak(&ore));
            state.ore_format = Some(target_format);
            state.bg_sweeper_registry = None;
        } else if is_recording
            && state
                .resources_commit_token
                .as_ref()
                .is_some_and(|tok| !deferred_token_live(Some(tok), effective_token))
        {
            state.clear_gpu_resources();
        }

        let geom_tag_for = |geom: ShaderHookDrawGeometry| -> u8 {
            match geom {
                ShaderHookDrawGeometry::Quad => 0u8,
                ShaderHookDrawGeometry::Grid { .. } => 1u8,
                ShaderHookDrawGeometry::Custom { .. } => 2u8,
                ShaderHookDrawGeometry::Paint { .. } => 3u8,
            }
        };

        // Plan execution steps: either 1 single-pass stage ("fs_main") or
        // the pruned, topologically-ordered multi-pass `@pass` DAG.
        struct PlannedStep<'a> {
            name: Option<&'a str>,
            fs_entry: &'a str,
            exact_fs_entry: bool,
            requires_quad_vs: bool,
            width: u32,
            height: u32,
            geometry: ShaderHookDrawGeometry,
            depth: bool,
            reads: &'a [String],
            is_final: bool,
        }

        let (steps, uses_final_feedback, active_feedback_intermediates): (
            Vec<PlannedStep<'_>>,
            bool,
            Vec<&str>,
        ) = if params.interface.passes.is_empty() {
            let dead_ptrs: Vec<_> = state
                .named_pass_targets
                .values()
                .chain(state.named_pass_prev_targets.values())
                .map(|t| Rc::as_ptr(&t.canvas))
                .collect();
            for ptr in dead_ptrs {
                state.evict_canvas_ptr(ptr);
            }
            for (_, target) in state.named_pass_targets.drain_pairs() {
                recycle_retained_target(target, output_pool.as_deref_mut());
            }
            for (_, target) in state.named_pass_prev_targets.drain_pairs() {
                recycle_retained_target(target, output_pool.as_deref_mut());
            }
            state.named_pass_prev_valid.clear();
            state.named_pass_depths.clear();
            let uses_fb = params.has_feedback || params.interface.reads.uses_prev;
            (
                vec![PlannedStep {
                    name: None,
                    fs_entry: "fs_main",
                    exact_fs_entry: false,
                    requires_quad_vs: false,
                    width: params.width,
                    height: params.height,
                    geometry: effective_geometry,
                    depth: allow_depth,
                    reads: &[],
                    is_final: true,
                }],
                uses_fb,
                Vec::new(),
            )
        } else {
            let plan = params.interface.plan_passes()?;
            let final_pass_idx = params.interface.passes.len() - 1;
            // Final-pass ping-pong (`state.prev`) serves explicit `has_feedback`,
            // `nux_prev`, or `<final_pass_name>.prev`.
            let uses_final_fb = params.has_feedback
                || plan.uses_prev
                || plan.feedback_passes.contains(&final_pass_idx);
            let total_steps = plan.execution_order.len();
            let mut active_intermediates: Vec<&str> = Vec::with_capacity(total_steps);
            let mut active_fb_intermediates: Vec<&str> = Vec::new();
            let mut planned = Vec::with_capacity(total_steps);
            for &pass_idx in &plan.execution_order {
                let spec = &params.interface.passes[pass_idx];
                let is_final = pass_idx == final_pass_idx;
                if !is_final {
                    let pname = spec.name.as_str();
                    if !active_intermediates.contains(&pname) {
                        active_intermediates.push(pname);
                    }
                    if plan.feedback_passes.contains(&pass_idx)
                        && !active_fb_intermediates.contains(&pname)
                    {
                        active_fb_intermediates.push(pname);
                    }
                }
                let (pw, ph) = multipass_target_dimensions(params.width, params.height, spec.scale);
                let upstream = pass_reads_upstream_pass(spec);
                let step_geom = if upstream {
                    ShaderHookDrawGeometry::Quad
                } else {
                    effective_geometry
                };
                let requires_quad_vs =
                    upstream && !matches!(effective_geometry, ShaderHookDrawGeometry::Quad);
                let step_depth = allow_depth && !upstream;
                planned.push(PlannedStep {
                    name: Some(spec.name.as_str()),
                    fs_entry: spec.entry_point.as_str(),
                    exact_fs_entry: true,
                    requires_quad_vs,
                    width: pw,
                    height: ph,
                    geometry: step_geom,
                    depth: step_depth,
                    reads: &spec.reads,
                    is_final,
                });
            }
            // Drop targets belonging to pruned or removed passes immediately,
            // evicting dependent cached bind groups / wrapped views first.
            let dead_named_keys: Vec<String> = state
                .named_pass_targets
                .keys()
                .filter(|name| !active_intermediates.contains(&name.as_str()))
                .cloned()
                .collect();
            let dead_prev_keys: Vec<String> = state
                .named_pass_prev_targets
                .keys()
                .filter(|name| !active_fb_intermediates.contains(&name.as_str()))
                .cloned()
                .collect();
            for name in dead_named_keys {
                if let Some(target) = state.named_pass_targets.remove(&name) {
                    state.evict_canvas_ptr(Rc::as_ptr(&target.canvas));
                    recycle_retained_target(target, output_pool.as_deref_mut());
                }
            }
            for name in dead_prev_keys {
                if let Some(target) = state.named_pass_prev_targets.remove(&name) {
                    state.evict_canvas_ptr(Rc::as_ptr(&target.canvas));
                    recycle_retained_target(target, output_pool.as_deref_mut());
                }
            }
            state
                .named_pass_prev_valid
                .retain(|name| active_fb_intermediates.contains(&name));
            state
                .named_pass_depths
                .retain(|name, _| active_intermediates.contains(&name));
            (planned, uses_final_fb, active_fb_intermediates)
        };

        let Some(final_step) = steps.iter().find(|s| s.is_final) else {
            return Ok(None);
        };
        let final_pass_name = final_step.name;
        let final_w = final_step.width;
        let final_h = final_step.height;
        let final_depth = final_step.depth;

        // Compile/cache ORE pipelines for every reachable step before allocating targets.
        let mut step_pipelines: Vec<Rc<CompiledHookPipeline>> = Vec::with_capacity(steps.len());
        let mut cached_artifact_id: Option<Option<([u8; 32], usize)>> = None;
        for step in &steps {
            let vs_cache_key = if step.requires_quad_vs {
                format!("quad:{}", step.name.unwrap_or("post"))
            } else if let Some(pname) = step.name {
                format!("pass:{pname}")
            } else {
                "vs_main".to_owned()
            };
            let key = HookPipelineKey {
                asset_id: params.asset_id,
                format: target_format as u8,
                geom_tag: geom_tag_for(step.geometry),
                depth: step.depth,
                vs_entry: vs_cache_key,
                fs_entry: step.fs_entry.to_owned(),
            };
            let compiled = if let Some(hit) = self.get_pipeline(&key, current_token.as_ref()) {
                hit
            } else {
                let artifact_id = *cached_artifact_id.get_or_insert_with(|| {
                    shared_artifact_identity(
                        params.artifact_bytes,
                        params.provenance.as_ref(),
                        profile,
                    )
                });
                self.resolve_or_compile_pipeline(
                    &ore,
                    current_token.as_ref(),
                    key,
                    artifact_id,
                    params.asset_id,
                    params.artifact_bytes,
                    params.provenance.clone(),
                    profile,
                    target_format,
                    step.geometry,
                    step.depth,
                    step.name,
                    step.requires_quad_vs,
                    step.fs_entry,
                    step.exact_fs_entry,
                )?
            };
            step_pipelines.push(compiled);
        }

        let mut allocated_surface_resource = false;

        self.view_cache
            .borrow_mut()
            .prune(is_recording, can_cache_canvas_views, current_token.as_ref());

        struct TransientHookTarget {
            // Drop ORE color view BEFORE the underlying canvas handle.
            view: AnyResourceHandle,
            canvas: RenderCanvasHandle,
            width: u32,
            height: u32,
        }

        // Ensure final front (and optional prev feedback) render canvases match final pass size.
        // Transient non-feedback outputs (ShaderEffect, time-animated ShaderDrawable/ShaderPaint,
        // per-glyph Paint, video/scissored passes) lease directly from `output_pool` so sibling
        // and mount/unmount shaders share pooled canvases with zero standalone `MTLTexture` churn.
        let reuse_front_capacity = params.allow_capacity_reuse
            && !uses_final_feedback
            && params.interface.passes.is_empty()
            && !final_depth;
        let remaining_front_budget =
            MAX_SHADER_AGGREGATE_TARGET_BYTES.saturating_sub(layer_capture_bytes);
        let use_transient_front = !uses_final_feedback && !retain_output && output_pool.is_some();
        let mut transient_front: Option<TransientHookTarget> = None;

        if use_transient_front {
            if let Some(old_prev) = state.prev.take() {
                state.evict_canvas_ptr(Rc::as_ptr(&old_prev.canvas));
                recycle_retained_target(old_prev, output_pool.as_deref_mut());
            }
            state.prev_valid = false;
            if let Some(pool) = output_pool.as_deref_mut()
                && let Some(host) = factory.canvas_content_host()
            {
                let max_dim = host.borrow().max_canvas_dim().max(1);
                let leased = if reuse_front_capacity {
                    pool.acquire_bucketed_canvas(
                        &mut *host.borrow_mut(),
                        final_w,
                        final_h,
                        max_dim,
                        remaining_front_budget,
                    )
                } else {
                    pool.acquire_exact_canvas(&mut *host.borrow_mut(), final_w, final_h)
                        .map(|c| (c, final_w, final_h))
                };
                if let Some((canvas, bw, bh)) = leased {
                    if let Some(old_front) = state.front.take() {
                        state.evict_canvas_ptr(Rc::as_ptr(&old_front.canvas));
                        recycle_retained_target(old_front, Some(pool));
                    }
                    let view = match resolve_cached_canvas_color_view(
                        factory,
                        &ore,
                        &self.view_cache,
                        &mut self.view_sweeper_registry,
                        &canvas,
                        is_recording,
                        can_cache_canvas_views,
                        effective_token,
                        "shader hook pooled render canvas could not be wrapped",
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            pool.release_unused_canvas(&canvas);
                            return Err(e);
                        }
                    };
                    transient_front = Some(TransientHookTarget {
                        view,
                        canvas,
                        width: bw,
                        height: bh,
                    });
                }
            }
        }

        if transient_front.is_none() {
            let old_front_ptr = state.front.as_ref().map(|t| Rc::as_ptr(&t.canvas));
            let old_front_dims = state.front.as_ref().map(|t| (t.width, t.height));
            let front_reallocated = ensure_retained_target_with_policy_and_budget_and_pool(
                factory,
                &ore,
                &mut state.front,
                final_w,
                final_h,
                reuse_front_capacity.then_some(CapacityReusePolicy::SHADER_HOOK),
                remaining_front_budget,
                output_pool.as_deref_mut(),
            )?;
            if front_reallocated {
                allocated_surface_resource = true;
                if let Some(ptr) = old_front_ptr {
                    state.evict_canvas_ptr(ptr);
                }
            }
            if uses_final_feedback {
                let old_prev_ptr = state.prev.as_ref().map(|t| Rc::as_ptr(&t.canvas));
                // `state.prev` is read-only (`nux_prev`) during this pass, so
                // keep it intact when its dimensions match even while another
                // deferred frame is in flight (only detaching written `front`).
                let prev_reallocated = ensure_retained_target_with_policy_and_budget_and_pool_ex(
                    factory,
                    &ore,
                    &mut state.prev,
                    final_w,
                    final_h,
                    None,
                    MAX_SHADER_AGGREGATE_TARGET_BYTES,
                    output_pool.as_deref_mut(),
                    true,
                )?;
                if prev_reallocated {
                    allocated_surface_resource = true;
                    if let Some(ptr) = old_prev_ptr {
                        state.evict_canvas_ptr(ptr);
                    }
                }
                if prev_reallocated
                    || (front_reallocated && old_front_dims != Some((final_w, final_h)))
                {
                    state.prev_valid = false;
                }
            } else {
                if let Some(old_prev) = state.prev.take() {
                    state.evict_canvas_ptr(Rc::as_ptr(&old_prev.canvas));
                    recycle_retained_target(old_prev, output_pool.as_deref_mut());
                }
                state.prev_valid = false;
            }
        }
        if !final_depth {
            state.depth = None;
        }

        // Ensure intermediate render canvases (and per-pass ping-pong prev canvases)
        // for reachable non-final passes, leasing non-feedback intermediates from
        // `output_pool` when available.
        let mut transient_named_targets: CompactStringHashMap<TransientHookTarget> =
            CompactStringHashMap::new();
        for step in &steps {
            if step.is_final {
                continue;
            }
            if let Some(pass_name) = step.name {
                let is_fb_intermediate = active_feedback_intermediates.contains(&pass_name);
                let mut leased_transient = false;
                if !is_fb_intermediate
                    && let Some(pool) = output_pool.as_deref_mut()
                    && let Some(host) = factory.canvas_content_host()
                    && let Some(canvas) =
                        pool.acquire_exact_canvas(&mut *host.borrow_mut(), step.width, step.height)
                {
                    if let Some(old_named) = state.named_pass_targets.remove(pass_name) {
                        state.evict_canvas_ptr(Rc::as_ptr(&old_named.canvas));
                        recycle_retained_target(old_named, Some(pool));
                    }
                    let view = match resolve_cached_canvas_color_view(
                        factory,
                        &ore,
                        &self.view_cache,
                        &mut self.view_sweeper_registry,
                        &canvas,
                        is_recording,
                        can_cache_canvas_views,
                        effective_token,
                        "shader hook pooled intermediate canvas could not be wrapped",
                    ) {
                        Ok(v) => v,
                        Err(e) => {
                            pool.release_unused_canvas(&canvas);
                            return Err(e);
                        }
                    };
                    transient_named_targets.insert(
                        pass_name.to_owned(),
                        TransientHookTarget {
                            view,
                            canvas,
                            width: step.width,
                            height: step.height,
                        },
                    );
                    leased_transient = true;
                }
                if !leased_transient {
                    let old_named_ptr = state
                        .named_pass_targets
                        .get(pass_name)
                        .map(|t| Rc::as_ptr(&t.canvas));
                    let old_named_dims = state
                        .named_pass_targets
                        .get(pass_name)
                        .map(|t| (t.width, t.height));
                    let front_reallocated = ensure_named_pass_target_with_pool(
                        factory,
                        &ore,
                        &mut state.named_pass_targets,
                        pass_name,
                        step.width,
                        step.height,
                        output_pool.as_deref_mut(),
                        false,
                    )?;
                    if front_reallocated {
                        allocated_surface_resource = true;
                        if let Some(ptr) = old_named_ptr {
                            state.evict_canvas_ptr(ptr);
                        }
                    }
                    if is_fb_intermediate {
                        let old_named_prev_ptr = state
                            .named_pass_prev_targets
                            .get(pass_name)
                            .map(|t| Rc::as_ptr(&t.canvas));
                        let prev_reallocated = ensure_named_pass_target_with_pool(
                            factory,
                            &ore,
                            &mut state.named_pass_prev_targets,
                            pass_name,
                            step.width,
                            step.height,
                            output_pool.as_deref_mut(),
                            true,
                        )?;
                        if prev_reallocated {
                            allocated_surface_resource = true;
                            if let Some(ptr) = old_named_prev_ptr {
                                state.evict_canvas_ptr(ptr);
                            }
                        }
                        if prev_reallocated
                            || (front_reallocated
                                && old_named_dims != Some((step.width, step.height)))
                        {
                            state.named_pass_prev_valid.remove(pass_name);
                        }
                    }
                }
                if !step.depth {
                    state.named_pass_depths.remove(pass_name);
                }
            }
        }

        // Upload shared per-frame resources (sampler, fallback tex, UBOs, meshes) once.
        let mut use_paint_mesh = false;
        let ubo_size = params.interface.ubo_size;
        // Resolve shared linear sampler & 1x1 fallback texture from local cache ->
        // OreContext shared cache -> allocate once.
        if self
            .linear_sampler
            .as_ref()
            .is_some_and(|(_, tok)| !deferred_token_live(tok.as_ref(), current_token.as_ref()))
        {
            self.linear_sampler = None;
        }
        if self
            .fallback_tex
            .as_ref()
            .is_some_and(|(_, tok)| !deferred_token_live(tok.as_ref(), current_token.as_ref()))
        {
            self.fallback_tex = None;
        }
        if self.linear_sampler.is_none() || self.fallback_tex.is_none() {
            let shared = ore
                .borrow()
                .contextBase()
                .sharedCache::<SharedShaderHookCache>();
            let pruned = shared.borrow_mut().prune_abandoned(current_token.as_ref());
            if pruned {
                ore.borrow().clearInternedBindGroupLayouts();
            }
            if self.linear_sampler.is_none()
                && let Some((s, tok)) = shared.borrow().linear_sampler.clone()
                && deferred_token_live(tok.as_ref(), current_token.as_ref())
            {
                self.linear_sampler = Some((s, tok));
            }
            if self.fallback_tex.is_none()
                && let Some((ft, tok)) = shared.borrow().fallback_tex.clone()
                && deferred_token_live(tok.as_ref(), current_token.as_ref())
            {
                self.fallback_tex = Some((ft, tok));
            }
            if self.linear_sampler.is_none() {
                let s = {
                    let mut ctx = ore.borrow_mut();
                    ctx.clearLastError();
                    ctx.makeSampler(&SamplerDesc {
                        minFilter: Filter::linear,
                        magFilter: Filter::linear,
                        wrapU: WrapMode::clampToEdge,
                        wrapV: WrapMode::clampToEdge,
                        maxLod: 0.0,
                        ..SamplerDesc::default()
                    })
                    .ok_or_else(|| format!("shader hook sampler failed: {}", ctx.lastError()))?
                };
                shared.borrow_mut().linear_sampler = Some((s.clone(), current_token.clone()));
                self.linear_sampler = Some((s, current_token.clone()));
            }
            if self.fallback_tex.is_none() {
                let ft = {
                    let mut ctx = ore.borrow_mut();
                    crate::model3d_runner::make_solid_1x1_texture(
                        &mut *ctx,
                        [0, 0, 0, 0],
                        "nux.fallback.transparent",
                    )?
                };
                shared.borrow_mut().fallback_tex = Some((ft.clone(), current_token.clone()));
                self.fallback_tex = Some((ft, current_token.clone()));
            }
        }
        {
            let mut ctx = ore.borrow_mut();

            // Ensure Group 0 NuxFrame UBO (64 bytes) exists and upload current frame values.
            let frame_bytes = params.frame.to_le_bytes();
            if ensure_fixed_uniform_buffer(
                &mut *ctx,
                &mut state.frame_ubo,
                &frame_bytes,
                "nux.frame",
                "NuxFrame UBO",
            )? {
                allocated_surface_resource = true;
            }

            // Ensure Paint metadata UBO (48 bytes) and Paint VB when executing Paint hooks.
            if let ShaderHookDrawGeometry::Paint {
                logical_width,
                logical_height,
                glyph_meta,
            } = effective_geometry
            {
                let resolved_meta = glyph_meta
                    .unwrap_or_else(|| PaintGlyphMeta::full_box(logical_width, logical_height));
                let paint_meta_bytes = pack_paint_meta_ubo(resolved_meta);
                if ensure_fixed_uniform_buffer(
                    &mut *ctx,
                    &mut state.paint_meta_ubo,
                    &paint_meta_bytes,
                    "nux.paint_meta",
                    "NuxPaintMeta UBO",
                )? {
                    allocated_surface_resource = true;
                }

                if let Some(custom_verts) = params.paint_vertices
                    && !custom_verts.is_empty()
                {
                    state.paint_mesh = Some(build_paint_mesh(&mut *ctx, custom_verts)?);
                    allocated_surface_resource = true;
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
                        allocated_surface_resource = true;
                    }
                }
            }

            // Ensure Group 1 Inputs UBO exists if ubo_size > 0 and upload packed uniform bytes.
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
                    // Drop dependent Group 1 bind groups BEFORE replacing the UBO
                    // (consumer-before-producer drop order).
                    state.cached_group1.clear();
                    let buf = make_ore_buffer(
                        &mut *ctx,
                        BufferUsage::uniform,
                        &upload,
                        false,
                        "nux.inputs",
                        "Inputs UBO",
                    )?;
                    state.inputs_ubo = Some(buf);
                    state.inputs_ubo_size = ubo_size;
                    allocated_surface_resource = true;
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
                    allocated_surface_resource = true;
                }
            }

            // Ensure optional depth32float textures for any depth-enabled steps.
            for step in &steps {
                if !step.depth {
                    continue;
                }
                if step.is_final {
                    if ensure_hook_depth_target(&mut *ctx, &mut state.depth, step.width, step.height)?
                    {
                        allocated_surface_resource = true;
                    }
                } else if let Some(pass_name) = step.name {
                    let mut slot = state.named_pass_depths.remove(pass_name);
                    if ensure_hook_depth_target(&mut *ctx, &mut slot, step.width, step.height)? {
                        allocated_surface_resource = true;
                    }
                    if let Some(d) = slot {
                        state.named_pass_depths.insert(pass_name.to_owned(), d);
                    }
                }
            }
        }
        if allocated_surface_resource && is_recording {
            state.resources_commit_token = current_token.clone();
        }

        let (sampler, _) = self
            .linear_sampler
            .as_ref()
            .ok_or_else(|| "missing linear sampler".to_owned())?;
        let ((_, fallback_view), _) = self
            .fallback_tex
            .as_ref()
            .ok_or_else(|| "missing fallback texture".to_owned())?;
        let sampler_key = ore_resource_key(sampler);
        let fallback_view_key = ore_resource_key(fallback_view);
        let max_group1_entries = steps.len().clamp(1, MAX_CACHED_GROUP1_ENTRIES);

        // Prune uncommitted deferred entries, dead weak-canvas entries, and entries
        // referencing superseded sampler/fallback handles before executing passes.
        if !can_cache_bg {
            state.clear_bind_group_caches();
        } else {
            {
                let mut g0 = state.group0_cache.borrow_mut();
                g0.cached_group0.retain(|entry| {
                    entry.key.sampler == sampler_key
                        && deferred_token_live(entry.commit_token.as_ref(), effective_token)
                        && entry.canvas_weaks.iter().all(|w| w.strong_count() > 0)
                });
                prune_cached_canvas_views(
                    &mut g0.cached_canvas_views,
                    is_recording,
                    current_token.as_ref(),
                );
            }
            state.cached_group1.retain(|entry| {
                entry.key.sampler == sampler_key
                    && entry.key.fallback_view == fallback_view_key
                    && deferred_token_live(entry.commit_token.as_ref(), effective_token)
            });
        }

        // Execution-local wrapped view deduplication for uncached user textures
        // (live video / mutable deferred images) so multi-pass `@pass` shaders
        // sampling the same user texture across passes wrap it at most once per
        // `execute_pass` with zero cross-frame retention.
        let mut frame_uncached_user_views: [(u8, Option<AnyResourceHandle>);
            MAX_GROUP1_USER_TEXTURES] = std::array::from_fn(|_| (0, None));
        let mut frame_uncached_user_view_count: usize = 0;

        // Execute each planned pass in topological order, binding upstream pass
        // outputs (or `nux_layer` / `nux_prev`) into Group 0 sampled texture slots.
        for (step, compiled) in steps.iter().zip(step_pipelines.iter()) {
            let mut newly_wrapped_canvases: Vec<(RenderCanvasHandle, AnyResourceHandle)> =
                Vec::new();
            let mut pending_group0_entry: Option<CachedGroup0Entry> = None;
            let mut pending_group1_entry: Option<CachedGroup1Entry> = None;

            let (group0, group1) = {
                let mut ctx = ore.borrow_mut();

                let group0 = if let Some(ref layout0) = compiled.group0_layout {
                    let mut has_frame_ubo = false;
                    let mut has_paint_meta_ubo = false;
                    let mut tex_bindings: Vec<u32> = Vec::new();
                    let mut sampler_bindings: Vec<u32> = Vec::new();
                    if let Some(base) = layout0.bindGroupLayoutBase() {
                        for entry in base.entries() {
                            match (entry.binding, entry.kind) {
                                (0, BindingKind::uniformBuffer) => has_frame_ubo = true,
                                (3, BindingKind::uniformBuffer) => has_paint_meta_ubo = true,
                                (_, BindingKind::sampledTexture) => {
                                    tex_bindings.push(entry.binding);
                                }
                                (_, BindingKind::sampler) => {
                                    sampler_bindings.push(entry.binding);
                                }
                                _ => {}
                            }
                        }
                    }
                    crate::compact_sort::sort_unstable(&mut tex_bindings);

                    // Resolve only the sampled canvas inputs actually referenced by `layout0`.
                    let mut read_views_owned: Vec<Option<AnyResourceHandle>> =
                        Vec::with_capacity(tex_bindings.len());
                    let mut read_canvas_weaks: Vec<WeakRenderCanvas> = Vec::new();
                    let mut has_canvas_read = false;
                    let mut all_g0_wrapped = true;
                    let mut g0_cache = state.group0_cache.borrow_mut();
                    let mut resolve_read_canvas =
                        |canvas_opt: Option<&RenderCanvasHandle>,
                         ctx: &mut dyn ContextApi,
                         cached_views: &mut Vec<CachedCanvasSampleView>,
                         newly_wrapped: &mut Vec<(RenderCanvasHandle, AnyResourceHandle)>|
                         -> Option<AnyResourceHandle> {
                            let canvas = canvas_opt?;
                            has_canvas_read = true;
                            if can_cache_canvas_views {
                                if let Some(hit) =
                                    lookup_cached_canvas_view(cached_views, canvas, is_recording)
                                {
                                    read_canvas_weaks.push(Rc::downgrade(canvas));
                                    return Some(hit);
                                }
                                if let Some((_, pending)) = newly_wrapped
                                    .iter()
                                    .find(|(c, _)| Rc::ptr_eq(c, canvas))
                                {
                                    read_canvas_weaks.push(Rc::downgrade(canvas));
                                    return Some(pending.clone());
                                }
                            }
                            if let Some(view) = wrap_canvas_for_sampling(ctx, canvas) {
                                if can_cache_canvas_views {
                                    read_canvas_weaks.push(Rc::downgrade(canvas));
                                    newly_wrapped.push((Rc::clone(canvas), view.clone()));
                                }
                                Some(view)
                            } else {
                                all_g0_wrapped = false;
                                None
                            }
                        };

                    if !tex_bindings.is_empty() {
                        if step.name.is_none() {
                            // Legacy single-pass contract: binding 1 gets `nux_layer`,
                            // falling back to `nux_prev` if `nux_layer` is absent OR
                            // fails to wrap while valid feedback history exists.
                            let mut resolved = resolve_read_canvas(
                                params.layer_canvas,
                                &mut *ctx,
                                &mut g0_cache.cached_canvas_views,
                                &mut newly_wrapped_canvases,
                            );
                            if resolved.is_none()
                                && params.interface.reads.uses_prev
                                && state.prev_valid
                                && let Some(prev_canvas) = state.prev.as_ref().map(|t| &t.canvas)
                            {
                                resolved = resolve_read_canvas(
                                    Some(prev_canvas),
                                    &mut *ctx,
                                    &mut g0_cache.cached_canvas_views,
                                    &mut newly_wrapped_canvases,
                                );
                            }
                            read_views_owned.push(resolved);
                        } else {
                            for read_name in step.reads.iter().take(tex_bindings.len()) {
                                let canvas_opt = if read_name == NUX_PASS_INPUT_LAYER {
                                    params.layer_canvas
                                } else if read_name == NUX_PASS_INPUT_PREV {
                                    state
                                        .prev_valid
                                        .then(|| state.prev.as_ref().map(|t| &t.canvas))
                                        .flatten()
                                } else if let Some(target_name) = parse_pass_prev_read(read_name) {
                                    let target = if final_pass_name == Some(target_name) {
                                        state.prev_valid.then_some(state.prev.as_ref()).flatten()
                                    } else if state.named_pass_prev_valid.contains(target_name) {
                                        state.named_pass_prev_targets.get(target_name)
                                    } else {
                                        None
                                    };
                                    target.map(|t| &t.canvas)
                                } else {
                                    if final_pass_name == Some(read_name.as_str()) {
                                        transient_front
                                            .as_ref()
                                            .map(|t| &t.canvas)
                                            .or_else(|| state.front.as_ref().map(|t| &t.canvas))
                                    } else {
                                        transient_named_targets
                                            .get(read_name.as_str())
                                            .map(|t| &t.canvas)
                                            .or_else(|| {
                                                state
                                                    .named_pass_targets
                                                    .get(read_name.as_str())
                                                    .map(|t| &t.canvas)
                                            })
                                    }
                                };
                                read_views_owned.push(resolve_read_canvas(
                                    canvas_opt,
                                    &mut *ctx,
                                    &mut g0_cache.cached_canvas_views,
                                    &mut newly_wrapped_canvases,
                                ));
                            }
                        }
                    }

                    let g0_cacheable = can_cache_bg
                        && (!has_canvas_read || can_cache_canvas_views)
                        && all_g0_wrapped
                        && tex_bindings.len() <= crate::nxif::MAX_NXIF_PASS_READS;
                    let g0_key = g0_cacheable.then(|| {
                        let mut key_bindings = [0u32; crate::nxif::MAX_NXIF_PASS_READS];
                        let mut key_views = [None; crate::nxif::MAX_NXIF_PASS_READS];
                        for (read_idx, &binding) in tex_bindings.iter().enumerate() {
                            key_bindings[read_idx] = binding;
                            let view = read_views_owned
                                .get(read_idx)
                                .and_then(|v| v.as_ref())
                                .unwrap_or(fallback_view);
                            key_views[read_idx] = Some(ore_resource_key(view));
                        }
                        CachedGroup0Key {
                            layout: ore_resource_key(layout0),
                            frame_ubo: has_frame_ubo
                                .then(|| state.frame_ubo.as_ref().map(ore_resource_key))
                                .flatten(),
                            paint_meta_ubo: has_paint_meta_ubo
                                .then(|| state.paint_meta_ubo.as_ref().map(ore_resource_key))
                                .flatten(),
                            sampler: sampler_key,
                            read_count: tex_bindings.len() as u8,
                            read_bindings: key_bindings,
                            read_views: key_views,
                        }
                    });

                    if let Some(key) = g0_key
                        && let Some(pos) = g0_cache.cached_group0.iter().position(|e| e.key == key)
                    {
                        if pos != 0 {
                            g0_cache.cached_group0[..=pos].rotate_right(1);
                        }
                        Some(g0_cache.cached_group0[0].bind_group.clone())
                    } else {
                        drop(g0_cache);
                        let mut ubos = Vec::new();
                        if has_frame_ubo
                            && let Some(ref frame_buf) = state.frame_ubo
                        {
                            ubos.push(UBOEntry {
                                slot: 0,
                                buffer: Some(frame_buf),
                                offset: 0,
                                size: 0,
                            });
                        }
                        if has_paint_meta_ubo
                            && let Some(ref meta_buf) = state.paint_meta_ubo
                        {
                            ubos.push(UBOEntry {
                                slot: 3,
                                buffer: Some(meta_buf),
                                offset: 0,
                                size: 0,
                            });
                        }
                        let mut textures = Vec::with_capacity(tex_bindings.len());
                        for (read_idx, binding) in tex_bindings.into_iter().enumerate() {
                            let view = read_views_owned
                                .get(read_idx)
                                .and_then(|v| v.as_ref())
                                .unwrap_or(fallback_view);
                            textures.push(TexEntry {
                                slot: binding,
                                view: Some(view),
                            });
                        }
                        let samplers: Vec<SampEntry<'_>> = sampler_bindings
                            .into_iter()
                            .map(|slot| SampEntry {
                                slot,
                                sampler: Some(sampler),
                            })
                            .collect();
                        let bg = make_ore_bind_group(
                            &mut *ctx,
                            layout0,
                            &ubos,
                            &textures,
                            &samplers,
                            "nux.group0",
                            "Group 0 bind group",
                        )?;
                        if let Some(key) = g0_key {
                            let retained_views: Vec<AnyResourceHandle> =
                                read_views_owned.into_iter().flatten().collect();
                            pending_group0_entry = Some(CachedGroup0Entry {
                                key,
                                bind_group: bg.clone(),
                                _wrapped_views: retained_views,
                                canvas_weaks: read_canvas_weaks,
                                commit_token: entry_token.clone(),
                            });
                        }
                        Some(bg)
                    }
                } else {
                    None
                };

                let group1 = if let Some(ref layout1) = compiled.group1_layout {
                    let inputs_ubo = if ubo_size > 0 {
                        state.inputs_ubo.as_ref()
                    } else {
                        None
                    };
                    let layout1_key = ore_resource_key(layout1);
                    let (active_user_textures, active_tex_count) =
                        collect_hook_group1_user_textures(
                            layout1,
                            &params.interface.textures,
                            params.user_textures,
                        );
                    // On deferred contexts, caching user-texture Group 1 bind groups
                    // requires a frame commit token AND immutable backing content
                    // (matching `scene3d_runner.rs` `CachedBg1Entry`), while UBO-only
                    // Group 1 bind groups require only `can_cache_bg`.
                    let can_cache_group1 = can_cache_bg
                        && (active_tex_count == 0
                            || (params.allow_user_texture_cache
                                && (!is_recording
                                    || active_user_textures
                                        .iter()
                                        .flatten()
                                        .all(|tex| tex.image.has_immutable_content()))));
                    if can_cache_group1 {
                        let mut user_tex_keys = [None; MAX_GROUP1_USER_TEXTURES];
                        for (idx, tex_opt) in active_user_textures.iter().enumerate() {
                            if let Some(tex) = tex_opt {
                                user_tex_keys[idx] = Some(CachedGroup1TextureKey {
                                    binding: tex.binding,
                                    image_identity: tex.image.image_identity(),
                                    deferred_id: tex.image.deferred_image_id(),
                                    deferred_generation: tex.image.deferred_image_generation(),
                                    width: tex.image.width(),
                                    height: tex.image.height(),
                                });
                            }
                        }
                        let g1_key = CachedGroup1Key {
                            layout: layout1_key,
                            inputs_ubo: inputs_ubo.map(ore_resource_key),
                            sampler: sampler_key,
                            fallback_view: fallback_view_key,
                            user_textures: user_tex_keys,
                        };
                        if let Some(cached) = state
                            .cached_group1
                            .iter()
                            .find(|entry| entry.key == g1_key)
                        {
                            Some(cached.bind_group.clone())
                        } else {
                            let mut views = Vec::with_capacity(active_tex_count);
                            let mut retained_images = Vec::with_capacity(active_tex_count);
                            let mut all_wrapped = true;
                            for tex in active_user_textures.iter().flatten() {
                                if let Some(view) = wrap_image_for_sampling(&mut *ctx, tex.image) {
                                    retained_images.push(tex.image.retain_image());
                                    views.push((tex.binding, view));
                                } else {
                                    all_wrapped = false;
                                }
                            }
                            let bg = build_group1_bind_group(
                                &mut *ctx,
                                layout1,
                                inputs_ubo,
                                &views,
                                fallback_view,
                                sampler,
                                "nux.group1",
                                "Group 1 bind group",
                            )?;
                            if all_wrapped {
                                pending_group1_entry = Some(CachedGroup1Entry {
                                    key: g1_key,
                                    bind_group: bg.clone(),
                                    _wrapped_views: views,
                                    _retained_images: retained_images,
                                    commit_token: entry_token.clone(),
                                });
                            } else {
                                // Drop any superseded Group 1 entry retaining stale user
                                // images for this layout while leaving the fallback uncached
                                // so subsequent frames retry wrapping the replacement image.
                                state.cached_group1.retain(|e| {
                                    e.key.layout != layout1_key || e._retained_images.is_empty()
                                });
                            }
                            Some(bg)
                        }
                    } else {
                        // Live video, mutable deferred texture, or sessionless deferred
                        // recorder: never cache Group 1 bind groups or pin stale images,
                        // while reusing wrapped views across passes within this single
                        // `execute_pass` invocation.
                        state.cached_group1.retain(|e| {
                            e.key.layout != layout1_key || e._retained_images.is_empty()
                        });
                        let mut views = Vec::with_capacity(active_tex_count);
                        for tex in active_user_textures.iter().flatten() {
                            let existing = frame_uncached_user_views
                                [..frame_uncached_user_view_count]
                                .iter()
                                .find(|(b, _)| *b == tex.binding)
                                .map(|(_, v)| v.clone());
                            let wrapped = if let Some(hit) = existing {
                                hit
                            } else {
                                let w = wrap_image_for_sampling(&mut *ctx, tex.image);
                                if frame_uncached_user_view_count < MAX_GROUP1_USER_TEXTURES {
                                    frame_uncached_user_views[frame_uncached_user_view_count] =
                                        (tex.binding, w.clone());
                                    frame_uncached_user_view_count += 1;
                                }
                                w
                            };
                            if let Some(view) = wrapped {
                                views.push((tex.binding, view));
                            }
                        }
                        Some(build_group1_bind_group(
                            &mut *ctx,
                            layout1,
                            inputs_ubo,
                            &views,
                            fallback_view,
                            sampler,
                            "nux.group1",
                            "Group 1 bind group",
                        )?)
                    }
                } else {
                    None
                };

                (group0, group1)
            };

            let target_info: Option<(&AnyResourceHandle, u32, u32)> = if step.is_final {
                transient_front
                    .as_ref()
                    .map(|t| (&t.view, t.width, t.height))
                    .or_else(|| state.front.as_ref().map(|t| (&t.view, t.width, t.height)))
            } else {
                step.name.and_then(|name| {
                    transient_named_targets
                        .get(name)
                        .map(|t| (&t.view, t.width, t.height))
                        .or_else(|| {
                            state
                                .named_pass_targets
                                .get(name)
                                .map(|t| (&t.view, t.width, t.height))
                        })
                })
            };
            let Some((color_target_view, color_target_w, color_target_h)) = target_info else {
                return Ok(None);
            };
            let depth_view = if step.depth {
                if step.is_final {
                    state.depth.as_ref().map(|d| &d.view)
                } else {
                    step.name
                        .and_then(|name| state.named_pass_depths.get(name))
                        .map(|d| &d.view)
                }
            } else {
                None
            };

            let mut pass_desc = RenderPassDesc {
                colorCount: 1,
                depthStencil: hook_render_pass_depth_attachment(depth_view),
                label: Some(step.name.unwrap_or(HOOK_LABEL)),
                ..RenderPassDesc::default()
            };
            pass_desc.colorAttachments[0] = ColorAttachment {
                view: Some(color_target_view),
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
                let is_sub_viewport =
                    step.width < color_target_w || step.height < color_target_h;
                let mut skip_draw = false;
                if is_sub_viewport {
                    pass.setViewport(0.0, 0.0, step.width as f32, step.height as f32, 0.0, 1.0);
                }
                if step.is_final
                    && params.interface.passes.is_empty()
                    && let Some([sx, sy, sw, sh]) = params.scissor_rect
                {
                    let x0 = sx.min(step.width);
                    let y0 = sy.min(step.height);
                    let x1 = sx.saturating_add(sw).min(step.width);
                    let y1 = sy.saturating_add(sh).min(step.height);
                    if x1 <= x0 || y1 <= y0 {
                        skip_draw = true;
                    } else {
                        pass.setScissorRect(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0));
                    }
                } else if is_sub_viewport {
                    pass.setScissorRect(0, 0, step.width, step.height);
                }

                if !skip_draw {
                    pass.setPipeline(Some(&compiled.pipeline));
                    if let Some(ref bg0) = group0 {
                        pass.setBindGroup(0, Some(bg0), None, 0);
                    }
                    if let Some(ref bg1) = group1 {
                        pass.setBindGroup(1, Some(bg1), None, 0);
                    }
                    match step.geometry {
                        ShaderHookDrawGeometry::Quad => {
                            pass.draw(3, 1, 0, 0);
                        }
                        ShaderHookDrawGeometry::Grid { .. } => {
                            if let Some(ref mesh) = state.grid_mesh {
                                pass.setVertexBuffer(0, Some(&mesh.vertex_buffer), 0);
                                pass.setIndexBuffer(
                                    Some(&mesh.index_buffer),
                                    IndexFormat::uint32,
                                    0,
                                );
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
                }
                pass.finish();
                if !skip_draw {
                    let has_cached_canvases = {
                        let mut g0_cache = state.group0_cache.borrow_mut();
                        for (canvas, view) in newly_wrapped_canvases {
                            insert_cached_canvas_view(
                                &mut g0_cache.cached_canvas_views,
                                MAX_CACHED_HOOK_CANVAS_VIEWS,
                                &canvas,
                                view,
                                entry_token.clone(),
                            );
                        }
                        if let Some(entry) = pending_group0_entry {
                            upsert_cached_group0(
                                &mut g0_cache.cached_group0,
                                MAX_CACHED_GROUP0_ENTRIES,
                                entry,
                            );
                        }
                        !g0_cache.cached_canvas_views.is_empty()
                            || g0_cache
                                .cached_group0
                                .iter()
                                .any(|e| !e.canvas_weaks.is_empty())
                    };
                    if has_cached_canvases {
                        state.ensure_sweeper_registered(&ore);
                    }
                    if let Some(entry) = pending_group1_entry {
                        upsert_cached_group1(
                            &mut state.cached_group1,
                            max_group1_entries,
                            entry,
                        );
                    }
                }
            }
        }

        // Swap ping-pong buffers after all passes finish so next frame samples
        // this frame's outputs via `nux_prev` and per-pass `<pass>.prev`.
        let rendered_canvas = transient_front
            .as_ref()
            .map(|t| t.canvas.clone())
            .or_else(|| state.front.as_ref().map(|t| t.canvas.clone()));
        if uses_final_feedback {
            std::mem::swap(&mut state.front, &mut state.prev);
            state.prev_valid = true;
            state.last_rendered_in_prev = true;
        } else {
            state.last_rendered_in_prev = false;
        }
        for &pass_name in &active_feedback_intermediates {
            if let (Some(front_target), Some(prev_target)) = (
                state.named_pass_targets.get_mut(pass_name),
                state.named_pass_prev_targets.get_mut(pass_name),
            ) {
                std::mem::swap(front_target, prev_target);
                state.named_pass_prev_valid.insert(pass_name.to_owned());
            }
        }
        drop(transient_named_targets);
        drop(transient_front);

        factory.scrub_state_after_ore();
        Ok(rendered_canvas.map(|canvas| ShaderHookPassOutput {
            canvas,
            active_width: final_w,
            active_height: final_h,
        }))
    }

    /// Executes a batch of leading root-level single-pass `Surface` `Quad`
    /// `<shader>` draws directly into `ore.targetView()` inside ONE merged ORE
    /// render pass (`LoadOp::clear` to premultiplied `clear_color`, premultiplied
    /// `SrcOver` alpha blending in tile memory), completely eliminating offscreen
    /// full-screen `RenderCanvas` allocations, DRAM write/read round-trips, and
    /// full-screen Rive atomic/PLS compositing draws.
    ///
    /// Returns `Ok(true)` when the batch rendered directly into `targetView()`
    /// (caller must skip offscreen compositing for every draw in the batch), or
    /// `Ok(false)` when `targetView()` is unavailable or mismatched so the caller
    /// can cleanly fall back to the standard offscreen path.
    pub fn execute_direct_surface_batch<'a, 'p>(
        &mut self,
        factory: &mut dyn Factory,
        draws: &mut [(&mut ShaderHookSurfaceState, DirectSurfaceBatchDraw<'a>)],
        expected_target_size: (u32, u32),
        clear_color: crate::ColorInt,
        mut output_pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) -> Result<bool, String> {
        if draws.is_empty() || expected_target_size.0 == 0 || expected_target_size.1 == 0 {
            return Ok(false);
        }
        let Some(ore) = factory.ore() else {
            return Ok(false);
        };
        self.ensure_ore(&ore);
        if let Some(pool) = output_pool.as_deref_mut() {
            pool.sync_render_domain(factory);
        }
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        maybe_sweep_dead_canvas_bind_groups_for_frame(
            &ore,
            current_token.as_ref(),
            factory.render_frame_id(),
        );
        let Some(target_view) = ore.borrow_mut().targetView() else {
            return Ok(false);
        };
        let Some((target_w, target_h, target_format, sample_count)) =
            target_view.textureViewBase().and_then(|tv| {
                let tex = tv.texture();
                let fmt = tex.format()?;
                let samples = tex.sampleCount().unwrap_or(1);
                Some((tv.width(), tv.height(), fmt, samples))
            })
        else {
            return Ok(false);
        };
        if (target_w, target_h) != expected_target_size || sample_count != 1 {
            return Ok(false);
        }

        let (profile, is_recording) = {
            let ctx = ore.borrow();
            (profile_for_target(ctx.shaderTarget()), ctx.isRecording())
        };
        let can_cache_bg = can_cache_deferred_bg(is_recording, current_token.as_ref());
        let effective_token = if is_recording {
            current_token.as_ref()
        } else {
            None
        };
        let entry_token = effective_token.cloned();

        // Resolve shared linear sampler & 1x1 fallback texture once for the batch.
        if self
            .linear_sampler
            .as_ref()
            .is_some_and(|(_, tok)| !deferred_token_live(tok.as_ref(), current_token.as_ref()))
        {
            self.linear_sampler = None;
        }
        if self
            .fallback_tex
            .as_ref()
            .is_some_and(|(_, tok)| !deferred_token_live(tok.as_ref(), current_token.as_ref()))
        {
            self.fallback_tex = None;
        }
        if self.linear_sampler.is_none() || self.fallback_tex.is_none() {
            let shared = ore
                .borrow()
                .contextBase()
                .sharedCache::<SharedShaderHookCache>();
            let pruned = shared.borrow_mut().prune_abandoned(current_token.as_ref());
            if pruned {
                ore.borrow().clearInternedBindGroupLayouts();
            }
            if self.linear_sampler.is_none()
                && let Some((s, tok)) = shared.borrow().linear_sampler.clone()
                && deferred_token_live(tok.as_ref(), current_token.as_ref())
            {
                self.linear_sampler = Some((s, tok));
            }
            if self.fallback_tex.is_none()
                && let Some((ft, tok)) = shared.borrow().fallback_tex.clone()
                && deferred_token_live(tok.as_ref(), current_token.as_ref())
            {
                self.fallback_tex = Some((ft, tok));
            }
            if self.linear_sampler.is_none() {
                let s = {
                    let mut ctx = ore.borrow_mut();
                    ctx.clearLastError();
                    ctx.makeSampler(&SamplerDesc {
                        minFilter: Filter::linear,
                        magFilter: Filter::linear,
                        wrapU: WrapMode::clampToEdge,
                        wrapV: WrapMode::clampToEdge,
                        maxLod: 0.0,
                        ..SamplerDesc::default()
                    })
                    .ok_or_else(|| format!("shader hook sampler failed: {}", ctx.lastError()))?
                };
                shared.borrow_mut().linear_sampler = Some((s.clone(), current_token.clone()));
                self.linear_sampler = Some((s, current_token.clone()));
            }
            if self.fallback_tex.is_none() {
                let ft = {
                    let mut ctx = ore.borrow_mut();
                    crate::model3d_runner::make_solid_1x1_texture(
                        &mut *ctx,
                        [0, 0, 0, 0],
                        "nux.fallback.transparent",
                    )?
                };
                shared.borrow_mut().fallback_tex = Some((ft.clone(), current_token.clone()));
                self.fallback_tex = Some((ft, current_token.clone()));
            }
        }

        // Phase 1: Compile/fetch pipelines, upload UBOs, and build bind groups for
        // EVERY draw BEFORE opening the single ORE render pass.
        struct PreparedDirectDraw {
            pipeline: Rc<CompiledHookPipeline>,
            group0: Option<AnyResourceHandle>,
            group1: Option<AnyResourceHandle>,
            pending_group0: Option<CachedGroup0Entry>,
            pending_group1: Option<CachedGroup1Entry>,
            viewport: [f32; 4],
            scissor: [u32; 4],
            skip_draw: bool,
        }

        let mut prepared = Vec::with_capacity(draws.len());
        let mut any_visible = false;
        for (state, draw) in draws.iter_mut() {
            if state.last_asset_id != Some(draw.asset_id) {
                state.invalidate_feedback_history();
                state.clear_bind_group_caches();
                state.last_asset_id = Some(draw.asset_id);
            }
            // Recycle any previously retained offscreen targets when transitioning
            // into the direct-to-screen path so VRAM is returned promptly.
            if state.front.is_some() || state.prev.is_some() {
                if let Some(pool) = output_pool.as_deref_mut() {
                    state.release_targets_into_pool(pool);
                } else {
                    state.release_targets();
                }
            }
            let same_surface_ore = state
                .ore
                .as_ref()
                .is_some_and(|w| weak_ore_matches(w, &ore))
                && state.ore_format == Some(target_format);
            if !same_surface_ore {
                state.clear_gpu_resources();
                state.ore = Some(stable_ore_weak(&ore));
                state.ore_format = Some(target_format);
                state.bg_sweeper_registry = None;
            } else if is_recording
                && state
                    .resources_commit_token
                    .as_ref()
                    .is_some_and(|tok| !deferred_token_live(Some(tok), effective_token))
            {
                state.clear_gpu_resources();
            }

            let key = HookPipelineKey {
                asset_id: draw.asset_id,
                format: target_format as u8,
                geom_tag: 0u8,
                depth: false,
                vs_entry: "vs_main".to_owned(),
                fs_entry: "fs_main".to_owned(),
            };
            let compiled = if let Some(hit) = self.get_pipeline(&key, current_token.as_ref()) {
                hit
            } else {
                let artifact_id = shared_artifact_identity(
                    draw.artifact_bytes,
                    draw.provenance.as_ref(),
                    profile,
                );
                self.resolve_or_compile_pipeline(
                    &ore,
                    current_token.as_ref(),
                    key,
                    artifact_id,
                    draw.asset_id,
                    draw.artifact_bytes,
                    draw.provenance.clone(),
                    profile,
                    target_format,
                    ShaderHookDrawGeometry::Quad,
                    false,
                    None,
                    false,
                    "fs_main",
                    false,
                )?
            };

            let ubo_size = draw.interface.ubo_size;
            let mut allocated_surface_resource = false;
            {
                let mut ctx = ore.borrow_mut();
                let frame_bytes = draw.frame.to_le_bytes();
                if ensure_fixed_uniform_buffer(
                    &mut *ctx,
                    &mut state.frame_ubo,
                    &frame_bytes,
                    "nux.frame",
                    "NuxFrame UBO",
                )? {
                    allocated_surface_resource = true;
                }
                if ubo_size > 0 {
                    let upload = if draw.inputs_ubo.len() == ubo_size as usize {
                        draw.inputs_ubo.to_vec()
                    } else {
                        let mut padded = vec![0u8; ubo_size as usize];
                        let copy_len = draw.inputs_ubo.len().min(ubo_size as usize);
                        if let (Some(dst), Some(src)) =
                            (padded.get_mut(..copy_len), draw.inputs_ubo.get(..copy_len))
                        {
                            dst.copy_from_slice(src);
                        }
                        padded
                    };
                    if state.inputs_ubo.is_none() || state.inputs_ubo_size != ubo_size {
                        state.cached_group1.clear();
                        let buf = make_ore_buffer(
                            &mut *ctx,
                            BufferUsage::uniform,
                            &upload,
                            false,
                            "nux.inputs",
                            "Inputs UBO",
                        )?;
                        state.inputs_ubo = Some(buf);
                        state.inputs_ubo_size = ubo_size;
                        allocated_surface_resource = true;
                    } else if let Some(buf) = &state.inputs_ubo {
                        let _ = buf.update(&upload, ubo_size, 0);
                    }
                }
            }
            if allocated_surface_resource && is_recording {
                state.resources_commit_token = current_token.clone();
            }

            let Some((sampler, _)) = self.linear_sampler.as_ref() else {
                return Err("missing linear sampler".to_owned());
            };
            let Some(((_, fallback_view), _)) = self.fallback_tex.as_ref() else {
                return Err("missing fallback texture".to_owned());
            };
            let sampler_key = ore_resource_key(sampler);
            let fallback_view_key = ore_resource_key(fallback_view);

            if !can_cache_bg {
                state.clear_bind_group_caches();
            } else {
                state.group0_cache.borrow_mut().cached_group0.retain(|entry| {
                    entry.key.sampler == sampler_key
                        && deferred_token_live(entry.commit_token.as_ref(), effective_token)
                        && entry.canvas_weaks.iter().all(|w| w.strong_count() > 0)
                });
                state.cached_group1.retain(|entry| {
                    entry.key.sampler == sampler_key
                        && entry.key.fallback_view == fallback_view_key
                        && deferred_token_live(entry.commit_token.as_ref(), effective_token)
                });
            }

            let mut pending_group0: Option<CachedGroup0Entry> = None;
            let mut pending_group1: Option<CachedGroup1Entry> = None;
            let (group0, group1) = {
                let mut ctx = ore.borrow_mut();

                let group0 = if let Some(ref layout0) = compiled.group0_layout {
                    let mut has_frame_ubo = false;
                    let mut tex_bindings: Vec<u32> = Vec::new();
                    let mut sampler_bindings: Vec<u32> = Vec::new();
                    if let Some(base) = layout0.bindGroupLayoutBase() {
                        for entry in base.entries() {
                            match (entry.binding, entry.kind) {
                                (0, BindingKind::uniformBuffer) => has_frame_ubo = true,
                                (_, BindingKind::sampledTexture) => tex_bindings.push(entry.binding),
                                (_, BindingKind::sampler) => sampler_bindings.push(entry.binding),
                                _ => {}
                            }
                        }
                    }
                    crate::compact_sort::sort_unstable(&mut tex_bindings);
                    let mut g0_cache = state.group0_cache.borrow_mut();
                    let g0_key = (can_cache_bg
                        && tex_bindings.len() <= crate::nxif::MAX_NXIF_PASS_READS)
                        .then(|| {
                            let mut key_bindings = [0u32; crate::nxif::MAX_NXIF_PASS_READS];
                            let mut key_views =
                                [None; crate::nxif::MAX_NXIF_PASS_READS];
                            for (i, &b) in tex_bindings.iter().enumerate() {
                                if let (Some(kb), Some(kv)) =
                                    (key_bindings.get_mut(i), key_views.get_mut(i))
                                {
                                    *kb = b;
                                    *kv = Some(fallback_view_key);
                                }
                            }
                            CachedGroup0Key {
                                layout: ore_resource_key(layout0),
                                frame_ubo: has_frame_ubo
                                    .then(|| state.frame_ubo.as_ref().map(ore_resource_key))
                                    .flatten(),
                                paint_meta_ubo: None,
                                sampler: sampler_key,
                                read_count: tex_bindings.len() as u8,
                                read_bindings: key_bindings,
                                read_views: key_views,
                            }
                        });
                    if let Some(key) = g0_key
                        && let Some(pos) = g0_cache.cached_group0.iter().position(|e| e.key == key)
                    {
                        if pos != 0
                            && let Some(slice) = g0_cache.cached_group0.get_mut(..=pos)
                        {
                            slice.rotate_right(1);
                        }
                        g0_cache.cached_group0.first().map(|e| e.bind_group.clone())
                    } else {
                        drop(g0_cache);
                        let mut ubos = Vec::new();
                        if has_frame_ubo
                            && let Some(ref frame_buf) = state.frame_ubo
                        {
                            ubos.push(UBOEntry {
                                slot: 0,
                                buffer: Some(frame_buf),
                                offset: 0,
                                size: 0,
                            });
                        }
                        let textures: Vec<TexEntry<'_>> = tex_bindings
                            .into_iter()
                            .map(|slot| TexEntry {
                                slot,
                                view: Some(fallback_view),
                            })
                            .collect();
                        let samplers: Vec<SampEntry<'_>> = sampler_bindings
                            .into_iter()
                            .map(|slot| SampEntry {
                                slot,
                                sampler: Some(sampler),
                            })
                            .collect();
                        let bg = make_ore_bind_group(
                            &mut *ctx,
                            layout0,
                            &ubos,
                            &textures,
                            &samplers,
                            "nux.group0",
                            "Group 0 bind group",
                        )?;
                        if let Some(key) = g0_key {
                            pending_group0 = Some(CachedGroup0Entry {
                                key,
                                bind_group: bg.clone(),
                                _wrapped_views: Vec::new(),
                                canvas_weaks: Vec::new(),
                                commit_token: entry_token.clone(),
                            });
                        }
                        Some(bg)
                    }
                } else {
                    None
                };

                let group1 = if let Some(ref layout1) = compiled.group1_layout {
                    let inputs_ubo = if ubo_size > 0 {
                        state.inputs_ubo.as_ref()
                    } else {
                        None
                    };
                    let layout1_key = ore_resource_key(layout1);
                    let (active_user_textures, active_tex_count) =
                        collect_hook_group1_user_textures(
                            layout1,
                            &draw.interface.textures,
                            draw.user_textures,
                        );
                    let can_cache_group1 = can_cache_bg
                        && (active_tex_count == 0
                            || (draw.allow_user_texture_cache
                                && (!is_recording
                                    || active_user_textures
                                        .iter()
                                        .flatten()
                                        .all(|tex| tex.image.has_immutable_content()))));
                    if can_cache_group1 {
                        let mut user_tex_keys = [None; MAX_GROUP1_USER_TEXTURES];
                        for (idx, tex_opt) in active_user_textures.iter().enumerate() {
                            if let (Some(tex), Some(slot)) = (tex_opt, user_tex_keys.get_mut(idx)) {
                                *slot = Some(CachedGroup1TextureKey {
                                    binding: tex.binding,
                                    image_identity: tex.image.image_identity(),
                                    deferred_id: tex.image.deferred_image_id(),
                                    deferred_generation: tex.image.deferred_image_generation(),
                                    width: tex.image.width(),
                                    height: tex.image.height(),
                                });
                            }
                        }
                        let g1_key = CachedGroup1Key {
                            layout: layout1_key,
                            inputs_ubo: inputs_ubo.map(ore_resource_key),
                            sampler: sampler_key,
                            fallback_view: fallback_view_key,
                            user_textures: user_tex_keys,
                        };
                        if let Some(cached) = state
                            .cached_group1
                            .iter()
                            .find(|entry| entry.key == g1_key)
                        {
                            Some(cached.bind_group.clone())
                        } else {
                            let mut views = Vec::with_capacity(active_tex_count);
                            let mut retained_images = Vec::with_capacity(active_tex_count);
                            let mut all_wrapped = true;
                            for tex in active_user_textures.iter().flatten() {
                                if let Some(view) = wrap_image_for_sampling(&mut *ctx, tex.image) {
                                    retained_images.push(tex.image.retain_image());
                                    views.push((tex.binding, view));
                                } else {
                                    all_wrapped = false;
                                }
                            }
                            let bg = build_group1_bind_group(
                                &mut *ctx,
                                layout1,
                                inputs_ubo,
                                &views,
                                fallback_view,
                                sampler,
                                "nux.group1",
                                "Group 1 bind group",
                            )?;
                            if all_wrapped {
                                pending_group1 = Some(CachedGroup1Entry {
                                    key: g1_key,
                                    bind_group: bg.clone(),
                                    _wrapped_views: views,
                                    _retained_images: retained_images,
                                    commit_token: entry_token.clone(),
                                });
                            } else {
                                state.cached_group1.retain(|e| {
                                    e.key.layout != layout1_key || e._retained_images.is_empty()
                                });
                            }
                            Some(bg)
                        }
                    } else {
                        state.cached_group1.retain(|e| {
                            e.key.layout != layout1_key || e._retained_images.is_empty()
                        });
                        let mut views = Vec::with_capacity(active_tex_count);
                        for tex in active_user_textures.iter().flatten() {
                            if let Some(view) = wrap_image_for_sampling(&mut *ctx, tex.image) {
                                views.push((tex.binding, view));
                            }
                        }
                        let bg = build_group1_bind_group(
                            &mut *ctx,
                            layout1,
                            inputs_ubo,
                            &views,
                            fallback_view,
                            sampler,
                            "nux.group1",
                            "Group 1 bind group",
                        )?;
                        Some(bg)
                    }
                } else {
                    None
                };
                (group0, group1)
            };

            let [sx, sy, sw, sh] = draw.scissor;
            let x0 = sx.min(target_w);
            let y0 = sy.min(target_h);
            let x1 = sx.saturating_add(sw).min(target_w);
            let y1 = sy.saturating_add(sh).min(target_h);
            let skip_draw =
                x1 <= x0 || y1 <= y0 || draw.viewport[2] <= 0.0 || draw.viewport[3] <= 0.0;
            if !skip_draw {
                any_visible = true;
            }
            prepared.push(PreparedDirectDraw {
                pipeline: compiled,
                group0,
                group1,
                pending_group0,
                pending_group1,
                viewport: draw.viewport,
                scissor: [x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)],
                skip_draw,
            });
        }

        if !any_visible {
            return Ok(true);
        }

        // Phase 2: Open ONE merged ORE render pass on `targetView()` and draw
        // every prepared shader directly in tile memory with premultiplied SrcOver.
        // If prior passes in this frame (e.g. a scripted `GPUTarget:beginRenderPass()`)
        // already rendered into `targetView()`, preserve those pixels with
        // `LoadOp::load` instead of clearing them.
        let target_already_drawn = ore.borrow().targetDrawn();
        let ca = f32::from(((clear_color >> 24) & 0xFF) as u8) / 255.0;
        let cr = (f32::from(((clear_color >> 16) & 0xFF) as u8) / 255.0) * ca;
        let cg = (f32::from(((clear_color >> 8) & 0xFF) as u8) / 255.0) * ca;
        let cb = (f32::from((clear_color & 0xFF) as u8) / 255.0) * ca;
        let mut pass_desc = RenderPassDesc {
            colorCount: 1,
            label: Some("nuxie.shader.direct_screen"),
            ..RenderPassDesc::default()
        };
        pass_desc.colorAttachments[0] = ColorAttachment {
            view: Some(&target_view),
            resolveTarget: None,
            loadOp: if target_already_drawn {
                LoadOp::load
            } else {
                LoadOp::clear
            },
            storeOp: StoreOp::store,
            clearColor: ClearColor {
                r: cr,
                g: cg,
                b: cb,
                a: ca,
            },
        };
        let Some(mut pass) = beginRecordedRenderPass(ore.clone(), &pass_desc) else {
            return Ok(false);
        };
        for item in &prepared {
            if item.skip_draw {
                continue;
            }
            let [vx, vy, vw, vh] = item.viewport;
            let [sx, sy, sw, sh] = item.scissor;
            pass.setViewport(vx, vy, vw, vh, 0.0, 1.0);
            pass.setScissorRect(sx, sy, sw, sh);
            pass.setPipeline(Some(&item.pipeline.pipeline));
            if let Some(ref bg0) = item.group0 {
                pass.setBindGroup(0, Some(bg0), None, 0);
            }
            if let Some(ref bg1) = item.group1 {
                pass.setBindGroup(1, Some(bg1), None, 0);
            }
            pass.draw(3, 1, 0, 0);
        }
        pass.finish();

        // Phase 3: Commit cached bind groups only after the pass finished cleanly.
        for ((state, _), item) in draws.iter_mut().zip(prepared.into_iter()) {
            if item.skip_draw {
                continue;
            }
            if let Some(entry) = item.pending_group0 {
                let mut g0_cache = state.group0_cache.borrow_mut();
                if let Some(existing) = g0_cache
                    .cached_group0
                    .iter_mut()
                    .find(|e| e.key == entry.key)
                {
                    *existing = entry;
                } else {
                    if g0_cache.cached_group0.len() >= MAX_CACHED_GROUP0_ENTRIES {
                        let _ = g0_cache.cached_group0.pop();
                    }
                    g0_cache.cached_group0.insert(0, entry);
                }
            }
            if let Some(entry) = item.pending_group1 {
                upsert_cached_group1(&mut state.cached_group1, 1, entry);
            }
        }
        factory.scrub_state_after_ore();
        Ok(true)
    }
}

/// Rounds a dynamic GPU buffer allocation up to a bucketed capacity so
/// fluctuating per-frame sizes (dynamic instance streams, deformed VBs,
/// material UBOs) do not reallocate `MTLBuffer` / `WGPUBuffer` / `VkBuffer`
/// backings on every incremental growth.
///
/// - `<= 256` bytes -> `256` bytes
/// - `257 ..= 1 MiB` -> next power of two
/// - `> 1 MiB` -> rounded up to `256 KiB` increments
///
/// Always clamped to `[byte_len, max_capacity.max(byte_len)]` so callers
/// operating near an aggregate GPU memory ceiling never exceed their budget.
#[inline]
pub(crate) fn bucketed_buffer_capacity(byte_len: u32, max_capacity: u32) -> u32 {
    if byte_len == 0 {
        return 0;
    }
    const MIN_BUCKET_BYTES: u32 = 256;
    const MAX_POW2_BUCKET_BYTES: u32 = 1024 * 1024;
    const LARGE_STEP_BYTES: u32 = 256 * 1024;
    let bucket = if byte_len <= MIN_BUCKET_BYTES {
        MIN_BUCKET_BYTES
    } else if byte_len <= MAX_POW2_BUCKET_BYTES {
        byte_len.checked_next_power_of_two().unwrap_or(byte_len)
    } else {
        align_up_u32(byte_len, LARGE_STEP_BYTES)
    };
    bucket.min(max_capacity.max(byte_len))
}

pub(crate) fn make_ore_buffer(
    ctx: &mut dyn ContextApi,
    usage: BufferUsage,
    data: &[u8],
    immutable: bool,
    label: &str,
    err_ctx: &str,
) -> Result<AnyResourceHandle, String> {
    ctx.clearLastError();
    ctx.makeBuffer(&BufferDesc {
        usage,
        size: data.len() as u32,
        data: Some(data),
        immutable,
        label: Some(label),
    })
    .ok_or_else(|| format!("{err_ctx} failed: {}", ctx.lastError()))
}

pub(crate) fn make_ore_buffer_with_capacity(
    ctx: &mut dyn ContextApi,
    usage: BufferUsage,
    capacity: u32,
    data: &[u8],
    immutable: bool,
    label: &str,
    err_ctx: &str,
) -> Result<AnyResourceHandle, String> {
    let byte_len = data.len() as u32;
    let size = capacity.max(byte_len);
    if size == byte_len {
        return make_ore_buffer(ctx, usage, data, immutable, label, err_ctx);
    }
    ctx.clearLastError();
    let buf = ctx
        .makeBuffer(&BufferDesc {
            usage,
            size,
            data: None,
            immutable,
            label: Some(label),
        })
        .ok_or_else(|| format!("{err_ctx} failed: {}", ctx.lastError()))?;
    if !data.is_empty() {
        buf.update(data, byte_len, 0)
            .map_err(|e| format!("{err_ctx} initial upload failed: {e:?}"))?;
    }
    Ok(buf)
}

fn ensure_fixed_uniform_buffer(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<AnyResourceHandle>,
    data: &[u8],
    label: &str,
    err_ctx: &str,
) -> Result<bool, String> {
    if let Some(buf) = slot {
        let _ = buf.update(data, data.len() as u32, 0);
        Ok(false)
    } else {
        *slot = Some(make_ore_buffer(
            ctx,
            BufferUsage::uniform,
            data,
            false,
            label,
            err_ctx,
        )?);
        Ok(true)
    }
}

pub(crate) fn ensure_sized_ore_buffer(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<(AnyResourceHandle, u32)>,
    usage: BufferUsage,
    data: &[u8],
    drop_first: bool,
    label: &str,
    err_ctx: &str,
) -> Result<(), String> {
    ensure_sized_ore_buffer_with_max_capacity(
        ctx,
        slot,
        usage,
        data,
        u32::MAX,
        drop_first,
        label,
        err_ctx,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn ensure_sized_ore_buffer_with_max_capacity(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<(AnyResourceHandle, u32)>,
    usage: BufferUsage,
    data: &[u8],
    max_capacity: u32,
    drop_first: bool,
    label: &str,
    err_ctx: &str,
) -> Result<(), String> {
    let byte_len = data.len() as u32;
    if slot.as_ref().is_none_or(|(_, cap)| *cap < byte_len) {
        // Allocate exact size on first creation so steady-size dynamic streams
        // (e.g. skinned mesh vertex buffers) hit Metal's zero-copy full-buffer
        // overwrite fast path (`writeOffset == 0 && writeSize == buffer.size()`).
        // Once a slot actually grows, round capacity up to power-of-2 / 256 KiB
        // buckets so growing/fluctuating streams amortize to O(log N) allocations.
        let is_growth = slot.is_some();
        if drop_first {
            *slot = None;
        }
        let cap = if is_growth {
            bucketed_buffer_capacity(byte_len, max_capacity)
        } else {
            byte_len
        };
        let buf = make_ore_buffer_with_capacity(ctx, usage, cap, data, false, label, err_ctx)?;
        *slot = Some((buf, cap));
    } else if let Some((buf, _)) = slot {
        let _ = buf.update(data, byte_len, 0);
    }
    Ok(())
}

pub(crate) fn ensure_ubo_pool(
    ctx: &mut dyn ContextApi,
    pool: &mut Vec<AnyResourceHandle>,
    needed: usize,
    zero: &[u8],
    label: &str,
    err_ctx: &str,
) -> Result<(), String> {
    while pool.len() < needed {
        pool.push(make_ore_buffer(
            ctx,
            BufferUsage::uniform,
            zero,
            false,
            label,
            err_ctx,
        )?);
    }
    Ok(())
}

pub(crate) fn make_ore_bind_group(
    ctx: &mut dyn ContextApi,
    layout: &AnyResourceHandle,
    ubos: &[UBOEntry<'_>],
    textures: &[TexEntry<'_>],
    samplers: &[SampEntry<'_>],
    label: &str,
    err_ctx: &str,
) -> Result<AnyResourceHandle, String> {
    ctx.clearLastError();
    ctx.makeBindGroup(&BindGroupDesc {
        layout: Some(layout),
        ubos,
        uboCount: ubos.len() as u32,
        textures,
        textureCount: textures.len() as u32,
        samplers,
        samplerCount: samplers.len() as u32,
        label: Some(label),
    })
    .ok_or_else(|| format!("{err_ctx} failed: {}", ctx.lastError()))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_group1_bind_group(
    ctx: &mut dyn ContextApi,
    layout1: &AnyResourceHandle,
    ubo: Option<&AnyResourceHandle>,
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
                    if let Some(buf) = ubo {
                        ubos.push(UBOEntry {
                            slot: 0,
                            buffer: Some(buf),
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
    make_ore_bind_group(ctx, layout1, &ubos, &textures, &samplers, label, err_ctx)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn make_render_target_texture_and_view(
    ctx: &mut dyn ContextApi,
    width: u32,
    height: u32,
    format: TextureFormat,
    sample_count: u32,
    aspect: TextureAspect,
    transient: bool,
    label: &str,
    tex_err: &str,
    view_err: &str,
) -> Result<(AnyResourceHandle, AnyResourceHandle), String> {
    ctx.clearLastError();
    let tex = ctx
        .makeTexture(&TextureDesc {
            width,
            height,
            depthOrArrayLayers: 1,
            format,
            renderTarget: true,
            transient,
            numMipmaps: 1,
            sampleCount: sample_count,
            label: Some(label),
            ..TextureDesc::default()
        })
        .ok_or_else(|| format!("{tex_err} failed: {}", ctx.lastError()))?;
    ctx.clearLastError();
    let view = ctx
        .makeTextureView(&TextureViewDesc {
            texture: Some(&tex),
            dimension: TextureViewDimension::texture2D,
            aspect,
            baseMipLevel: 0,
            mipCount: 1,
            baseLayer: 0,
            layerCount: 1,
        })
        .ok_or_else(|| format!("{view_err} failed: {}", ctx.lastError()))?;
    Ok((tex, view))
}

#[allow(clippy::too_many_arguments)]
fn ensure_named_pass_target_with_pool<'p>(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    map: &mut CompactStringHashMap<RetainedTarget>,
    pass_name: &str,
    width: u32,
    height: u32,
    pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    allow_reuse_while_in_flight: bool,
) -> Result<bool, String> {
    let mut existing = map.remove(pass_name);
    let reallocated = ensure_retained_target_with_policy_and_budget_and_pool_ex(
        factory,
        ore,
        &mut existing,
        width,
        height,
        None,
        MAX_SHADER_AGGREGATE_TARGET_BYTES,
        pool,
        allow_reuse_while_in_flight,
    )?;
    if let Some(target) = existing {
        map.insert(pass_name.to_owned(), target);
    }
    Ok(reallocated)
}

pub(crate) fn wrap_canvas_for_sampling(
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

fn collect_hook_group1_user_textures<'a>(
    layout1: &AnyResourceHandle,
    interface_textures: &[crate::TextureSlot],
    user_textures: &'a [ShaderHookTextureBinding<'a>],
) -> (
    [Option<&'a ShaderHookTextureBinding<'a>>; MAX_GROUP1_USER_TEXTURES],
    usize,
) {
    let mut active = [None; MAX_GROUP1_USER_TEXTURES];
    if interface_textures.is_empty() || user_textures.is_empty() {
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
            if !interface_textures
                .iter()
                .any(|slot| slot.group == 1 && slot.binding == b)
            {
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

fn upsert_cached_group0(
    entries: &mut Vec<CachedGroup0Entry>,
    max_entries: usize,
    entry: CachedGroup0Entry,
) {
    if let Some(pos) = entries.iter().position(|e| e.key == entry.key) {
        entries.remove(pos);
    }
    let cap = max_entries.max(1);
    while entries.len() >= cap {
        entries.pop();
    }
    entries.insert(0, entry);
}

fn upsert_cached_group1(
    entries: &mut Vec<CachedGroup1Entry>,
    max_entries: usize,
    entry: CachedGroup1Entry,
) {
    if let Some(existing) = entries
        .iter_mut()
        .find(|e| e.key.layout == entry.key.layout)
    {
        *existing = entry;
        return;
    }
    let cap = max_entries.max(1);
    while entries.len() >= cap {
        entries.remove(0);
    }
    entries.push(entry);
}

#[inline]
pub(crate) fn align_up_u32(value: u32, align: u32) -> u32 {
    if align <= 1 {
        return value;
    }
    let rem = value.checked_rem(align).unwrap_or(0);
    if rem == 0 {
        value
    } else {
        value.saturating_add(align.saturating_sub(rem))
    }
}

/// Capacity-reuse and shrink-back policy shared by retained shader targets and
/// CSS `FilterRunner` output/scratch targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CapacityReusePolicy {
    /// Minimum requested width and height to enable bucketed capacity reuse.
    pub(crate) min_dim: u32,
    /// Consecutive steady frames before shrinking a dramatically oversized target
    /// (`backing_bytes > 2 * req_bytes` and excess `>= fast_shrink_min_excess_bytes`).
    pub(crate) fast_shrink_frames: u16,
    /// Consecutive steady frames before shrinking any oversized target back to exact size.
    pub(crate) settle_shrink_frames: u16,
    /// Minimum excess backing bytes required to trigger `fast_shrink_frames`.
    pub(crate) fast_shrink_min_excess_bytes: u64,
}

impl CapacityReusePolicy {
    pub(crate) const SHADER_HOOK: Self = Self {
        min_dim: 64,
        fast_shrink_frames: 4,
        settle_shrink_frames: 4,
        fast_shrink_min_excess_bytes: 0,
    };

    pub(crate) const FILTER_TARGET: Self = Self {
        min_dim: 1,
        fast_shrink_frames: 4,
        settle_shrink_frames: 30,
        fast_shrink_min_excess_bytes: 256 * 1024,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BucketedTargetDecision {
    Reuse { new_shrink_streak: u16 },
    Allocate { backing_w: u32, backing_h: u32 },
}

/// Decides whether an existing retained GPU target can be reused via sub-viewport
/// rendering or should allocate a new exact/bucketed backing texture.
///
/// `prev` is `Some((backing_w, backing_h, active_w, active_h, shrink_streak))`.
pub(crate) fn plan_bucketed_target(
    prev: Option<(u32, u32, u32, u32, u16)>,
    width: u32,
    height: u32,
    max_dim: u32,
    max_bytes: u64,
    policy: Option<CapacityReusePolicy>,
) -> BucketedTargetDecision {
    let req_w = width.max(1);
    let req_h = height.max(1);
    let active_policy = policy.filter(|p| req_w >= p.min_dim && req_h >= p.min_dim);

    if let Some((bw, bh, aw, ah, streak)) = prev {
        let exact_match = bw == req_w && bh == req_h;
        if exact_match {
            return BucketedTargetDecision::Reuse {
                new_shrink_streak: 0,
            };
        }
        let backing_bytes = u64::from(bw)
            .saturating_mul(u64::from(bh))
            .saturating_mul(4);
        if let Some(p) = active_policy
            && bw >= req_w
            && bh >= req_h
            && backing_bytes <= max_bytes
        {
            if aw == req_w && ah == req_h {
                let next_streak = streak.saturating_add(1);
                let req_bytes = u64::from(req_w)
                    .saturating_mul(u64::from(req_h))
                    .saturating_mul(4);
                let excess_bytes = backing_bytes.saturating_sub(req_bytes);
                let fast_shrink = backing_bytes > req_bytes.saturating_mul(2)
                    && excess_bytes >= p.fast_shrink_min_excess_bytes;
                let threshold = if fast_shrink {
                    p.fast_shrink_frames
                } else {
                    p.settle_shrink_frames
                };
                if next_streak >= threshold {
                    return BucketedTargetDecision::Allocate {
                        backing_w: req_w,
                        backing_h: req_h,
                    };
                }
                return BucketedTargetDecision::Reuse {
                    new_shrink_streak: next_streak,
                };
            }
            return BucketedTargetDecision::Reuse {
                new_shrink_streak: 0,
            };
        }
    }

    let (backing_w, backing_h) = if let (Some((prev_w, prev_h, _, _, _)), Some(_)) =
        (prev, active_policy)
        && (req_w > prev_w || req_h > prev_h)
    {
        let cap_dim = max_dim.max(1);
        let grow_axis = |req: u32, old: u32| -> u32 {
            if req >= old {
                // Grow both the overflowing axis and any flush axis (`req == old`) so
                // 2D scale/aspect animations whose axes cross integer pixel steps on
                // consecutive frames only reallocate once instead of twice.
                let delta = req.saturating_sub(old);
                let target = if req < 64 {
                    align_up_u32(req.saturating_add(16), 16)
                } else if delta <= 128 {
                    align_up_u32(req.saturating_add(64), 64)
                } else {
                    // Keep 2D large-step growth under the 2x fast-shrink area threshold
                    // (1.25 * 1.25 = 1.5625x) so newly grown targets do not immediately
                    // bounce back to exact size 4 frames later.
                    let grown = req.saturating_mul(5) / 4;
                    align_up_u32(grown.max(req.saturating_add(128)), 64)
                };
                target.clamp(req, cap_dim.max(req))
            } else if old > req.saturating_mul(2) && old.saturating_sub(req) > 128 {
                let target = if req < 64 {
                    align_up_u32(req.saturating_add(16), 16)
                } else {
                    align_up_u32(req.saturating_add(64), 64)
                };
                target.clamp(req, old)
            } else {
                old
            }
        };
        let cw = grow_axis(req_w, prev_w);
        let ch = grow_axis(req_h, prev_h);
        let bytes = u64::from(cw)
            .saturating_mul(u64::from(ch))
            .saturating_mul(4);
        if bytes <= max_bytes {
            (cw, ch)
        } else {
            (req_w, req_h)
        }
    } else {
        (req_w, req_h)
    };

    BucketedTargetDecision::Allocate {
        backing_w,
        backing_h,
    }
}

/// Ensures `slot` holds a render canvas target of exact dimensions `(width, height)`.
/// Returns `Ok(true)` if a new target was allocated (resized or first creation).
pub(crate) fn ensure_retained_target(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    slot: &mut Option<RetainedTarget>,
    width: u32,
    height: u32,
) -> Result<bool, String> {
    ensure_retained_target_with_policy_and_budget(
        factory,
        ore,
        slot,
        width,
        height,
        None,
        MAX_SHADER_AGGREGATE_TARGET_BYTES,
    )
}

/// Ensures `slot` holds a render canvas target covering `(width, height)` under
/// an optional [`CapacityReusePolicy`] and explicit `max_bytes` backing cap.
///
/// When `policy` is `Some` and `(width, height) >= (policy.min_dim, policy.min_dim)`:
/// - Initial allocation uses exact `(width, height)` so static targets pay zero padding.
/// - Subsequent frames reuse the existing backing canvas whenever `backing >= requested`
///   and `backing_bytes <= max_bytes`, avoiding per-frame GPU texture reallocation during
///   shrinking or oscillating size animations, and shrink settled oversized backings back
///   to exact `(width, height)`.
/// - When an axis actively grows beyond the current backing capacity, allocates bucketed
///   headroom bounded by host `max_canvas_dim()` and `max_bytes`.
pub(crate) fn ensure_retained_target_with_policy_and_budget(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    slot: &mut Option<RetainedTarget>,
    width: u32,
    height: u32,
    policy: Option<CapacityReusePolicy>,
    max_bytes: u64,
) -> Result<bool, String> {
    ensure_retained_target_with_policy_and_budget_and_pool(
        factory, ore, slot, width, height, policy, max_bytes, None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn ensure_retained_target_with_policy_and_budget_and_pool<'p>(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    slot: &mut Option<RetainedTarget>,
    width: u32,
    height: u32,
    policy: Option<CapacityReusePolicy>,
    max_bytes: u64,
    pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
) -> Result<bool, String> {
    ensure_retained_target_with_policy_and_budget_and_pool_ex(
        factory, ore, slot, width, height, policy, max_bytes, pool, false,
    )
}

#[allow(clippy::too_many_arguments)]
fn ensure_retained_target_with_policy_and_budget_and_pool_ex<'p>(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    slot: &mut Option<RetainedTarget>,
    width: u32,
    height: u32,
    policy: Option<CapacityReusePolicy>,
    max_bytes: u64,
    pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    allow_reuse_while_in_flight: bool,
) -> Result<bool, String> {
    let max_dim = factory
        .canvas_content_host()
        .map_or(4096, |h| h.borrow().max_canvas_dim())
        .max(1);
    let prev = slot
        .as_ref()
        .map(|t| (t.width, t.height, t.active_width, t.active_height, t.shrink_streak));
    let decision = plan_bucketed_target(prev, width, height, max_dim, max_bytes, policy);
    apply_retained_target_decision_with_pool_ex(
        factory,
        ore,
        slot,
        width,
        height,
        decision,
        pool,
        allow_reuse_while_in_flight,
    )
}

/// Applies a previously planned [`BucketedTargetDecision`] to `slot`.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn apply_retained_target_decision(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    slot: &mut Option<RetainedTarget>,
    width: u32,
    height: u32,
    decision: BucketedTargetDecision,
) -> Result<bool, String> {
    apply_retained_target_decision_with_pool(factory, ore, slot, width, height, decision, None)
}

/// Applies a previously planned [`BucketedTargetDecision`] to `slot`, adopting
/// matching idle canvases from `pool` when available and recycling replaced
/// canvases back into `pool` (after dropping their ORE target views).
///
/// Whenever `slot` still has an outstanding in-flight deferred frame lease, a
/// `Reuse` decision is promoted to a fresh allocation/adoption so the caller
/// never overwrites pixels still referenced by an un-replayed screen draw.
pub(crate) fn apply_retained_target_decision_with_pool<'p>(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    slot: &mut Option<RetainedTarget>,
    width: u32,
    height: u32,
    decision: BucketedTargetDecision,
    pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
) -> Result<bool, String> {
    apply_retained_target_decision_with_pool_ex(
        factory, ore, slot, width, height, decision, pool, false,
    )
}

#[allow(clippy::too_many_arguments)]
fn apply_retained_target_decision_with_pool_ex<'p>(
    factory: &mut dyn Factory,
    ore: &OreContextHandle,
    slot: &mut Option<RetainedTarget>,
    width: u32,
    height: u32,
    decision: BucketedTargetDecision,
    mut pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    allow_reuse_while_in_flight: bool,
) -> Result<bool, String> {
    let current_token = factory
        .canvas_content_host()
        .and_then(|h| h.borrow().deferred_frame_commit_token());
    let effective_decision = match decision {
        BucketedTargetDecision::Reuse { .. }
            if !allow_reuse_while_in_flight
                && slot
                    .as_ref()
                    .is_some_and(|t| t.shared_immutable || t.last_deferred_leases.is_in_flight()) =>
        {
            BucketedTargetDecision::Allocate {
                backing_w: width,
                backing_h: height,
            }
        }
        other => other,
    };
    let is_recording = ore.borrow().isRecording();
    match effective_decision {
        BucketedTargetDecision::Reuse { new_shrink_streak } => {
            if let Some(t) = slot.as_mut() {
                t.active_width = width;
                t.active_height = height;
                t.shrink_streak = new_shrink_streak;
                if let Some(tok) = current_token.as_ref() {
                    t.record_deferred_use(tok);
                }
                factory.ensure_canvas_backing(&t.canvas);
                if is_recording
                    && t.view_commit_token
                        .as_ref()
                        .is_some_and(|tok| !deferred_token_live(Some(tok), current_token.as_ref()))
                {
                    let info = canvas_texture_info(&t.canvas);
                    let new_view = unsafe { ore.borrow_mut().wrapCanvasTextureInfo(info) }
                        .ok_or_else(|| "shader hook render canvas could not be wrapped".to_owned())?;
                    t.view = new_view;
                    t.view_commit_token = current_token.clone();
                    return Ok(true);
                }
                return Ok(false);
            }
        }
        BucketedTargetDecision::Allocate {
            backing_w,
            backing_h,
        } => {
            let adopted = pool.as_deref_mut().and_then(|p| {
                let target_bytes = u64::from(backing_w)
                    .saturating_mul(u64::from(backing_h))
                    .saturating_mul(4);
                p.take_retained_canvas(backing_w, backing_h, false, target_bytes)
            });
            let (final_bw, final_bh, canvas) = if let Some((c, cw, ch)) = adopted {
                (cw, ch, c)
            } else {
                let make_canvas = |f: &mut dyn Factory, cw: u32, ch: u32| {
                    if f.deferred_canvas_host().is_some() {
                        f.make_deferred_render_canvas(cw, ch)
                    } else {
                        f.make_render_canvas(cw, ch)
                    }
                };
                let (bw, bh, boxed) = match make_canvas(factory, backing_w, backing_h) {
                    Ok(c) => (backing_w, backing_h, c),
                    Err(_) if backing_w != width || backing_h != height => {
                        let c = make_canvas(factory, width, height)
                            .map_err(|e| format!("shader hook render canvas failed: {e}"))?;
                        (width, height, c)
                    }
                    Err(e) => return Err(format!("shader hook render canvas failed: {e}")),
                };
                (bw, bh, Rc::new(RefCell::new(boxed)))
            };
            let domain = crate::CanvasDomainTag::from_factory(factory);
            factory.ensure_canvas_backing(&canvas);
            let info = canvas_texture_info(&canvas);
            let Some(view) = (unsafe { ore.borrow_mut().wrapCanvasTextureInfo(info) }) else {
                if let Some(p) = pool.as_deref_mut() {
                    p.recycle_retained_canvas(canvas, Some(&domain), DeferredFrameLeases::new());
                }
                return Err("shader hook render canvas could not be wrapped".to_owned());
            };
            if let Some(old) = slot.replace(RetainedTarget {
                canvas,
                view,
                domain,
                view_commit_token: if is_recording {
                    current_token.clone()
                } else {
                    None
                },
                last_deferred_leases: DeferredFrameLeases::from_arc(current_token.as_ref()),
                width: final_bw,
                height: final_bh,
                active_width: width,
                active_height: height,
                shrink_streak: 0,
                shared_immutable: false,
            }) {
                recycle_retained_target(old, pool);
            }
            return Ok(true);
        }
    }
    Err("retained target reuse missed existing slot".to_owned())
}

fn ensure_hook_depth_target(
    ctx: &mut dyn ContextApi,
    slot: &mut Option<RetainedDepthTarget>,
    width: u32,
    height: u32,
) -> Result<bool, String> {
    if slot
        .as_ref()
        .is_some_and(|d| d.width == width && d.height == height)
    {
        return Ok(false);
    }
    let (tex, view) = make_render_target_texture_and_view(
        ctx,
        width,
        height,
        TextureFormat::depth32float,
        1,
        TextureAspect::depthOnly,
        false,
        "nux.shader.depth",
        "shader hook depth texture",
        "shader hook depth view",
    )?;
    *slot = Some(RetainedDepthTarget {
        view,
        _texture: tex,
        width,
        height,
    });
    Ok(true)
}

/// Per-`OreContext` deduplication set recording which `(TextureFormat, msaa_samples)`
/// combinations have already enqueued off-thread built-in Scene3D PBR + shadow
/// shader prewarming on that device at `eviction_gen`.
#[derive(Default)]
struct SharedScene3dBuiltinPrewarmState {
    prewarmed_keys: Vec<(TextureFormat, u32)>,
    shadow_prewarmed: bool,
    eviction_gen: u64,
}

/// Enqueues asynchronous off-thread compilation of the built-in `scene3d_pbr.rstb`
/// and `scene3d_shadow.rstb` shader libraries and their canonical PBR + shadow
/// PSOs once per `(OreContext, TextureFormat, msaa_samples)` on backends that
/// support background shader prewarming (e.g. Apple Metal `ContextMetal`).
///
/// Uses the device's default MSAA sample count (`4` when `maxSamples >= 4`, else `1`).
pub fn prewarm_builtin_scene3d_shaders(
    factory: &mut dyn Factory,
    pbr_rstb: &[u8],
    shadow_rstb: &[u8],
) -> bool {
    prewarm_builtin_scene3d_shaders_for_samples(factory, pbr_rstb, shadow_rstb, 4)
}

/// Enqueues asynchronous off-thread compilation of the built-in `scene3d_pbr.rstb`
/// (Opaque, AlphaBlend, Instanced Opaque, Instanced AlphaBlend, Deformed Opaque,
/// Deformed AlphaBlend) and `scene3d_shadow.rstb` (Single, Instanced, Deformed)
/// shader libraries and PSOs for `requested_samples` (clamped to `4` if
/// `maxSamples >= 4 && requested_samples >= 4`, else `1`).
///
/// Eliminates the synchronous 100–250 ms main-thread compile freeze when a
/// conditional or secondary-route `<scene3d>` mounts on a warm frame or falls
/// back to `1x` MSAA under the 64 MiB Scene3D GPU budget.
pub fn prewarm_builtin_scene3d_shaders_for_samples(
    factory: &mut dyn Factory,
    pbr_rstb: &[u8],
    shadow_rstb: &[u8],
    requested_samples: u32,
) -> bool {
    let Some(prewarm_ore) = crate::scene3d_runner::resolve_prewarm_ore(factory) else {
        return false;
    };
    let (supports, has_capacity, eviction_gen, profile, target_format, max_samples) = {
        let ctx = prewarm_ore.borrow();
        let ms = if ctx.featuresKnown() {
            ctx.features().maxSamples.max(1)
        } else {
            1
        };
        (
            ctx.supportsShaderPrewarm(),
            ctx.hasShaderPrewarmCapacity(),
            ctx.shaderPrewarmEvictionGeneration(),
            profile_for_target(ctx.shaderTarget()),
            ctx.canvasTargetFormat(),
            ms,
        )
    };
    if !supports {
        return false;
    }
    let msaa_samples = if max_samples >= 4 && requested_samples >= 4 {
        4u32
    } else {
        1u32
    };
    let key = (target_format, msaa_samples);
    let state = prewarm_ore
        .borrow()
        .contextBase()
        .sharedCache::<SharedScene3dBuiltinPrewarmState>();
    let (pbr_already_warmed, shadow_already_warmed) = {
        let mut st = state.borrow_mut();
        if st.eviction_gen != eviction_gen {
            st.prewarmed_keys.clear();
            st.shadow_prewarmed = false;
            st.eviction_gen = eviction_gen;
        }
        let pbr_hit = st.prewarmed_keys.contains(&key);
        if pbr_hit && st.shadow_prewarmed {
            return true;
        }
        (pbr_hit, st.shadow_prewarmed)
    };
    if !has_capacity {
        return false;
    }

    fn extract_source(artifact: &GpuCanvasShaderArtifact) -> Option<&[u8]> {
        match artifact {
            GpuCanvasShaderArtifact::TrustedAppleMetal(s) => Some(s.source().as_bytes()),
            GpuCanvasShaderArtifact::WebGpu(s) => Some(s.source.as_bytes()),
            GpuCanvasShaderArtifact::TrustedVulkanSpirV(s) => Some(s.code()),
            GpuCanvasShaderArtifact::WebGl2(_) => None,
        }
    }
    let pick_entry =
        |artifact: &GpuCanvasShaderArtifact, stage: GpuCanvasShaderStage, logical: &str| {
            artifact
                .entries()
                .iter()
                .find(|e| e.stage == stage && e.logical_entry_point == logical)
                .or_else(|| artifact.entries().iter().find(|e| e.stage == stage))
                .map(|e| e.physical_entry_point.clone())
        };
    let alpha_blend_state = BlendState {
        srcColor: BlendFactor::srcAlpha,
        dstColor: BlendFactor::oneMinusSrcAlpha,
        colorOp: BlendOp::add,
        srcAlpha: BlendFactor::one,
        dstAlpha: BlendFactor::oneMinusSrcAlpha,
        alphaOp: BlendOp::add,
    };

    let mut all_admitted = true;
    let mut pbr_ready = pbr_already_warmed;
    let mut admitted_pbr = false;
    let mut shadow_ready = shadow_already_warmed;
    if !pbr_already_warmed
        && let Ok(pbr_art) =
            crate::scene3d_runner::decode_builtin_scene3d_pbr_artifact(pbr_rstb, profile)
        && let Some(src) = extract_source(&pbr_art)
        && let Some(vs_entry) = pick_entry(&pbr_art, GpuCanvasShaderStage::Vertex, "vs_main")
    {
        pbr_ready = true;
        admitted_pbr = true;
        let fs_entry = pick_entry(&pbr_art, GpuCanvasShaderStage::Fragment, "fs_main");
        let pbr_attrs: Vec<(u32, u32, VertexFormat)> = crate::model3d_runner::pbr_vertex_attributes()
            .into_iter()
            .map(|a| (a.shaderSlot, a.offset, a.format))
            .collect();
        let vb_hint = ShaderPrewarmVertexBufferHint {
            stride: crate::SCENE3D_VERTEX_STRIDE,
            step_mode: VertexStepMode::vertex,
            attributes: pbr_attrs,
        };
        let opaque_hint = ShaderPrewarmPipelineHint {
            vertex_entry: vs_entry.clone(),
            fragment_entry: fs_entry.clone(),
            vertex_buffers: vec![vb_hint.clone()],
            color_targets: vec![ColorTargetState {
                format: target_format,
                blendEnabled: false,
                blend: BlendState::default(),
                writeMask: ColorWriteMask::all,
            }],
            depth_format: TextureFormat::depth32float,
            sample_count: msaa_samples,
            label: Some("nuxie.scene3d.pbr".to_owned()),
            speculative: false,
        };
        if !prewarm_ore
            .borrow_mut()
            .prewarmShaderSource(src, Some(&opaque_hint))
        {
            all_admitted = false;
        }
        // Also warm AlphaBlend non-instanced + Opaque/AlphaBlend instanced PBR
        // variants on the same already-admitted `scene3d_pbr.rstb` library so
        // transparent PBR meshes, instanced batches, and instanced contact
        // shadows incur zero warm PSO compiles.
        if all_admitted {
            let alpha_blend_hint = ShaderPrewarmPipelineHint {
                vertex_entry: vs_entry,
                fragment_entry: fs_entry.clone(),
                vertex_buffers: vec![vb_hint.clone()],
                color_targets: vec![ColorTargetState {
                    format: target_format,
                    blendEnabled: true,
                    blend: alpha_blend_state,
                    writeMask: ColorWriteMask::all,
                }],
                depth_format: TextureFormat::depth32float,
                sample_count: msaa_samples,
                label: Some("nuxie.scene3d.pbr".to_owned()),
                speculative: false,
            };
            if !prewarm_ore
                .borrow_mut()
                .prewarmShaderSource(src, Some(&alpha_blend_hint))
            {
                all_admitted = false;
            }
        }
        if all_admitted
            && let Some(vs_inst_entry) = pbr_art
                .entries()
                .iter()
                .find(|e| {
                    e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_instanced"
                })
                .map(|e| e.physical_entry_point.clone())
        {
            let inst_attrs: Vec<(u32, u32, VertexFormat)> =
                crate::scene3d_runner::instance_vertex_attributes()
                    .into_iter()
                    .map(|a| (a.shaderSlot, a.offset, a.format))
                    .collect();
            let inst_vb_hint = ShaderPrewarmVertexBufferHint {
                stride: crate::SCENE3D_INSTANCE_STRIDE,
                step_mode: VertexStepMode::instance,
                attributes: inst_attrs,
            };
            let inst_hint = ShaderPrewarmPipelineHint {
                vertex_entry: vs_inst_entry.clone(),
                fragment_entry: fs_entry.clone(),
                vertex_buffers: vec![vb_hint.clone(), inst_vb_hint.clone()],
                color_targets: vec![ColorTargetState {
                    format: target_format,
                    blendEnabled: false,
                    blend: BlendState::default(),
                    writeMask: ColorWriteMask::all,
                }],
                depth_format: TextureFormat::depth32float,
                sample_count: msaa_samples,
                label: Some("nuxie.scene3d.pbr".to_owned()),
                speculative: false,
            };
            if !prewarm_ore
                .borrow_mut()
                .prewarmShaderSource(src, Some(&inst_hint))
            {
                all_admitted = false;
            }
            if all_admitted {
                let inst_alpha_hint = ShaderPrewarmPipelineHint {
                    vertex_entry: vs_inst_entry,
                    fragment_entry: fs_entry.clone(),
                    vertex_buffers: vec![vb_hint.clone(), inst_vb_hint],
                    color_targets: vec![ColorTargetState {
                        format: target_format,
                        blendEnabled: true,
                        blend: alpha_blend_state,
                        writeMask: ColorWriteMask::all,
                    }],
                    depth_format: TextureFormat::depth32float,
                    sample_count: msaa_samples,
                    label: Some("nuxie.scene3d.pbr".to_owned()),
                    speculative: false,
                };
                if !prewarm_ore
                    .borrow_mut()
                    .prewarmShaderSource(src, Some(&inst_alpha_hint))
                {
                    all_admitted = false;
                }
            }
        }
        // Also warm Deformed Opaque + Deformed AlphaBlend (`vs_main_deformed` with
        // vertex buffer slot 1 `SkinIn` attributes) so animated skinned/morphed
        // built-in PBR models incur zero synchronous PSO compiles.
        if all_admitted
            && let Some(vs_deform_entry) = pbr_art
                .entries()
                .iter()
                .find(|e| {
                    e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_deformed"
                })
                .map(|e| e.physical_entry_point.clone())
        {
            let skin_attrs: Vec<(u32, u32, VertexFormat)> =
                crate::scene3d_runner::skin_vertex_attributes()
                    .into_iter()
                    .map(|a| (a.shaderSlot, a.offset, a.format))
                    .collect();
            let skin_vb_hint = ShaderPrewarmVertexBufferHint {
                stride: crate::SCENE3D_SKIN_STRIDE,
                step_mode: VertexStepMode::vertex,
                attributes: skin_attrs,
            };
            let deform_opaque_hint = ShaderPrewarmPipelineHint {
                vertex_entry: vs_deform_entry.clone(),
                fragment_entry: fs_entry.clone(),
                vertex_buffers: vec![vb_hint.clone(), skin_vb_hint.clone()],
                color_targets: vec![ColorTargetState {
                    format: target_format,
                    blendEnabled: false,
                    blend: BlendState::default(),
                    writeMask: ColorWriteMask::all,
                }],
                depth_format: TextureFormat::depth32float,
                sample_count: msaa_samples,
                label: Some("nuxie.scene3d.pbr".to_owned()),
                speculative: false,
            };
            if !prewarm_ore
                .borrow_mut()
                .prewarmShaderSource(src, Some(&deform_opaque_hint))
            {
                all_admitted = false;
            }
            if all_admitted {
                let deform_alpha_hint = ShaderPrewarmPipelineHint {
                    vertex_entry: vs_deform_entry,
                    fragment_entry: fs_entry,
                    vertex_buffers: vec![vb_hint, skin_vb_hint],
                    color_targets: vec![ColorTargetState {
                        format: target_format,
                        blendEnabled: true,
                        blend: alpha_blend_state,
                        writeMask: ColorWriteMask::all,
                    }],
                    depth_format: TextureFormat::depth32float,
                    sample_count: msaa_samples,
                    label: Some("nuxie.scene3d.pbr".to_owned()),
                    speculative: false,
                };
                if !prewarm_ore
                    .borrow_mut()
                    .prewarmShaderSource(src, Some(&deform_alpha_hint))
                {
                    all_admitted = false;
                }
            }
        }
    }

    let mut admitted_shadow = false;
    if all_admitted
        && !shadow_already_warmed
        && let Ok(shadow_art) =
            crate::scene3d_runner::decode_builtin_scene3d_shadow_artifact(shadow_rstb, profile)
        && let Some(src) = extract_source(&shadow_art)
        && let Some(vs_entry) = pick_entry(&shadow_art, GpuCanvasShaderStage::Vertex, "vs_main")
    {
        shadow_ready = true;
        admitted_shadow = true;
        let fs_entry = pick_entry(&shadow_art, GpuCanvasShaderStage::Fragment, "fs_main");
        let shadow_vb_hint = ShaderPrewarmVertexBufferHint {
            stride: crate::SCENE3D_VERTEX_STRIDE,
            step_mode: VertexStepMode::vertex,
            attributes: vec![
                (0, 0, VertexFormat::float3),
                (2, 24, VertexFormat::float2),
                (3, 32, VertexFormat::float4),
                (4, 48, VertexFormat::float2),
            ],
        };
        let shadow_hint = ShaderPrewarmPipelineHint {
            vertex_entry: vs_entry,
            fragment_entry: fs_entry.clone(),
            vertex_buffers: vec![shadow_vb_hint.clone()],
            color_targets: vec![ColorTargetState {
                format: TextureFormat::rgba8unorm,
                blendEnabled: false,
                blend: BlendState::default(),
                writeMask: ColorWriteMask::all,
            }],
            depth_format: TextureFormat::depth32float,
            sample_count: 1,
            label: Some("nuxie.scene3d.shadow".to_owned()),
            speculative: false,
        };
        if !prewarm_ore
            .borrow_mut()
            .prewarmShaderSource(src, Some(&shadow_hint))
        {
            all_admitted = false;
        }
        // `InstanceBatchEntry` defaults to `cast_shadow = true`; warm the
        // instanced shadow PSO on the same already-admitted `scene3d_shadow.rstb`
        // library (slots 5..=8 model matrix, matching `build_single_shadow_pipeline`).
        if all_admitted
            && let Some(vs_inst_entry) = shadow_art
                .entries()
                .iter()
                .find(|e| {
                    e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_instanced"
                })
                .map(|e| e.physical_entry_point.clone())
        {
            let shadow_inst_vb_hint = ShaderPrewarmVertexBufferHint {
                stride: crate::SCENE3D_INSTANCE_STRIDE,
                step_mode: VertexStepMode::instance,
                attributes: vec![
                    (5, 0, VertexFormat::float4),
                    (6, 16, VertexFormat::float4),
                    (7, 32, VertexFormat::float4),
                    (8, 48, VertexFormat::float4),
                ],
            };
            let shadow_inst_hint = ShaderPrewarmPipelineHint {
                vertex_entry: vs_inst_entry,
                fragment_entry: fs_entry.clone(),
                vertex_buffers: vec![shadow_vb_hint.clone(), shadow_inst_vb_hint],
                color_targets: vec![ColorTargetState {
                    format: TextureFormat::rgba8unorm,
                    blendEnabled: false,
                    blend: BlendState::default(),
                    writeMask: ColorWriteMask::all,
                }],
                depth_format: TextureFormat::depth32float,
                sample_count: 1,
                label: Some("nuxie.scene3d.shadow".to_owned()),
                speculative: false,
            };
            if !prewarm_ore
                .borrow_mut()
                .prewarmShaderSource(src, Some(&shadow_inst_hint))
            {
                all_admitted = false;
            }
        }
        // Also warm Deformed directional shadow (`vs_main_deformed` with skin VB slot 1)
        // so animated shadow casters incur zero synchronous PSO compiles.
        if all_admitted
            && let Some(vs_deform_entry) = shadow_art
                .entries()
                .iter()
                .find(|e| {
                    e.stage == GpuCanvasShaderStage::Vertex
                        && e.logical_entry_point == "vs_main_deformed"
                })
                .map(|e| e.physical_entry_point.clone())
        {
            let skin_attrs: Vec<(u32, u32, VertexFormat)> =
                crate::scene3d_runner::skin_vertex_attributes()
                    .into_iter()
                    .map(|a| (a.shaderSlot, a.offset, a.format))
                    .collect();
            let shadow_skin_vb_hint = ShaderPrewarmVertexBufferHint {
                stride: crate::SCENE3D_SKIN_STRIDE,
                step_mode: VertexStepMode::vertex,
                attributes: skin_attrs,
            };
            let shadow_deform_hint = ShaderPrewarmPipelineHint {
                vertex_entry: vs_deform_entry,
                fragment_entry: fs_entry,
                vertex_buffers: vec![shadow_vb_hint, shadow_skin_vb_hint],
                color_targets: vec![ColorTargetState {
                    format: TextureFormat::rgba8unorm,
                    blendEnabled: false,
                    blend: BlendState::default(),
                    writeMask: ColorWriteMask::all,
                }],
                depth_format: TextureFormat::depth32float,
                sample_count: 1,
                label: Some("nuxie.scene3d.shadow".to_owned()),
                speculative: false,
            };
            if !prewarm_ore
                .borrow_mut()
                .prewarmShaderSource(src, Some(&shadow_deform_hint))
            {
                all_admitted = false;
            }
        }
    }

    let succeeded = all_admitted && pbr_ready && shadow_ready;
    if succeeded {
        let final_eviction_gen = prewarm_ore.borrow().shaderPrewarmEvictionGeneration();
        let mut st = state.borrow_mut();
        if st.eviction_gen != final_eviction_gen {
            st.prewarmed_keys.clear();
            // Only keep whichever component(s) were freshly admitted at/after
            // the eviction; any component skipped via fast-path must revalidate
            // on the next call in case the eviction dropped it.
            st.shadow_prewarmed = admitted_shadow;
            st.eviction_gen = final_eviction_gen;
            if admitted_pbr {
                st.prewarmed_keys.push(key);
            }
        } else {
            st.shadow_prewarmed = true;
            if !st.prewarmed_keys.contains(&key) {
                st.prewarmed_keys.push(key);
            }
        }
    }
    succeeded
}

#[allow(clippy::too_many_arguments)]
fn build_hook_prewarm_hint(
    artifact: &GpuCanvasShaderArtifact,
    geometry: ShaderHookDrawGeometry,
    depth: bool,
    pass_name: Option<&str>,
    requires_quad_vs: bool,
    fs_entry_name: &str,
    exact_fs_entry: bool,
    format: TextureFormat,
    speculative: bool,
) -> Option<ShaderPrewarmPipelineHint> {
    let vs_selected = select_pass_vertex_entry(artifact.entries(), pass_name, requires_quad_vs).ok()?;
    let fs_found = artifact.entries().iter().find(|e| {
        e.stage == GpuCanvasShaderStage::Fragment && e.logical_entry_point == fs_entry_name
    });
    let fs_selected = if exact_fs_entry {
        fs_found?
    } else {
        fs_found.or_else(|| {
            artifact
                .entries()
                .iter()
                .find(|e| e.stage == GpuCanvasShaderStage::Fragment)
        })?
    };
    let vertex_buffers = match geometry {
        ShaderHookDrawGeometry::Grid { .. } => vec![ShaderPrewarmVertexBufferHint {
            stride: 16,
            step_mode: VertexStepMode::vertex,
            attributes: vec![
                (0, 0, VertexFormat::float2),
                (1, 8, VertexFormat::float2),
            ],
        }],
        ShaderHookDrawGeometry::Paint { .. } => vec![ShaderPrewarmVertexBufferHint {
            stride: PAINT_VERTEX_STRIDE,
            step_mode: VertexStepMode::vertex,
            attributes: vec![
                (0, 0, VertexFormat::float2),
                (1, 8, VertexFormat::float2),
                (2, 16, VertexFormat::float2),
                (3, 24, VertexFormat::float2),
                (4, 32, VertexFormat::float2),
            ],
        }],
        ShaderHookDrawGeometry::Quad | ShaderHookDrawGeometry::Custom { .. } => Vec::new(),
    };
    let premultiplied = BlendState {
        srcColor: BlendFactor::one,
        dstColor: BlendFactor::oneMinusSrcAlpha,
        colorOp: BlendOp::add,
        srcAlpha: BlendFactor::one,
        dstAlpha: BlendFactor::oneMinusSrcAlpha,
        alphaOp: BlendOp::add,
    };
    Some(ShaderPrewarmPipelineHint {
        vertex_entry: vs_selected.physical_entry_point.clone(),
        fragment_entry: Some(fs_selected.physical_entry_point.clone()),
        vertex_buffers,
        color_targets: vec![ColorTargetState {
            format,
            blendEnabled: true,
            blend: premultiplied,
            writeMask: ColorWriteMask::all,
        }],
        depth_format: hook_pipeline_depth_stencil(depth).format,
        sample_count: 1,
        label: Some(HOOK_LABEL.to_owned()),
        speculative,
    })
}

#[allow(clippy::too_many_arguments)]
fn compile_hook_pipeline(
    ore: &OreContextHandle,
    asset_id: u32,
    artifact_bytes: &[u8],
    provenance: Option<GpuCanvasShaderProvenance>,
    profile: GpuCanvasShaderProfile,
    format: TextureFormat,
    geometry: ShaderHookDrawGeometry,
    depth: bool,
    pass_name: Option<&str>,
    requires_quad_vs: bool,
    fs_entry_name: &str,
    exact_fs_entry: bool,
) -> Result<CompiledHookPipeline, String> {
    let artifact = decode_hook_artifact(asset_id, artifact_bytes, provenance, profile)?;
    let shader = {
        let mut ctx = ore.borrow_mut();
        ExactGpuCanvasShaderOccurrence::compile(&mut *ctx, profile, &artifact, Rc::new(()))
            .map_err(|e| format!("shader hook compile failed: {e}"))?
    };

    let resolve_entry =
        |entry: &crate::GpuCanvasShaderEntry| -> Result<(AnyResourceHandle, String), String> {
            let sel = GpuCanvasShaderEntrySelection {
                logical_entry_point: entry.logical_entry_point.clone(),
                physical_entry_point: entry.physical_entry_point.clone(),
            };
            let (module, resolved) = shader
                .module_for(entry.stage, Some(&sel))
                .map_err(|e| format!("shader hook entry lookup failed: {e}"))?;
            Ok((module.clone(), resolved.physical_entry_point.clone()))
        };

    let vs_selected = select_pass_vertex_entry(shader.entries(), pass_name, requires_quad_vs)?;
    let (vs_mod, vs_entry) = resolve_entry(vs_selected)?;

    let fs_found = shader.entries().iter().find(|e| {
        e.stage == GpuCanvasShaderStage::Fragment && e.logical_entry_point == fs_entry_name
    });
    let fs_selected = if exact_fs_entry {
        fs_found
            .ok_or_else(|| format!("shader hook missing Fragment entry point '{fs_entry_name}'"))?
    } else {
        fs_found
            .or_else(|| {
                shader
                    .entries()
                    .iter()
                    .find(|e| e.stage == GpuCanvasShaderStage::Fragment)
            })
            .ok_or_else(|| "shader hook missing Fragment entry point".to_owned())?
    };
    let (fs_mod, fs_entry) = resolve_entry(fs_selected)?;

    let mut ctx = ore.borrow_mut();
    let binding_map = bindingMapForEntries(
        vs_mod.shaderModuleBase(),
        Some(vs_entry.as_str()),
        fs_mod.shaderModuleBase(),
        Some(fs_entry.as_str()),
    );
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
        depthStencil: hook_pipeline_depth_stencil(depth),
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
    let vertex_buffer = make_ore_buffer(
        ctx,
        BufferUsage::vertex,
        &v_bytes,
        true,
        "nux.paint.vb",
        "paint quad vertex buffer",
    )?;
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
    let vertex_buffer = make_ore_buffer(
        ctx,
        BufferUsage::vertex,
        &v_bytes,
        true,
        "nux.paint.mesh.vb",
        "paint mesh vertex buffer",
    )?;
    Ok(CachedPaintMesh {
        vertex_count: verts.len() as u32,
        vertex_buffer,
    })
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

    let vertex_buffer = make_ore_buffer(
        ctx,
        BufferUsage::vertex,
        &v_bytes,
        true,
        "nux.grid.vb",
        "grid vertex buffer",
    )?;
    let index_buffer = make_ore_buffer(
        ctx,
        BufferUsage::index,
        &i_bytes,
        true,
        "nux.grid.ib",
        "grid index buffer",
    )?;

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

    #[test]
    fn depth_stencil_config_matches_ore_depth32float_contract() {
        let disabled = hook_pipeline_depth_stencil(false);
        assert_eq!(disabled.format, TextureFormat::rgba8unorm);
        assert!(!disabled.depthWriteEnabled);
        assert_eq!(disabled.depthCompare, CompareFunction::always);

        let enabled = hook_pipeline_depth_stencil(true);
        assert_eq!(enabled.format, TextureFormat::depth32float);
        assert_eq!(enabled.depthCompare, CompareFunction::less);
        assert!(enabled.depthWriteEnabled);

        let no_attach = hook_render_pass_depth_attachment(None);
        assert!(no_attach.view.is_none());

        let dummy_view = nux_ore_metal::gpu_resource::ResourceHandle::new(
            None,
            nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredTextureView::new(
                1,
                1,
                None,
                None,
                None,
                &TextureViewDesc::default(),
            ),
        )
        .erase();
        let attach = hook_render_pass_depth_attachment(Some(&dummy_view));
        assert!(attach.view.is_some());
        assert_eq!(attach.depthLoadOp, LoadOp::clear);
        assert_eq!(attach.depthStoreOp, StoreOp::discard);
        assert_eq!(attach.depthClearValue, 1.0);
    }

    #[test]
    fn multipass_budget_prunes_dead_passes_counts_depth_and_enforces_64mib_cap() {
        use crate::nxif::{ShaderPassSpec, ShaderReadFlags};

        let iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "extract".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_extract".to_owned(),
                    reads: vec![],
                },
                // Dead 2x pass that would explode the budget if not pruned!
                ShaderPassSpec {
                    name: "dead_4k".to_owned(),
                    scale: 2.0,
                    entry_point: "fs_dead".to_owned(),
                    reads: vec![NUX_PASS_INPUT_PREV.to_owned()],
                },
                ShaderPassSpec {
                    name: "blur_h".to_owned(),
                    scale: 0.5,
                    entry_point: "fs_blur_h".to_owned(),
                    reads: vec!["extract".to_owned()],
                },
                ShaderPassSpec {
                    name: "blur_v".to_owned(),
                    scale: 0.5,
                    entry_point: "fs_blur_v".to_owned(),
                    reads: vec!["blur_h".to_owned()],
                },
                ShaderPassSpec {
                    name: "composite".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_composite".to_owned(),
                    reads: vec!["extract".to_owned(), "blur_v".to_owned()],
                },
            ],
            material_flags: crate::nxif::Material3dFlags::default(),
        };

        // 1000x1000 base:
        // - extract: 1000x1000x4 = 4_000_000
        // - blur_h (0.5): 500x500x4 = 1_000_000
        // - blur_v (0.5): 500x500x4 = 1_000_000
        // - composite: 1000x1000x4 = 4_000_000
        // Total = 10_000_000 bytes (dead_4k excluded!).
        let bytes = estimate_multipass_target_bytes(1000, 1000, &iface, false, false)
            .expect("estimate bytes");
        assert_eq!(bytes, 10_000_000);

        // With depth=true on geometry pass ("extract", which has no upstream pass reads):
        // + 1000x1000x4 = 14_000_000 bytes.
        let bytes_depth = estimate_multipass_target_bytes(1000, 1000, &iface, false, true)
            .expect("estimate depth bytes");
        assert_eq!(bytes_depth, 14_000_000);

        // With feedback=true: final pass ("composite") ping-pongs -> + 4_000_000 = 14_000_000 bytes.
        let bytes_fb = estimate_multipass_target_bytes(1000, 1000, &iface, true, false)
            .expect("estimate feedback bytes");
        assert_eq!(bytes_fb, 14_000_000);

        // On RecordingFactory (no ORE), within-budget execute_pass returns Ok(None),
        // while over-64MiB execute_pass rejects cleanly before touching ORE.
        let mut factory = crate::RecordingFactory::new();
        let mut cache = ShaderHookGpuCache::new();
        let mut state = ShaderHookSurfaceState::default();
        let ok_params = ShaderHookPassParams {
            asset_id: 1,
            artifact_bytes: &[],
            provenance: None,
            interface: &iface,
            frame: NuxFrameUniforms::default(),
            inputs_ubo: &[],
            geometry: ShaderHookDrawGeometry::Quad,
            paint_vertices: None,
            width: 512,
            height: 512,
            has_feedback: false,
            depth: true,
            layer_canvas: None,
            user_textures: &[],
            scissor_rect: None,
            allow_capacity_reuse: false,
            allow_user_texture_cache: false,
        };
        assert!(
            cache
                .execute_pass(&mut factory, &mut state, &ok_params)
                .expect("headless within budget")
                .is_none()
        );

        let over_params = ShaderHookPassParams {
            width: 4096,
            height: 4096,
            ..ok_params
        };
        let err = cache
            .execute_pass(&mut factory, &mut state, &over_params)
            .err()
            .expect("over budget error");
        assert!(err.contains("exceeds per-instance budget"), "got: {err}");
        assert!(!state.has_retained_targets());
    }

    #[test]
    fn multipass_binding_map_narrows_group0_slots_per_entry_point() {
        use nux_ore_metal::binding_map::{BindingMap, ResourceKind};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredShaderModule;
        use nux_ore_metal::rstb_entry_bindings::RstbEntryBindings;

        // Shared single-module shader with two fragment entries using DIFFERENT
        // Group 0 texture slots:
        // - `fs_extract` reads Group 0 binding 1 (`nux_layer`)
        // - `fs_composite` reads ONLY Group 0 binding 4 (`extract`)
        let vs_fs = (BindingMap::kStageVertex | BindingMap::kStageFragment) as u8;
        let fs_only = BindingMap::kStageFragment as u8;
        let entries = [
            (0u8, 0u8, ResourceKind::UniformBuffer.0, vs_fs),
            (0u8, 1u8, ResourceKind::SampledTexture.0, fs_only),
            (0u8, 2u8, ResourceKind::Sampler.0, fs_only),
            (0u8, 4u8, ResourceKind::SampledTexture.0, fs_only),
        ];
        let mut blob = Vec::new();
        blob.push(3); // blob_version
        blob.push(2); // allocator_version
        blob.extend_from_slice(&18u16.to_le_bytes()); // entry_size
        blob.extend_from_slice(&(entries.len() as u32).to_le_bytes()); // entry_count
        blob.extend_from_slice(&9u16.to_le_bytes()); // group_size
        blob.extend_from_slice(&0u16.to_le_bytes()); // group_count
        for (group, binding, kind, stage_mask) in entries {
            blob.push(group);
            blob.push(binding);
            blob.push(kind);
            blob.push(stage_mask);
            blob.push(0); // backendSpace
            blob.extend_from_slice(&u16::MAX.to_le_bytes()); // VS slot
            blob.extend_from_slice(&u16::from(binding).to_le_bytes()); // FS slot
            blob.extend_from_slice(&u16::MAX.to_le_bytes()); // CS slot
            blob.push(0); // textureViewDim
            blob.push(0); // textureSampleType
            blob.push(0); // textureMultisampled
            blob.extend_from_slice(&0u32.to_le_bytes()); // minBindingSize
        }

        let mut dsm = DeferredShaderModule::new(1, 1, None, None);
        let module = &mut *dsm.base;
        assert!(BindingMap::fromBlob(
            Some(&blob),
            blob.len(),
            Some(&mut module.m_bindingMap)
        ));
        module.m_entryBindings = vec![
            RstbEntryBindings {
                stage: 0,
                name: "vs_main".to_owned().into(),
                bindings: vec![0],
                pairs: Vec::new(),
                pairsKnown: false,
            },
            RstbEntryBindings {
                stage: 1,
                name: "fs_extract".to_owned().into(),
                bindings: vec![0, 1, 2],
                pairs: Vec::new(),
                pairsKnown: false,
            },
            RstbEntryBindings {
                stage: 1,
                name: "fs_composite".to_owned().into(),
                bindings: vec![0, 2, 4],
                pairs: Vec::new(),
                pairsKnown: false,
            },
        ];

        let extract_map = bindingMapForEntries(
            Some(module),
            Some("vs_main"),
            Some(module),
            Some("fs_extract"),
        );
        let extract_tex_slots: Vec<u8> = (0..extract_map.size())
            .map(|i| extract_map.at(i))
            .filter(|e| e.group == 0 && e.kind == ResourceKind::SampledTexture)
            .map(|e| e.binding)
            .collect();
        assert_eq!(extract_tex_slots, vec![1]);

        let composite_map = bindingMapForEntries(
            Some(module),
            Some("vs_main"),
            Some(module),
            Some("fs_composite"),
        );
        let composite_tex_slots: Vec<u8> = (0..composite_map.size())
            .map(|i| composite_map.at(i))
            .filter(|e| e.group == 0 && e.kind == ResourceKind::SampledTexture)
            .map(|e| e.binding)
            .collect();
        // `fs_composite` must see ONLY slot 4 so its `reads[0]` ("extract") binds to slot 4,
        // NOT slot 1 from `fs_extract`!
        assert_eq!(composite_tex_slots, vec![4]);
    }

    #[test]
    fn post_process_vertex_entry_requires_fullscreen_vs_for_attribute_geometries() {
        let make_vs = |name: &str| crate::GpuCanvasShaderEntry {
            stage: GpuCanvasShaderStage::Vertex,
            logical_entry_point: name.to_owned(),
            physical_entry_point: name.to_owned(),
        };

        let vs_main_only = vec![make_vs("vs_main")];
        // Quad multi-pass can reuse `vs_main`.
        assert_eq!(
            select_pass_vertex_entry(&vs_main_only, Some("composite"), false)
                .expect("quad post pass")
                .logical_entry_point,
            "vs_main"
        );
        // Grid/Paint/Custom post-process pass MUST NOT pair a 3-vertex quad draw with `vs_main`.
        let err = select_pass_vertex_entry(&vs_main_only, Some("composite"), true).unwrap_err();
        assert!(err.contains("fullscreen vertex entry"), "got: {err}");

        // Supplying `vs_quad` or per-pass `vs_composite` succeeds cleanly.
        let with_quad = vec![make_vs("vs_main"), make_vs("vs_quad")];
        assert_eq!(
            select_pass_vertex_entry(&with_quad, Some("composite"), true)
                .expect("vs_quad")
                .logical_entry_point,
            "vs_quad"
        );
        let with_per_pass = vec![
            make_vs("vs_main"),
            make_vs("vs_quad"),
            make_vs("vs_composite"),
        ];
        assert_eq!(
            select_pass_vertex_entry(&with_per_pass, Some("composite"), true)
                .expect("vs_composite")
                .logical_entry_point,
            "vs_composite"
        );
    }

    #[test]
    fn multipass_budget_ignores_top_level_uses_prev_when_only_pruned_pass_reads_prev() {
        use crate::nxif::{ShaderPassSpec, ShaderReadFlags};

        let iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            // Top-level flag set by an unreachable pruned pass:
            reads: ShaderReadFlags {
                uses_prev: true,
                ..ShaderReadFlags::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "pruned_fb".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_pruned".to_owned(),
                    reads: vec![NUX_PASS_INPUT_PREV.to_owned()],
                },
                ShaderPassSpec {
                    name: "final".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_final".to_owned(),
                    reads: vec![],
                },
            ],
            material_flags: crate::nxif::Material3dFlags::default(),
        };
        assert!(!iface.effective_uses_prev());
        // Single 100x100 surface (40_000 bytes), NOT ping-pong 80_000 bytes!
        assert_eq!(
            estimate_multipass_target_bytes(100, 100, &iface, false, false).unwrap(),
            40_000
        );
        // Explicit `has_feedback = true` still allocates ping-pong (80_000 bytes).
        assert_eq!(
            estimate_multipass_target_bytes(100, 100, &iface, true, false).unwrap(),
            80_000
        );
    }

    #[test]
    fn per_pass_temporal_feedback_budgets_two_surfaces_for_each_reachable_feedback_pass() {
        use crate::nxif::{ShaderPassSpec, ShaderReadFlags};

        let iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                // Unreachable pruned feedback pass -> MUST NOT count toward budget!
                ShaderPassSpec {
                    name: "dead_sim".to_owned(),
                    scale: 2.0,
                    entry_point: "fs_dead".to_owned(),
                    reads: vec!["dead_sim.prev".to_owned()],
                },
                // Reachable half-res self-feedback pass: 500x500x4 x 2 = 2_000_000 bytes.
                ShaderPassSpec {
                    name: "sim".to_owned(),
                    scale: 0.5,
                    entry_point: "fs_sim".to_owned(),
                    reads: vec!["sim.prev".to_owned()],
                },
                // Final pass reading `sim`: 1000x1000x4 x 1 = 4_000_000 bytes.
                ShaderPassSpec {
                    name: "display".to_owned(),
                    scale: 1.0,
                    entry_point: "fs_display".to_owned(),
                    reads: vec!["sim".to_owned()],
                },
            ],
            material_flags: crate::nxif::Material3dFlags::default(),
        };

        assert!(iface.uses_feedback());
        assert_eq!(
            estimate_multipass_target_bytes(1000, 1000, &iface, false, false).unwrap(),
            6_000_000
        );
        // Enabling final-pass feedback adds 1 more surface for `display` (+4_000_000 = 10_000_000).
        assert_eq!(
            estimate_multipass_target_bytes(1000, 1000, &iface, true, false).unwrap(),
            10_000_000
        );
        // Final pass reading its own `<final>.prev` + explicit `has_feedback = true` still
        // allocates 2 surfaces (never double-counted as 4).
        let final_self_prev = ShaderInterface {
            passes: vec![ShaderPassSpec {
                name: "display".to_owned(),
                scale: 1.0,
                entry_point: "fs_display".to_owned(),
                reads: vec!["display.prev".to_owned()],
            }],
            ..iface
        };
        assert_eq!(
            estimate_multipass_target_bytes(100, 100, &final_self_prev, false, false).unwrap(),
            80_000
        );
        assert_eq!(
            estimate_multipass_target_bytes(100, 100, &final_self_prev, true, false).unwrap(),
            80_000
        );

        // Switching shader assets invalidates retained feedback history even on headless
        // RecordingFactory so same-named/same-sized passes never sample a prior shader's output.
        let mut factory = crate::RecordingFactory::new();
        let mut cache = ShaderHookGpuCache::new();
        let mut state = ShaderHookSurfaceState::default();
        state.last_asset_id = Some(1);
        state.prev_valid = true;
        state.named_pass_prev_valid.insert("sim".to_owned());
        assert!(state.has_valid_named_pass_prev("sim"));
        let params_asset_2 = ShaderHookPassParams {
            asset_id: 2,
            artifact_bytes: &[],
            provenance: None,
            interface: &final_self_prev,
            frame: NuxFrameUniforms::default(),
            inputs_ubo: &[],
            geometry: ShaderHookDrawGeometry::Quad,
            paint_vertices: None,
            width: 100,
            height: 100,
            has_feedback: false,
            depth: false,
            layer_canvas: None,
            user_textures: &[],
            scissor_rect: None,
            allow_capacity_reuse: false,
            allow_user_texture_cache: false,
        };
        let _ = cache
            .execute_pass(&mut factory, &mut state, &params_asset_2)
            .expect("asset switch executes cleanly");
        assert!(!state.prev_valid);
        assert!(!state.has_valid_named_pass_prev("sim"));
    }

    #[test]
    fn align_up_and_surface_active_dimensions_behave_cleanly() {
        assert_eq!(align_up_u32(0, 128), 0);
        assert_eq!(align_up_u32(1, 128), 128);
        assert_eq!(align_up_u32(128, 128), 128);
        assert_eq!(align_up_u32(129, 128), 256);
        assert_eq!(align_up_u32(2868, 64), 2880);
        assert_eq!(align_up_u32(100, 1), 100);

        let state = ShaderHookSurfaceState::default();
        assert_eq!(state.active_dimensions(), None);
        assert_eq!(state.backing_dimensions(), None);
        assert!(state.current_canvas().is_none());
    }

    fn make_test_ore_context() -> OreContextHandle {
        use nux_ore_metal::context::{CanvasTextureInfo, Context, ContextApi, FrameDescriptor};
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredSampler;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{BindGroupLayoutDesc, Features, ShaderModuleDesc};
        use std::ffi::c_void;

        struct TestOre {
            base: Context,
        }
        impl ContextApi for TestOre {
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
            fn makeTextureViewImpl(&mut self, _: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
                None
            }
            fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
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
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                Some(ResourceHandle::new(None, DeferredSampler::new(0, 0, None, None)).erase())
            }
            unsafe fn wrapCanvasTextureInfo(
                &mut self,
                _: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                Some(ResourceHandle::new(None, DeferredSampler::new(0, 0, None, None)).erase())
            }
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> nux_ore_metal::context::ShaderTarget {
                nux_ore_metal::context::ShaderTarget::wgsl
            }
        }

        Rc::new(RefCell::new(TestOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
        }))
    }

    #[test]
    fn multipass_cached_group1_retains_distinct_layout_ids_without_thrashing() {
        use nux_ore_metal::gpu_resource::ResourceHandle;
        use nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredSampler;

        let mut entries: Vec<CachedGroup1Entry> = Vec::new();
        let make_key = |addr: usize| OreResourceKey {
            addr,
            deferred_handle: 0,
            deferred_generation: 0,
        };
        let make_entry = |layout_id: usize| CachedGroup1Entry {
            key: CachedGroup1Key {
                layout: make_key(layout_id),
                inputs_ubo: Some(make_key(1)),
                sampler: make_key(2),
                fallback_view: make_key(3),
                user_textures: [None; MAX_GROUP1_USER_TEXTURES],
            },
            bind_group: ResourceHandle::new(None, DeferredSampler::new(0, 0, None, None)).erase(),
            _wrapped_views: Vec::new(),
            _retained_images: Vec::new(),
            commit_token: None,
        };

        // Two-pass shader inserts layouts 10 and 20; both stay resident without thrashing.
        upsert_cached_group1(&mut entries, 2, make_entry(10));
        upsert_cached_group1(&mut entries, 2, make_entry(20));
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|e| e.key.layout.addr == 10));
        assert!(entries.iter().any(|e| e.key.layout.addr == 20));

        // Updating layout 10 replaces in place without evicting layout 20.
        upsert_cached_group1(&mut entries, 2, make_entry(10));
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|e| e.key.layout.addr == 20));

        // Third distinct layout evicts oldest entry to stay bounded by `max_entries`.
        upsert_cached_group1(&mut entries, 2, make_entry(30));
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|e| e.key.layout.addr == 20));
        assert!(entries.iter().any(|e| e.key.layout.addr == 30));
    }

    #[test]
    fn settled_oversized_target_shrinks_to_exact_after_four_steady_frames() {
        use crate::{
            ColorInt, FillRule, NullFactory, RenderBuffer, RenderBufferFlags, RenderBufferType,
            RenderCanvas, RenderCanvasError, RenderCanvasFrame, RenderCanvasFrameMode,
            RenderImageSizeState, RenderPaint, RenderPath, RenderShader,
        };

        struct StubImg(u32, u32, RenderImageSizeState);
        impl RenderImage for StubImg {
            fn image_size_state(&self) -> &RenderImageSizeState {
                &self.2
            }
            fn width(&self) -> u32 {
                self.0
            }
            fn height(&self) -> u32 {
                self.1
            }
            fn as_any(&self) -> &(dyn std::any::Any + 'static) {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(StubImg(self.0, self.1, RenderImageSizeState::default()))
            }
            fn image_identity(&self) -> usize {
                std::ptr::from_ref(self) as usize
            }
        }

        struct StubCanvas(u32, u32);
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
            fn begin_frame_with_mode(
                &mut self,
                _: ColorInt,
                _: RenderCanvasFrameMode,
            ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
                Err(RenderCanvasError::unsupported())
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(StubImg(self.0, self.1, RenderImageSizeState::default()))
            }
        }

        struct StubCanvasFactory(NullFactory);
        impl Factory for StubCanvasFactory {
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                sz: usize,
            ) -> Box<dyn RenderBuffer> {
                self.0.make_render_buffer(t, f, sz)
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
                self.0.make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.0.make_radial_gradient(cx, cy, r, colors, stops)
            }
            fn make_render_path(&mut self, raw: crate::RawPath, rule: FillRule) -> Box<dyn RenderPath> {
                self.0.make_render_path(raw, rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.0.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.0.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, crate::ImageDecodeError> {
                self.0.decode_image(bytes)
            }
            fn make_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
                Ok(Box::new(StubCanvas(width, height)))
            }
        }

        let ore = make_test_ore_context();
        let mut factory = StubCanvasFactory(NullFactory);
        let mut slot: Option<RetainedTarget> = None;

        // Frame 1: exact initial allocation (128x128).
        let alloc1 = ensure_retained_target_with_policy_and_budget(
            &mut factory,
            &ore,
            &mut slot,
            128,
            128,
            Some(CapacityReusePolicy::SHADER_HOOK),
            MAX_SHADER_AGGREGATE_TARGET_BYTES,
        );
        assert_eq!(alloc1, Ok(true));
        if let Some(t) = slot.as_ref() {
            assert_eq!(
                (t.width, t.height, t.active_width, t.active_height),
                (128, 128, 128, 128)
            );
        }

        // Frame 2: shrink to 100x100 (< 2x area ratio!) reuses existing 128x128 backing.
        let alloc2 = ensure_retained_target_with_policy_and_budget(
            &mut factory,
            &ore,
            &mut slot,
            100,
            100,
            Some(CapacityReusePolicy::SHADER_HOOK),
            MAX_SHADER_AGGREGATE_TARGET_BYTES,
        );
        assert_eq!(alloc2, Ok(false));
        if let Some(t) = slot.as_ref() {
            assert_eq!(
                (t.width, t.height, t.active_width, t.active_height),
                (128, 128, 100, 100)
            );
        }

        // Frames 3..5 (3 steady frames): still reusing 128x128.
        for _ in 0..3 {
            let r = ensure_retained_target_with_policy_and_budget(
                &mut factory,
                &ore,
                &mut slot,
                100,
                100,
                Some(CapacityReusePolicy::SHADER_HOOK),
                MAX_SHADER_AGGREGATE_TARGET_BYTES,
            );
            assert_eq!(r, Ok(false));
        }
        if let Some(t) = slot.as_ref() {
            assert_eq!((t.width, t.height), (128, 128));
        }

        // Frame 6 (4th steady frame): shrinks back to exact 100x100 even though 128*128 <= 2 * 100*100!
        let shrunk = ensure_retained_target_with_policy_and_budget(
            &mut factory,
            &ore,
            &mut slot,
            100,
            100,
            Some(CapacityReusePolicy::SHADER_HOOK),
            MAX_SHADER_AGGREGATE_TARGET_BYTES,
        );
        assert_eq!(shrunk, Ok(true));
        if let Some(t) = slot.as_ref() {
            assert_eq!(
                (t.width, t.height, t.active_width, t.active_height),
                (100, 100, 100, 100)
            );
        }

        // Unified capture + output budget enforcement (Codex P2 regression):
        // Growing 2000x2000 -> 2800x2800 while a 2800x2800 layer capture occupies
        // 31,360,000 bytes leaves 35,748,864 bytes; bucketed 3520x3520 (49,561,600)
        // must fall back to exact 2800x2800, AND a pre-existing 3520x3520 backing
        // must NOT be reused when `remaining_budget` shrinks below its backing size.
        let mut eff_slot: Option<RetainedTarget> = None;
        let capture_2000 = 2000u64 * 2000 * 4;
        let capture_2800 = 2800u64 * 2800 * 4;
        assert_eq!(
            ensure_retained_target_with_policy_and_budget(
                &mut factory,
                &ore,
                &mut eff_slot,
                2000,
                2000,
                Some(CapacityReusePolicy::SHADER_HOOK),
                MAX_SHADER_AGGREGATE_TARGET_BYTES - capture_2000,
            ),
            Ok(true)
        );
        assert_eq!(
            ensure_retained_target_with_policy_and_budget(
                &mut factory,
                &ore,
                &mut eff_slot,
                2800,
                2800,
                Some(CapacityReusePolicy::SHADER_HOOK),
                MAX_SHADER_AGGREGATE_TARGET_BYTES - capture_2800,
            ),
            Ok(true)
        );
        let t_grow = eff_slot.as_ref().expect("grown slot");
        assert_eq!(
            (t_grow.width, t_grow.height),
            (2800, 2800),
            "effect output growth must respect remaining capture-subtracted budget"
        );
        assert!(
            capture_2800 + u64::from(t_grow.width) * u64::from(t_grow.height) * 4
                <= MAX_SHADER_AGGREGATE_TARGET_BYTES
        );
        // Now allocate an oversized 3520x3520 backing without capture pressure, then
        // enforce the tight remaining budget on a 2800x2800 reuse request: reuse must
        // be rejected so total bytes stay <= 64 MiB.
        assert_eq!(
            ensure_retained_target_with_policy_and_budget(
                &mut factory,
                &ore,
                &mut eff_slot,
                3520,
                3520,
                Some(CapacityReusePolicy::SHADER_HOOK),
                MAX_SHADER_AGGREGATE_TARGET_BYTES,
            ),
            Ok(true)
        );
        assert_eq!(
            ensure_retained_target_with_policy_and_budget(
                &mut factory,
                &ore,
                &mut eff_slot,
                2800,
                2800,
                Some(CapacityReusePolicy::SHADER_HOOK),
                MAX_SHADER_AGGREGATE_TARGET_BYTES - capture_2800,
            ),
            Ok(true)
        );
        let t_reuse = eff_slot.as_ref().expect("reused-shrunk slot");
        assert_eq!(
            (t_reuse.width, t_reuse.height),
            (2800, 2800),
            "oversized backing exceeding remaining budget must shrink instead of being reused"
        );
    }

    #[test]
    fn prewarm_asset_skips_material3d_hook_kind() {
        let mut cache = ShaderHookGpuCache::new();
        let mut factory = crate::RecordingFactory::new();
        let mat_iface = ShaderInterface {
            hook_kind: ShaderHookKind::Material3d,
            geometry: ShaderGeometryKind::Quad,
            reads: crate::ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: crate::Material3dFlags::default(),
        };
        cache.prewarm_asset(&mut factory, 77, &[], None, &mat_iface, false);
        assert!(cache.pipelines.is_empty());
    }

    #[test]
    fn shared_shader_hook_cache_eliminates_route_switch_recompiles_and_enforces_lru_cap() {
        use nux_ore_metal::context::{
            Context, ContextApi, FrameDescriptor, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{AnyResourceHandle, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroupLayout, DeferredPipeline, DeferredSampler, DeferredShaderModule,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use std::cell::Cell;
        use std::ffi::c_void;

        struct CountingOre {
            base: Context,
            target: ShaderTarget,
            module_compiles: Rc<Cell<usize>>,
            pipeline_compiles: Rc<Cell<usize>>,
            next_id: u32,
        }
        impl CountingOre {
            fn alloc(&mut self) -> u32 {
                let id = self.next_id;
                self.next_id += 1;
                id
            }
        }
        #[allow(non_snake_case)]
        impl ContextApi for CountingOre {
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
            fn setLastError(&self, msg: &str) {
                self.base.setLastError(msg);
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
                let id = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(id, 1, None, None)).erase())
            }
            fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                self.module_compiles.set(self.module_compiles.get() + 1);
                let id = self.alloc();
                let mut m = DeferredShaderModule::new(id, 1, None, None);
                if desc.bindingMapBytes.is_some() && desc.bindingMapSize > 0 {
                    m.base.applyBindingMapFromDesc(desc);
                }
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(id, 1, None, None, desc))
                        .erase(),
                )
            }
            fn makePipeline(
                &mut self,
                desc: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                self.pipeline_compiles.set(self.pipeline_compiles.get() + 1);
                let id = self.alloc();
                DeferredPipeline::new(id, 1, None, None, desc)
                    .map(|p| ResourceHandle::new(None, p).erase())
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
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                None
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut c_void,
                _: u32,
                _: u32,
            ) -> Option<AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> ShaderTarget {
                self.target
            }
        }

        struct TokenHost {
            token: Rc<RefCell<Option<Arc<DeferredFrameCommitToken>>>>,
        }
        impl crate::DeferredCanvasHost for TokenHost {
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
                _: crate::ColorInt,
            ) -> Option<Box<dyn crate::Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
            fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
                self.token.borrow().clone()
            }
        }

        struct StubFactory {
            inner: crate::NullFactory,
            ore: OreContextHandle,
            host: crate::DeferredCanvasHostHandle,
        }
        impl Factory for StubFactory {
            fn make_render_buffer(
                &mut self,
                t: crate::RenderBufferType,
                f: crate::RenderBufferFlags,
                sz: usize,
            ) -> Box<dyn crate::RenderBuffer> {
                self.inner.make_render_buffer(t, f, sz)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                colors: &[crate::ColorInt],
                stops: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                colors: &[crate::ColorInt],
                stops: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, colors, stops)
            }
            fn make_render_path(
                &mut self,
                raw: crate::RawPath,
                rule: crate::FillRule,
            ) -> Box<dyn crate::RenderPath> {
                self.inner.make_render_path(raw, rule)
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
            fn canvas_content_host(&mut self) -> Option<crate::DeferredCanvasHostHandle> {
                Some(Rc::clone(&self.host))
            }
        }

        let build_wgsl_rstb = |tag: &str| -> (Vec<u8>, ShaderInterface) {
            let iface = ShaderInterface {
                hook_kind: ShaderHookKind::Surface,
                geometry: ShaderGeometryKind::Quad,
                reads: crate::ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: crate::Material3dFlags::default(),
            };
            let nxif = crate::encode_shader_interface(&iface).unwrap();
            let src = format!("// {tag}\n@vertex fn vs_main() {{}} @fragment fn fs_main() {{}}");
            let mut wgsl_container = Vec::new();
            wgsl_container.push(2u8);
            for (stage, name) in [(0u8, b"vs_main" as &[u8]), (1u8, b"fs_main" as &[u8])] {
                wgsl_container.push(stage);
                wgsl_container.extend_from_slice(&(name.len() as u16).to_le_bytes());
                wgsl_container.extend_from_slice(name);
                wgsl_container.extend_from_slice(&(name.len() as u16).to_le_bytes());
                wgsl_container.extend_from_slice(name);
            }
            wgsl_container.extend_from_slice(&(src.len() as u32).to_le_bytes());
            wgsl_container.extend_from_slice(src.as_bytes());
            let binding_map: [u8; 12] = [3, 2, 18, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let variants: &[(u8, &[u8])] = &[
                (WGSL_SOURCE_TARGET, wgsl_container.as_slice()),
                (WGSL_BINDING_MAP_TARGET, binding_map.as_slice()),
            ];
            let sections: &[(u8, &[u8])] = &[(crate::NUX_INTERFACE_SECTION, nxif.as_slice())];
            let mut out = vec![0u8];
            out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            out.extend_from_slice(&crate::shader_asset::RSTB_VERSION.to_le_bytes());
            out.push(variants.len() as u8);
            out.push(sections.len() as u8);
            let mut offset = 0u32;
            for &(target, blob) in variants {
                out.push(target);
                out.extend_from_slice(&offset.to_le_bytes());
                out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
                offset = offset.saturating_add(blob.len() as u32);
            }
            for &(sect_tag, payload) in sections {
                out.push(sect_tag);
                out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
                out.extend_from_slice(payload);
            }
            for &(_, blob) in variants {
                out.extend_from_slice(blob);
            }
            (out, iface)
        };

        let mods = Rc::new(Cell::new(0));
        let pipes = Rc::new(Cell::new(0));
        let ore: OreContextHandle = Rc::new(RefCell::new(CountingOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            target: ShaderTarget::wgsl,
            module_compiles: Rc::clone(&mods),
            pipeline_compiles: Rc::clone(&pipes),
            next_id: 1,
        }));
        let token_slot: Rc<RefCell<Option<Arc<DeferredFrameCommitToken>>>> =
            Rc::new(RefCell::new(None));
        let host: crate::DeferredCanvasHostHandle = Rc::new(RefCell::new(TokenHost {
            token: Rc::clone(&token_slot),
        }));
        let mut fac = StubFactory {
            inner: crate::NullFactory,
            ore: Rc::clone(&ore),
            host,
        };

        let (rstb_a, iface_a) = build_wgsl_rstb("shader_a");
        let (rstb_b, iface_b) = build_wgsl_rstb("shader_b");
        let (rstb_c, iface_c) = build_wgsl_rstb("shader_c");

        // Cap shared cache at 2 entries to verify strict LRU bounding.
        ShaderHookGpuCache::set_shared_cache_capacity(&ore, 2);

        // Route 1 compiles Shader A and Shader B.
        let mut route1 = ShaderHookGpuCache::new();
        route1.prewarm_asset(&mut fac, 1, &rstb_a, None, &iface_a, false);
        route1.prewarm_asset(&mut fac, 2, &rstb_b, None, &iface_b, false);
        assert_eq!(mods.get(), 2);
        assert_eq!(pipes.get(), 2);
        assert_eq!(ShaderHookGpuCache::shared_cache_len(&ore), 2);

        // Route 2 (brand new ShaderHookGpuCache, DIFFERENT asset_id = 101!) hits Shader A
        // in the shared OreContext cache with 0 shader module and 0 pipeline compiles,
        // promoting Shader A to MRU ahead of Shader B.
        let mut route2 = ShaderHookGpuCache::new();
        route2.prewarm_asset(&mut fac, 101, &rstb_a, None, &iface_a, false);
        assert_eq!(
            mods.get(),
            2,
            "route switch sharing shader bytes must incur 0 shader module compiles"
        );
        assert_eq!(
            pipes.get(),
            2,
            "route switch sharing shader bytes must incur 0 pipeline compiles"
        );

        // Inserting Shader C evicts LRU Shader B while keeping MRU Shader A cached within cap=2.
        route2.prewarm_asset(&mut fac, 103, &rstb_c, None, &iface_c, false);
        assert_eq!(ShaderHookGpuCache::shared_cache_len(&ore), 2);
        assert_eq!(mods.get(), 3);
        assert_eq!(pipes.get(), 3);

        // Route 3: Shader A still hits (0 compiles), Shader B was evicted so it recompiles (+1).
        let mut route3 = ShaderHookGpuCache::new();
        route3.prewarm_asset(&mut fac, 201, &rstb_a, None, &iface_a, false);
        assert_eq!(pipes.get(), 3, "MRU Shader A must survive LRU eviction");
        route3.prewarm_asset(&mut fac, 202, &rstb_b, None, &iface_b, false);
        assert_eq!(pipes.get(), 4, "LRU-evicted Shader B must recompile cleanly");
        assert_eq!(ShaderHookGpuCache::shared_cache_len(&ore), 2);

        // Deferred commit-token abandonment safety: abandoned Frame 0 entry must NOT be
        // reused on Frame 1, while committed Frame 1 entry IS reused across Route 4!
        let tok0 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok0));
        let mut def1 = ShaderHookGpuCache::new();
        def1.prewarm_asset(&mut fac, 1, &rstb_a, None, &iface_a, false);
        let after_tok0 = pipes.get();
        assert_eq!(after_tok0, 5);

        // Abandon tok0 -> Frame 1 (tok1) must recompile.
        let tok1 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok1));
        def1.prewarm_asset(&mut fac, 1, &rstb_a, None, &iface_a, false);
        assert_eq!(pipes.get(), 6, "abandoned deferred shader pipeline must recompile");

        // Commit tok1 -> brand-new Route 4 on Frame 2 (tok2) hits shared cache with 0 compiles!
        tok1.mark_committed();
        let tok2 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok2));
        let mut def2 = ShaderHookGpuCache::new();
        def2.prewarm_asset(&mut fac, 999, &rstb_a, None, &iface_a, false);
        assert_eq!(
            pipes.get(),
            6,
            "committed deferred shader pipeline must share across routes with 0 compiles"
        );
    }

    #[test]
    fn shader_hook_bind_group_cache_covers_layer_feedback_multipass_and_user_textures() {
        use nux_ore_metal::context::{
            ActiveRenderPass, CanvasImageInfo, CanvasTextureInfo, Context, ContextApi,
            FrameDescriptor, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::{AnyResourceHandle, ResourceHandle};
        use nux_ore_metal::ore_cmd::ore_deferred_resource::{
            DeferredBindGroup, DeferredBindGroupLayout, DeferredBuffer, DeferredPipeline,
            DeferredSampler, DeferredShaderModule, DeferredTexture, DeferredTextureView,
        };
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
            TextureViewDimension,
        };
        use std::cell::{Cell, RefCell};
        use std::ffi::c_void;

        struct NoopActivePass;
        #[allow(non_snake_case)]
        impl ActiveRenderPass for NoopActivePass {
            fn isFinished(&self) -> bool {
                false
            }
            fn finish(&self) {}
        }

        struct CountingPass {
            draws: Rc<Cell<usize>>,
        }
        #[allow(non_snake_case)]
        impl RenderPassApi for CountingPass {
            fn asAny(&self) -> &dyn std::any::Any {
                self
            }
            fn asAnyMut(&mut self) -> &mut dyn std::any::Any {
                self
            }
            fn intoAny(self: Box<Self>) -> Box<dyn std::any::Any> {
                self
            }
            fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
                std::rc::Weak::<NoopActivePass>::new()
            }
            fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
            fn setBindGroup(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: Option<&[u32]>, _: u32) {}
            fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
            fn setIndexBuffer(
                &mut self,
                _: Option<&AnyResourceHandle>,
                _: nux_ore_metal::types::IndexFormat,
                _: u32,
            ) {
            }
            fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
            fn setStencilReference(&mut self, _: u32) {}
            fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {
                self.draws.set(self.draws.get() + 1);
            }
            fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {
                self.draws.set(self.draws.get() + 1);
            }
            fn finish(&mut self) {}
            fn validate(&self) {}
        }

        #[derive(Default)]
        struct HookSpyStats {
            bg0_allocs: usize,
            bg1_allocs: usize,
            wrap_canvas: usize,
            wrap_canvas_color: usize,
            wrap_image: usize,
            wrap_foreign: usize,
            draws: Rc<Cell<usize>>,
            next_id: u32,
            last_canvas_tex_id: u32,
            last_canvas_view_id: u32,
            last_bg0_id: u32,
            last_bg0_tex0_id: u32,
            fail_canvas_wrap_width: Option<u32>,
            fail_image_wrap_id: Option<u32>,
        }

        struct RegisteredStream {
            stream: nux_ore_metal::ore_cmd::ore_command_buffer::SharedOreCommandBuffer,
            identity: usize,
        }
        impl RegisteredStream {
            fn new() -> Self {
                let stream = Rc::new(RefCell::new(
                    nux_ore_metal::ore_cmd::ore_command_buffer::OreCommandBuffer::default(),
                ));
                let identity = stream.borrow().recorderIdentity();
                nux_ore_metal::cmd::live_recorder_registry::register_recorder(identity);
                Self { stream, identity }
            }
            fn take_destroyed_handles(&self) -> Vec<u32> {
                let q = self.stream.borrow().destroyQueue().upgrade().unwrap();
                let mut guard = q.lock().unwrap();
                guard.drain(..).map(|d| d.handle).collect()
            }
        }
        impl Drop for RegisteredStream {
            fn drop(&mut self) {
                nux_ore_metal::cmd::live_recorder_registry::unregister_recorder(self.identity);
            }
        }

        struct HookSpyOre {
            base: Context,
            recording: bool,
            stats: Rc<RefCell<HookSpyStats>>,
            stream: nux_ore_metal::ore_cmd::ore_command_buffer::SharedOreCommandBuffer,
        }
        impl HookSpyOre {
            fn alloc(&self) -> u32 {
                let mut s = self.stats.borrow_mut();
                s.next_id += 1;
                s.next_id
            }
            fn make_dummy_view(&mut self, w: u32, h: u32, record_canvas_ids: bool) -> Option<AnyResourceHandle> {
                let tex = self.makeTexture(&TextureDesc {
                    width: w.max(1),
                    height: h.max(1),
                    depthOrArrayLayers: 1,
                    format: TextureFormat::rgba8unorm,
                    renderTarget: true,
                    numMipmaps: 1,
                    sampleCount: 1,
                    ..TextureDesc::default()
                })?;
                if record_canvas_ids {
                    self.stats.borrow_mut().last_canvas_tex_id = ore_resource_key(&tex).deferred_handle;
                }
                let view = self.makeTextureViewImpl(&TextureViewDesc {
                    texture: Some(&tex),
                    dimension: TextureViewDimension::texture2D,
                    aspect: TextureAspect::all,
                    baseMipLevel: 0,
                    mipCount: 1,
                    baseLayer: 0,
                    layerCount: 1,
                })?;
                if record_canvas_ids {
                    self.stats.borrow_mut().last_canvas_view_id = ore_resource_key(&view).deferred_handle;
                }
                Some(view)
            }
        }
        #[allow(non_snake_case)]
        impl ContextApi for HookSpyOre {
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
            fn setLastError(&self, msg: &str) {
                self.base.setLastError(msg);
            }
            fn isRecording(&self) -> bool {
                self.recording
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredBuffer::new(id, 1, None, None, desc.size, desc.usage),
                    )
                    .erase(),
                )
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new_texture(
                        None,
                        DeferredTexture::new(id, 1, Some(&self.stream), None, desc),
                    )
                    .erase(),
                )
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredTextureView::new(
                            id,
                            1,
                            Some(&self.stream),
                            None,
                            desc.texture.cloned(),
                            desc,
                        ),
                    )
                    .erase(),
                )
            }
            fn makeSampler(&mut self, _: &SamplerDesc) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(ResourceHandle::new(None, DeferredSampler::new(id, 1, None, None)).erase())
            }
            fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                let mut m = DeferredShaderModule::new(id, 1, None, None);
                if desc.bindingMapBytes.is_some() && desc.bindingMapSize > 0 {
                    m.base.applyBindingMapFromDesc(desc);
                }
                Some(ResourceHandle::new(None, m).erase())
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                Some(
                    ResourceHandle::new(None, DeferredBindGroupLayout::new(id, 1, None, None, desc))
                        .erase(),
                )
            }
            fn makePipeline(
                &mut self,
                desc: &PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                DeferredPipeline::new(id, 1, None, None, desc)
                    .map(|p| ResourceHandle::new(None, p).erase())
            }
            fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                let id = self.alloc();
                {
                    let mut s = self.stats.borrow_mut();
                    if desc.label == Some("nux.group1") {
                        s.bg1_allocs += 1;
                    } else {
                        s.bg0_allocs += 1;
                        s.last_bg0_id = id;
                        s.last_bg0_tex0_id = desc
                            .textures
                            .first()
                            .and_then(|t| t.view)
                            .map_or(0, |v| ore_resource_key(v).deferred_handle);
                    }
                }
                Some(
                    ResourceHandle::new(
                        None,
                        DeferredBindGroup::new(id, 1, Some(&self.stream), None, desc),
                    )
                    .erase(),
                )
            }
            fn beginRenderPass(
                &mut self,
                _: &RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                Some(Box::new(CountingPass {
                    draws: Rc::clone(&self.stats.borrow().draws),
                }))
            }
            fn beginFrame(&mut self, _: &FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            fn recordWrapCanvasImage(&mut self, info: CanvasTextureInfo) -> Option<AnyResourceHandle> {
                if self.stats.borrow().fail_canvas_wrap_width == Some(info.width) {
                    return None;
                }
                self.stats.borrow_mut().wrap_canvas += 1;
                self.make_dummy_view(info.width, info.height, true)
            }
            fn recordWrapImageView(
                &mut self,
                id: u32,
                width: u32,
                height: u32,
            ) -> Option<AnyResourceHandle> {
                if self.stats.borrow().fail_image_wrap_id == Some(id) {
                    return None;
                }
                self.stats.borrow_mut().wrap_image += 1;
                self.make_dummy_view(width, height, false)
            }
            fn recordWrapForeignImageView(
                &mut self,
                info: CanvasImageInfo,
            ) -> Option<AnyResourceHandle> {
                self.stats.borrow_mut().wrap_foreign += 1;
                self.make_dummy_view(info.width, info.height, false)
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasSampleView(
                &mut self,
                info: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                self.stats.borrow_mut().wrap_canvas += 1;
                self.make_dummy_view(info.width, info.height, true)
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTextureInfo(
                &mut self,
                info: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                self.stats.borrow_mut().wrap_canvas_color += 1;
                self.make_dummy_view(info.width, info.height, false)
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
                None
            }
            #[allow(unsafe_code)]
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

        #[derive(Clone)]
        struct StubUserImage {
            identity: usize,
            deferred_id: Option<u32>,
            deferred_gen: Option<u32>,
            immutable: bool,
            w: u32,
            h: u32,
            size_state: crate::RenderImageSizeState,
        }
        impl RenderImage for StubUserImage {
            fn image_size_state(&self) -> &crate::RenderImageSizeState {
                &self.size_state
            }
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
            fn retain_image(&self) -> Rc<dyn RenderImage> {
                Rc::new(self.clone())
            }
            fn image_identity(&self) -> usize {
                self.identity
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
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
        }

        struct StubCanvas {
            w: u32,
            h: u32,
            img: Rc<dyn RenderImage>,
        }
        impl crate::RenderCanvas for StubCanvas {
            fn width(&self) -> u32 {
                self.w
            }
            fn height(&self) -> u32 {
                self.h
            }
            fn is_backed(&self) -> bool {
                true
            }
            fn render_image(&self) -> Rc<dyn RenderImage> {
                Rc::clone(&self.img)
            }
            fn begin_frame_with_mode(
                &mut self,
                _: crate::ColorInt,
                _: crate::RenderCanvasFrameMode,
            ) -> Result<Box<dyn crate::RenderCanvasFrame>, crate::RenderCanvasError> {
                Err(crate::RenderCanvasError::unsupported())
            }
        }

        fn make_canvas(w: u32, h: u32, id: usize) -> RenderCanvasHandle {
            let img: Rc<dyn RenderImage> = Rc::new(StubUserImage {
                identity: id,
                deferred_id: None,
                deferred_gen: None,
                immutable: false,
                w,
                h,
                size_state: crate::RenderImageSizeState::default(),
            });
            Rc::new(RefCell::new(Box::new(StubCanvas { w, h, img })))
        }

        struct TokenHost {
            token: Rc<RefCell<Option<Arc<DeferredFrameCommitToken>>>>,
        }
        impl crate::DeferredCanvasHost for TokenHost {
            fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
                Some(make_canvas(w, h, 999))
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
                _: crate::ColorInt,
            ) -> Option<Box<dyn crate::Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
            fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
                self.token.borrow().clone()
            }
        }

        struct EphemeralOreWrapper {
            base: Context,
            inner: OreContextHandle,
        }
        #[allow(non_snake_case)]
        impl ContextApi for EphemeralOreWrapper {
            fn contextBase(&self) -> &Context {
                &self.base
            }
            fn inlineReplayContext(&self) -> Option<WeakOreContextHandle> {
                Some(Rc::downgrade(&self.inner))
            }
            fn features(&self) -> Features {
                self.inner.borrow().features()
            }
            fn lastError(&self) -> String {
                self.inner.borrow().lastError()
            }
            fn clearLastError(&self) {
                self.inner.borrow().clearLastError();
            }
            fn setLastError(&self, msg: &str) {
                self.inner.borrow().setLastError(msg);
            }
            fn isRecording(&self) -> bool {
                self.inner.borrow().isRecording()
            }
            fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeBuffer(desc)
            }
            fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeTexture(desc)
            }
            fn makeTextureViewImpl(
                &mut self,
                desc: &TextureViewDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeTextureViewImpl(desc)
            }
            fn makeSampler(&mut self, desc: &SamplerDesc) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeSampler(desc)
            }
            fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeShaderModule(desc)
            }
            fn makeBindGroupLayout(
                &mut self,
                desc: &BindGroupLayoutDesc<'_>,
            ) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeBindGroupLayout(desc)
            }
            fn makePipeline(
                &mut self,
                desc: &PipelineDesc<'_>,
                err: Option<&mut String>,
            ) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makePipeline(desc, err)
            }
            fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().makeBindGroup(desc)
            }
            fn beginRenderPass(
                &mut self,
                desc: &RenderPassDesc<'_>,
                err: Option<&mut String>,
            ) -> Option<Box<dyn RenderPassApi>> {
                self.inner.borrow_mut().beginRenderPass(desc, err)
            }
            fn beginFrame(&mut self, desc: &FrameDescriptor) {
                self.inner.borrow_mut().beginFrame(desc);
            }
            fn endFrame(&mut self) {
                self.inner.borrow_mut().endFrame();
            }
            fn waitForGPU(&mut self) {
                self.inner.borrow_mut().waitForGPU();
            }
            fn recordWrapCanvasImage(&mut self, info: CanvasTextureInfo) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().recordWrapCanvasImage(info)
            }
            fn recordWrapImageView(
                &mut self,
                id: u32,
                width: u32,
                height: u32,
            ) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().recordWrapImageView(id, width, height)
            }
            fn recordWrapForeignImageView(
                &mut self,
                info: CanvasImageInfo,
            ) -> Option<AnyResourceHandle> {
                self.inner.borrow_mut().recordWrapForeignImageView(info)
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasSampleView(
                &mut self,
                info: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                unsafe { self.inner.borrow_mut().wrapCanvasSampleView(info) }
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTextureInfo(
                &mut self,
                info: CanvasTextureInfo,
            ) -> Option<AnyResourceHandle> {
                unsafe { self.inner.borrow_mut().wrapCanvasTextureInfo(info) }
            }
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(&mut self, ptr: *mut c_void) -> Option<AnyResourceHandle> {
                unsafe { self.inner.borrow_mut().wrapCanvasTexture(ptr) }
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                ptr: *mut c_void,
                w: u32,
                h: u32,
            ) -> Option<AnyResourceHandle> {
                unsafe { self.inner.borrow_mut().wrapRiveTexture(ptr, w, h) }
            }
            fn shaderTarget(&self) -> ShaderTarget {
                self.inner.borrow().shaderTarget()
            }
        }

        struct TestFactory {
            inner: crate::NullFactory,
            ore: OreContextHandle,
            host: crate::DeferredCanvasHostHandle,
            next_canvas_id: usize,
            ephemeral_ore: bool,
            frame_id: Option<u64>,
        }
        impl Factory for TestFactory {
            fn render_frame_id(&self) -> Option<u64> {
                self.frame_id
            }
            fn make_render_buffer(
                &mut self,
                t: crate::RenderBufferType,
                f: crate::RenderBufferFlags,
                sz: usize,
            ) -> Box<dyn crate::RenderBuffer> {
                self.inner.make_render_buffer(t, f, sz)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                colors: &[crate::ColorInt],
                stops: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner
                    .make_linear_gradient(sx, sy, ex, ey, colors, stops)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                colors: &[crate::ColorInt],
                stops: &[f32],
            ) -> Box<dyn crate::RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, colors, stops)
            }
            fn make_render_path(
                &mut self,
                raw: crate::RawPath,
                rule: crate::FillRule,
            ) -> Box<dyn crate::RenderPath> {
                self.inner.make_render_path(raw, rule)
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
            ) -> Result<Box<dyn RenderImage>, crate::ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
            fn make_deferred_render_canvas(
                &mut self,
                width: u32,
                height: u32,
            ) -> Result<Box<dyn crate::RenderCanvas>, crate::RenderCanvasError> {
                self.next_canvas_id += 1;
                let id = self.next_canvas_id;
                let img: Rc<dyn RenderImage> = Rc::new(StubUserImage {
                    identity: id,
                    deferred_id: None,
                    deferred_gen: None,
                    immutable: false,
                    w: width,
                    h: height,
                    size_state: crate::RenderImageSizeState::default(),
                });
                Ok(Box::new(StubCanvas {
                    w: width,
                    h: height,
                    img,
                }))
            }
            fn ore(&mut self) -> Option<OreContextHandle> {
                if self.ephemeral_ore {
                    let base = nux_ore_metal::share_context_backend_base(
                        self.ore.borrow().contextBase(),
                    );
                    Some(Rc::new(RefCell::new(EphemeralOreWrapper {
                        base,
                        inner: Rc::clone(&self.ore),
                    })))
                } else {
                    Some(Rc::clone(&self.ore))
                }
            }
            fn canvas_content_host(&mut self) -> Option<crate::DeferredCanvasHostHandle> {
                Some(Rc::clone(&self.host))
            }
            fn deferred_canvas_host(&mut self) -> Option<crate::DeferredCanvasHostHandle> {
                Some(Rc::clone(&self.host))
            }
        }

        // Helper to build a WGSL RSTB v4 artifact with explicit Group 0 & Group 1 bindings.
        let build_rstb = |entries_meta: &[(u8, &str)],
                          bmap_entries: &[(u8, u32, u8, u8, u16, u16)],
                          iface: &ShaderInterface|
         -> Vec<u8> {
            let nxif = crate::encode_shader_interface(iface).unwrap();
            let mut wgsl_container = Vec::new();
            wgsl_container.push(entries_meta.len() as u8);
            for &(stage, name) in entries_meta {
                wgsl_container.push(stage);
                wgsl_container.extend_from_slice(&(name.len() as u16).to_le_bytes());
                wgsl_container.extend_from_slice(name.as_bytes());
                wgsl_container.extend_from_slice(&(name.len() as u16).to_le_bytes());
                wgsl_container.extend_from_slice(name.as_bytes());
            }
            let src = b"// hook bg cache test";
            wgsl_container.extend_from_slice(&(src.len() as u32).to_le_bytes());
            wgsl_container.extend_from_slice(src);

            // Rive BindingMap v3 header (12 bytes) + 18-byte entries.
            let mut bmap = Vec::with_capacity(12 + bmap_entries.len() * 18);
            bmap.extend_from_slice(&[3u8, 2u8, 18u8, 0u8]);
            bmap.extend_from_slice(&(bmap_entries.len() as u32).to_le_bytes());
            bmap.extend_from_slice(&[0u8, 0, 0, 0]);
            for &(group, binding, kind, vis, native_vs, native_fs) in bmap_entries {
                let backend_space = match kind {
                    3 => 1u8,
                    5 => 2u8,
                    _ => 0u8,
                };
                let (view_dim, sample_type) = if kind == 3 { (2u8, 1u8) } else { (0u8, 0u8) };
                bmap.push(group);
                bmap.push(binding as u8);
                bmap.push(kind);
                bmap.push(vis);
                bmap.push(backend_space);
                bmap.extend_from_slice(&native_vs.to_le_bytes());
                bmap.extend_from_slice(&native_fs.to_le_bytes());
                bmap.extend_from_slice(&u16::MAX.to_le_bytes()); // native_cs = absent
                bmap.push(view_dim);
                bmap.push(sample_type);
                bmap.push(0); // multisampled
                bmap.extend_from_slice(&0u32.to_le_bytes()); // min_binding_size
            }

            let variants: &[(u8, &[u8])] = &[
                (WGSL_SOURCE_TARGET, wgsl_container.as_slice()),
                (WGSL_BINDING_MAP_TARGET, bmap.as_slice()),
            ];
            let sections: &[(u8, &[u8])] = &[(crate::NUX_INTERFACE_SECTION, nxif.as_slice())];
            let mut out = vec![0u8];
            out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            out.extend_from_slice(&crate::shader_asset::RSTB_VERSION.to_le_bytes());
            out.push(variants.len() as u8);
            out.push(sections.len() as u8);
            let mut offset = 0u32;
            for &(target, blob) in variants {
                out.push(target);
                out.extend_from_slice(&offset.to_le_bytes());
                out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
                offset = offset.saturating_add(blob.len() as u32);
            }
            for &(sect_tag, payload) in sections {
                out.push(sect_tag);
                out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
                out.extend_from_slice(payload);
            }
            for &(_, blob) in variants {
                out.extend_from_slice(blob);
            }
            out
        };

        // BindingMap kinds: 0=UBO, 3=SampledTexture, 5=Sampler; vis=3 (VS|FS).
        let g0_and_g1_bmap: &[(u8, u32, u8, u8, u16, u16)] = &[
            (0, 0, 0, 3, 0, 0), // Group 0 binding 0: NuxFrame UBO
            (0, 1, 3, 2, u16::MAX, 1), // Group 0 binding 1: nux_layer / nux_prev texture
            (0, 2, 5, 2, u16::MAX, 2), // Group 0 binding 2: linear sampler
            (1, 0, 0, 3, 0, 0), // Group 1 binding 0: Inputs UBO
            (1, 1, 3, 2, u16::MAX, 1), // Group 1 binding 1: user texture
            (1, 9, 5, 2, u16::MAX, 9), // Group 1 binding 9: user sampler
        ];
        let layer_iface = ShaderInterface {
            hook_kind: ShaderHookKind::LayerEffect,
            geometry: ShaderGeometryKind::Quad,
            reads: crate::ShaderReadFlags {
                uses_layer: true,
                uses_prev: false,
                ..crate::ShaderReadFlags::default()
            },
            ubo_size: 16,
            fields: Vec::new(),
            textures: vec![crate::TextureSlot {
                name: "tex0".to_owned(),
                group: 1,
                binding: 1,
                sampled: true,
            }],
            passes: Vec::new(),
            material_flags: crate::Material3dFlags::default(),
        };
        let layer_rstb = build_rstb(&[(0, "vs_main"), (1, "fs_main")], g0_and_g1_bmap, &layer_iface);

        let drop_stream = RegisteredStream::new();
        let stats = Rc::new(RefCell::new(HookSpyStats::default()));
        let ore: OreContextHandle = Rc::new(RefCell::new(HookSpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            recording: true,
            stats: Rc::clone(&stats),
            stream: Rc::clone(&drop_stream.stream),
        }));
        let token_slot: Rc<RefCell<Option<Arc<DeferredFrameCommitToken>>>> =
            Rc::new(RefCell::new(None));
        let host: crate::DeferredCanvasHostHandle = Rc::new(RefCell::new(TokenHost {
            token: Rc::clone(&token_slot),
        }));
        let mut factory = TestFactory {
            inner: crate::NullFactory,
            ore: Rc::clone(&ore),
            host,
            next_canvas_id: 100,
            ephemeral_ore: false,
            frame_id: None,
        };
        let mut cache = ShaderHookGpuCache::new();
        let mut state = ShaderHookSurfaceState::default();
        let layer_canvas = make_canvas(128, 128, 5001);
        let imm_img = StubUserImage {
            identity: 0xAA01,
            deferred_id: Some(7),
            deferred_gen: Some(1),
            immutable: true,
            w: 64,
            h: 64,
            size_state: crate::RenderImageSizeState::default(),
        };
        let ubo_bytes = [0u8; 16];

        let run_layer = |cache: &mut ShaderHookGpuCache,
                         factory: &mut TestFactory,
                         state: &mut ShaderHookSurfaceState,
                         lc: &RenderCanvasHandle,
                         img: &StubUserImage| {
            let user_tex = [ShaderHookTextureBinding {
                binding: 1,
                image: img,
            }];
            let params = ShaderHookPassParams {
                asset_id: 1,
                artifact_bytes: &layer_rstb,
                provenance: None,
                interface: &layer_iface,
                frame: NuxFrameUniforms::default(),
                inputs_ubo: &ubo_bytes,
                geometry: ShaderHookDrawGeometry::Quad,
                paint_vertices: None,
                width: 128,
                height: 128,
                has_feedback: false,
                depth: false,
                layer_canvas: Some(lc),
                user_textures: &user_tex,
                scissor_rect: None,
                allow_capacity_reuse: false,
                allow_user_texture_cache: true,
            };
            cache
                .execute_pass(factory, state, &params)
                .expect("execute_pass")
                .expect("output canvas")
        };

        // 1. Abandoned Frame 0 (tok0 stays false) -> Frame 1 MUST rebuild Group 0 & Group 1!
        let tok0 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok0));
        let _ = run_layer(&mut cache, &mut factory, &mut state, &layer_canvas, &imm_img);
        assert_eq!(
            Rc::strong_count(&layer_canvas),
            1,
            "ShaderHookSurfaceState must never hold strong Rc to pooled layer_canvas"
        );
        assert_eq!(stats.borrow().bg0_allocs, 1);
        assert_eq!(stats.borrow().bg1_allocs, 1);
        assert_eq!(stats.borrow().wrap_canvas, 1);
        assert_eq!(stats.borrow().wrap_image, 1);

        let tok1 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok1));
        let _ = run_layer(&mut cache, &mut factory, &mut state, &layer_canvas, &imm_img);
        assert_eq!(stats.borrow().bg0_allocs, 2, "abandoned f0 must rebuild bg0");
        assert_eq!(stats.borrow().bg1_allocs, 2, "abandoned f0 must rebuild bg1");
        assert_eq!(stats.borrow().wrap_canvas, 2, "abandoned f0 must re-wrap layer_canvas");
        assert_eq!(stats.borrow().wrap_image, 2, "abandoned f0 must re-wrap user image");

        // 2. Commit Frame 1 (`tok1 = true`) -> warm Frames 2..4 hit BOTH Group 0 AND Group 1
        //    with ZERO wraps and ZERO BindGroup allocations!
        tok1.mark_committed();
        for _ in 0..3 {
            let tok_w = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_w));
            let _ = run_layer(&mut cache, &mut factory, &mut state, &layer_canvas, &imm_img);
            tok_w.mark_committed();
            assert_eq!(Rc::strong_count(&layer_canvas), 1);
        }
        assert_eq!(
            stats.borrow().bg0_allocs,
            2,
            "warm LayerEffect frames must allocate 0 Group 0 BindGroups"
        );
        assert_eq!(
            stats.borrow().bg1_allocs,
            2,
            "warm LayerEffect frames must allocate 0 Group 1 BindGroups"
        );
        assert_eq!(stats.borrow().wrap_canvas, 2);
        assert_eq!(stats.borrow().wrap_image, 2);

        // 3. Generation bump on same `(image_identity, deferred_id)` invalidates Group 1 cleanly!
        let mut imm_img_gen2 = imm_img.clone();
        imm_img_gen2.deferred_gen = Some(2);
        let tok_gen2 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_gen2));
        let _ = run_layer(&mut cache, &mut factory, &mut state, &layer_canvas, &imm_img_gen2);
        tok_gen2.mark_committed();
        assert_eq!(stats.borrow().bg0_allocs, 2, "Group 0 still hits");
        assert_eq!(stats.borrow().bg1_allocs, 3, "generation bump must rebuild Group 1");
        assert_eq!(stats.borrow().wrap_image, 3);

        // 4. Mutable (`!has_immutable_content()`) deferred texture MUST NEVER cache Group 1!
        let mut_img = StubUserImage {
            identity: 0xBB02,
            deferred_id: None,
            deferred_gen: None,
            immutable: false,
            w: 64,
            h: 64,
            size_state: crate::RenderImageSizeState::default(),
        };
        for _ in 0..2 {
            let tok_m = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_m));
            let _ = run_layer(&mut cache, &mut factory, &mut state, &layer_canvas, &mut_img);
            tok_m.mark_committed();
        }
        assert_eq!(stats.borrow().bg0_allocs, 2, "Group 0 still hits");
        assert_eq!(stats.borrow().bg1_allocs, 5, "mutable deferred user image must never cache bg1");
        assert_eq!(stats.borrow().wrap_foreign, 2);
        assert!(
            state
                .cached_group1
                .iter()
                .all(|e| e._retained_images.is_empty()),
            "switching to mutable texture must drop image-retaining Group 1 entries"
        );

        // 5. Ping-pong feedback shader (`has_feedback = true`): after 3 warmup frames
        //    (fallback, prev=A, prev=B), steady-state frames hit cached Group 0 with 0 BGs!
        let fb_iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: crate::ShaderReadFlags {
                uses_layer: false,
                uses_prev: true,
                ..crate::ShaderReadFlags::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: crate::Material3dFlags::default(),
        };
        let fb_bmap: &[(u8, u32, u8, u8, u16, u16)] = &[
            (0, 0, 0, 3, 0, 0),
            (0, 1, 3, 2, u16::MAX, 1),
            (0, 2, 5, 2, u16::MAX, 2),
        ];
        let fb_rstb = build_rstb(&[(0, "vs_main"), (1, "fs_main")], fb_bmap, &fb_iface);
        let mut fb_state = ShaderHookSurfaceState::default();
        let bg0_before_fb = stats.borrow().bg0_allocs;
        for frame_idx in 0..7usize {
            let tok_fb = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_fb));
            let params = ShaderHookPassParams {
                asset_id: 2,
                artifact_bytes: &fb_rstb,
                provenance: None,
                interface: &fb_iface,
                frame: NuxFrameUniforms::default(),
                inputs_ubo: &[],
                geometry: ShaderHookDrawGeometry::Quad,
                paint_vertices: None,
                width: 64,
                height: 64,
                has_feedback: true,
                depth: false,
                layer_canvas: None,
                user_textures: &[],
                scissor_rect: None,
                allow_capacity_reuse: false,
                allow_user_texture_cache: true,
            };
            let _ = cache
                .execute_pass(&mut factory, &mut fb_state, &params)
                .expect("feedback pass")
                .expect("feedback canvas");
            tok_fb.mark_committed();
            if frame_idx == 2 {
                assert_eq!(
                    stats.borrow().bg0_allocs - bg0_before_fb,
                    3,
                    "feedback warmup uses 3 Group 0 BGs (fallback, ping A, ping B)"
                );
            }
        }
        assert_eq!(
            stats.borrow().bg0_allocs - bg0_before_fb,
            3,
            "steady-state ping-pong feedback frames 3..6 must allocate 0 new BindGroups"
        );

        // 6. Multi-pass `@pass` shader (blur_a -> composite reading blur_a): warm frames hit 0 BGs!
        let mp_iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: crate::ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: vec![
                ShaderPassSpec {
                    name: "pass_a".to_owned(),
                    entry_point: "fs_pass_a".to_owned(),
                    scale: 1.0,
                    reads: Vec::new(),
                },
                ShaderPassSpec {
                    name: "final".to_owned(),
                    entry_point: "fs_final".to_owned(),
                    scale: 1.0,
                    reads: vec!["pass_a".to_owned()],
                },
            ],
            material_flags: crate::Material3dFlags::default(),
        };
        let mp_rstb = build_rstb(
            &[(0, "vs_main"), (1, "fs_pass_a"), (1, "fs_final")],
            fb_bmap,
            &mp_iface,
        );
        let mut mp_state = ShaderHookSurfaceState::default();
        let bg0_before_mp = stats.borrow().bg0_allocs;
        for frame_idx in 0..4usize {
            let tok_mp = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_mp));
            let params = ShaderHookPassParams {
                asset_id: 3,
                artifact_bytes: &mp_rstb,
                provenance: None,
                interface: &mp_iface,
                frame: NuxFrameUniforms::default(),
                inputs_ubo: &[],
                geometry: ShaderHookDrawGeometry::Quad,
                paint_vertices: None,
                width: 64,
                height: 64,
                has_feedback: false,
                depth: false,
                layer_canvas: None,
                user_textures: &[],
                scissor_rect: None,
                allow_capacity_reuse: false,
                allow_user_texture_cache: true,
            };
            let _ = cache
                .execute_pass(&mut factory, &mut mp_state, &params)
                .expect("multipass")
                .expect("multipass out");
            tok_mp.mark_committed();
            if frame_idx == 0 {
                assert_eq!(
                    stats.borrow().bg0_allocs - bg0_before_mp,
                    2,
                    "2-pass shader builds 2 Group 0 BGs on cold frame 0"
                );
            }
        }
        assert_eq!(
            stats.borrow().bg0_allocs - bg0_before_mp,
            2,
            "warm multi-pass frames must allocate 0 new BindGroups"
        );

        // 6b. Multi-pass `@pass` shader with a mutable/live-video user texture sampled in
        //     BOTH passes: wraps the foreign user image only ONCE per `execute_pass` (not
        //     once per pass!) and retains zero cross-frame Group 1 entries.
        let mp_user_iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: crate::ShaderReadFlags::default(),
            ubo_size: 16,
            fields: Vec::new(),
            textures: vec![crate::TextureSlot {
                name: "vid0".to_owned(),
                group: 1,
                binding: 1,
                sampled: true,
            }],
            passes: vec![
                ShaderPassSpec {
                    name: "pass_a".to_owned(),
                    entry_point: "fs_pass_a".to_owned(),
                    scale: 1.0,
                    reads: Vec::new(),
                },
                ShaderPassSpec {
                    name: "final".to_owned(),
                    entry_point: "fs_final".to_owned(),
                    scale: 1.0,
                    reads: vec!["pass_a".to_owned()],
                },
            ],
            material_flags: crate::Material3dFlags::default(),
        };
        let mp_user_rstb = build_rstb(
            &[(0, "vs_main"), (1, "fs_pass_a"), (1, "fs_final")],
            g0_and_g1_bmap,
            &mp_user_iface,
        );
        let mut mp_user_state = ShaderHookSurfaceState::default();
        let foreign_before_mp = stats.borrow().wrap_foreign;
        let bg1_before_mp = stats.borrow().bg1_allocs;
        for _ in 0..2 {
            let tok_mpu = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok_mpu));
            let user_tex = [ShaderHookTextureBinding {
                binding: 1,
                image: &mut_img,
            }];
            let params = ShaderHookPassParams {
                asset_id: 4,
                artifact_bytes: &mp_user_rstb,
                provenance: None,
                interface: &mp_user_iface,
                frame: NuxFrameUniforms::default(),
                inputs_ubo: &ubo_bytes,
                geometry: ShaderHookDrawGeometry::Quad,
                paint_vertices: None,
                width: 64,
                height: 64,
                has_feedback: false,
                depth: false,
                layer_canvas: None,
                user_textures: &user_tex,
                scissor_rect: None,
                allow_capacity_reuse: false,
                allow_user_texture_cache: true,
            };
            let _ = cache
                .execute_pass(&mut factory, &mut mp_user_state, &params)
                .expect("multipass uncached user tex")
                .expect("out");
            tok_mpu.mark_committed();
            assert!(
                mp_user_state.cached_group1.is_empty(),
                "mutable multi-pass user texture must retain zero cross-frame Group 1 entries"
            );
        }
        assert_eq!(
            stats.borrow().wrap_foreign - foreign_before_mp,
            2,
            "2-pass shader sharing a mutable user texture must wrap it once per frame (2 total across 2 frames, not 4)"
        );
        assert_eq!(
            stats.borrow().bg1_allocs - bg1_before_mp,
            4,
            "uncached Group 1 bind groups still rebuild for each pass"
        );

        // 7. Culled/idle surface eviction safety: dropping a pooled `layer_canvas` while its
        //    caching `ShaderHookSurfaceState` is culled (never re-executed) MUST release the
        //    retained BindGroup -> TextureView -> native Texture immediately on sweep AND on
        //    sibling surface execution in the next frame!
        let mut culled_state = ShaderHookSurfaceState::default();
        let culled_layer = make_canvas(128, 128, 5501);
        let tok_c0 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_c0));
        let _ = run_layer(&mut cache, &mut factory, &mut culled_state, &culled_layer, &imm_img);
        tok_c0.mark_committed();
        let (culled_bg0_id, culled_view_id, culled_tex_id) = {
            let s = stats.borrow();
            (s.last_bg0_id, s.last_canvas_view_id, s.last_canvas_tex_id)
        };
        let _ = drop_stream.take_destroyed_handles();
        drop(culled_layer);
        // Native backing stays alive until swept, then drops in consumer-before-producer order!
        sweep_dead_canvas_bind_groups(&ore);
        let destroyed = drop_stream.take_destroyed_handles();
        let bg_pos = destroyed.iter().position(|&h| h == culled_bg0_id);
        let view_pos = destroyed.iter().position(|&h| h == culled_view_id);
        let tex_pos = destroyed.iter().position(|&h| h == culled_tex_id);
        assert!(
            bg_pos.is_some() && view_pos.is_some() && tex_pos.is_some(),
            "sweep_dead_canvas_bind_groups must immediately release culled surface bg/view/tex; destroyed={destroyed:?}"
        );
        assert!(
            bg_pos.unwrap() < view_pos.unwrap() && view_pos.unwrap() < tex_pos.unwrap(),
            "dead-canvas sweep must drop BindGroup -> TextureView -> Texture in consumer-before-producer order; destroyed={destroyed:?}"
        );
        assert!(culled_state.group0_cache.borrow().cached_group0.is_empty());
        assert!(culled_state.group0_cache.borrow().cached_canvas_views.is_empty());

        // Also verify automatic sweep when a DIFFERENT sibling surface executes on the next frame!
        let culled_layer2 = make_canvas(128, 128, 5502);
        let tok_c1 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_c1));
        let _ = run_layer(&mut cache, &mut factory, &mut culled_state, &culled_layer2, &imm_img);
        tok_c1.mark_committed();
        let (culled_bg0_id2, culled_view_id2, culled_tex_id2) = {
            let s = stats.borrow();
            (s.last_bg0_id, s.last_canvas_view_id, s.last_canvas_tex_id)
        };
        let _ = drop_stream.take_destroyed_handles();
        drop(culled_layer2);
        // Sibling `state` executes on a new frame token; `culled_state` is never touched!
        let tok_sibling = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_sibling));
        let _ = run_layer(&mut cache, &mut factory, &mut state, &layer_canvas, &imm_img);
        tok_sibling.mark_committed();
        let destroyed2 = drop_stream.take_destroyed_handles();
        assert!(
            destroyed2.contains(&culled_bg0_id2)
                && destroyed2.contains(&culled_view_id2)
                && destroyed2.contains(&culled_tex_id2),
            "sibling surface executing on next frame must auto-sweep culled surface's dead canvas backing"
        );

        // 8. Strict LRU bounds under 30-canvas churn + clean teardown via `release_targets()`!
        let mut live_layers = Vec::new();
        for i in 0..30usize {
            let lc = make_canvas(128, 128, 6000 + i);
            let tok = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok));
            let _ = run_layer(&mut cache, &mut factory, &mut state, &lc, &imm_img);
            tok.mark_committed();
            live_layers.push(lc);
            assert!(state.group0_cache.borrow().cached_canvas_views.len() <= MAX_CACHED_HOOK_CANVAS_VIEWS);
            assert!(state.group0_cache.borrow().cached_group0.len() <= MAX_CACHED_GROUP0_ENTRIES);
            assert!(state.cached_group1.len() <= MAX_CACHED_GROUP1_ENTRIES);
        }
        state.clear_user_texture_bind_groups();
        assert!(
            state
                .cached_group1
                .iter()
                .all(|e| e._retained_images.is_empty())
        );
        state.release_targets();
        assert!(state.group0_cache.borrow().cached_group0.is_empty());
        assert!(state.cached_group1.is_empty());
        assert!(state.group0_cache.borrow().cached_canvas_views.is_empty());
        assert!(!state.has_retained_targets());

        // 9. Immediate backend with ephemeral ORE wrappers (`OwnedContext` pattern returning a
        //    fresh wrapper Rc per `factory.ore()` call with stable `inlineReplayContext()`) AND
        //    per-factory `render_frame_id()` clock (independent of frozen global artboard frame id):
        //    - Feedback history (`prev_valid`) and Group 0 BindGroups MUST survive across wrappers!
        //    - Advancing `factory.render_frame_id()` auto-sweeps culled surfaces even when global
        //      `artboard_draw_frame_id()` is nonzero and unchanged!
        //    - `cache.sweep_dead_canvas_caches()` works after all ephemeral wrappers drop!
        crate::increment_artboard_draw_frame_id();
        let imm_stream = RegisteredStream::new();
        let imm_stats = Rc::new(RefCell::new(HookSpyStats::default()));
        let imm_ore: OreContextHandle = Rc::new(RefCell::new(HookSpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            recording: false,
            stats: Rc::clone(&imm_stats),
            stream: Rc::clone(&imm_stream.stream),
        }));
        let imm_token_slot: Rc<RefCell<Option<Arc<DeferredFrameCommitToken>>>> =
            Rc::new(RefCell::new(None));
        let imm_host: crate::DeferredCanvasHostHandle = Rc::new(RefCell::new(TokenHost {
            token: Rc::clone(&imm_token_slot),
        }));
        let mut imm_factory = TestFactory {
            inner: crate::NullFactory,
            ore: Rc::clone(&imm_ore),
            host: imm_host,
            next_canvas_id: 900,
            ephemeral_ore: true,
            frame_id: Some(1),
        };
        let mut imm_cache = ShaderHookGpuCache::new();
        let mut imm_fb_state = ShaderHookSurfaceState::default();
        for frame_idx in 0..5u64 {
            imm_factory.frame_id = Some(frame_idx + 1);
            let params = ShaderHookPassParams {
                asset_id: 20,
                artifact_bytes: &fb_rstb,
                provenance: None,
                interface: &fb_iface,
                frame: NuxFrameUniforms::default(),
                inputs_ubo: &[],
                geometry: ShaderHookDrawGeometry::Quad,
                paint_vertices: None,
                width: 64,
                height: 64,
                has_feedback: true,
                depth: false,
                layer_canvas: None,
                user_textures: &[],
                scissor_rect: None,
                allow_capacity_reuse: false,
                allow_user_texture_cache: true,
            };
            let _ = imm_cache
                .execute_pass(&mut imm_factory, &mut imm_fb_state, &params)
                .expect("ephemeral feedback")
                .expect("out");
            assert!(
                imm_fb_state.prev_valid,
                "feedback prev_valid must be preserved across ephemeral ORE wrappers"
            );
            if frame_idx == 2 {
                assert_eq!(
                    imm_stats.borrow().bg0_allocs,
                    3,
                    "ephemeral wrapper feedback warmup uses 3 Group 0 BGs"
                );
            }
        }
        assert_eq!(
            imm_stats.borrow().bg0_allocs,
            3,
            "ephemeral ORE wrappers must NOT discard feedback targets or Group 0 BindGroups"
        );

        // Culled LayerEffect surface on frame 10 -> drop pooled canvas -> frame 11 sibling
        // auto-sweeps using `factory.render_frame_id()` (despite frozen global artboard counter)!
        let mut imm_culled = ShaderHookSurfaceState::default();
        let imm_layer_a = make_canvas(64, 64, 9101);
        imm_factory.frame_id = Some(10);
        let _ = run_layer(&mut imm_cache, &mut imm_factory, &mut imm_culled, &imm_layer_a, &imm_img);
        let (imm_bg0_a, imm_view_a, imm_tex_a) = {
            let s = imm_stats.borrow();
            (s.last_bg0_id, s.last_canvas_view_id, s.last_canvas_tex_id)
        };
        let _ = imm_stream.take_destroyed_handles();
        drop(imm_layer_a);
        // Same frame_id=10 sibling run does NOT spuriously re-sweep; advancing to frame_id=11 DOES!
        let imm_sibling_layer = make_canvas(64, 64, 9102);
        let mut imm_sibling = ShaderHookSurfaceState::default();
        let _ = run_layer(&mut imm_cache, &mut imm_factory, &mut imm_sibling, &imm_sibling_layer, &imm_img);
        assert!(
            !imm_stream.take_destroyed_handles().contains(&imm_tex_a),
            "same render_frame_id must deduplicate per-frame auto-sweep"
        );
        imm_factory.frame_id = Some(11);
        let _ = run_layer(&mut imm_cache, &mut imm_factory, &mut imm_sibling, &imm_sibling_layer, &imm_img);
        let swept_imm = imm_stream.take_destroyed_handles();
        assert!(
            swept_imm.contains(&imm_bg0_a)
                && swept_imm.contains(&imm_view_a)
                && swept_imm.contains(&imm_tex_a),
            "advancing factory.render_frame_id() must auto-sweep culled surface even when global artboard_draw_frame_id is frozen"
        );

        // Explicit `imm_cache.sweep_dead_canvas_caches()` works with ZERO live ephemeral wrappers!
        drop(imm_sibling_layer);
        let (imm_bg0_b, imm_view_b, imm_tex_b) = {
            let s = imm_stats.borrow();
            (s.last_bg0_id, s.last_canvas_view_id, s.last_canvas_tex_id)
        };
        let _ = imm_stream.take_destroyed_handles();
        imm_cache.sweep_dead_canvas_caches();
        let swept_explicit = imm_stream.take_destroyed_handles();
        assert!(
            swept_explicit.contains(&imm_bg0_b)
                && swept_explicit.contains(&imm_view_b)
                && swept_explicit.contains(&imm_tex_b),
            "ShaderHookGpuCache::sweep_dead_canvas_caches must upgrade stable underlying OreContext after ephemeral wrappers drop"
        );

        // 10. Round 3 regression checks:
        // (a) Single-pass `uses_layer && uses_prev`: if `layer_canvas` fails to wrap while
        //     `prev_valid` is true, Group 0 MUST fall back to wrapping `state.prev` (not
        //     the transparent fallback)!
        let layer_and_prev_iface = ShaderInterface {
            hook_kind: ShaderHookKind::LayerEffect,
            geometry: ShaderGeometryKind::Quad,
            reads: crate::ShaderReadFlags {
                uses_layer: true,
                uses_prev: true,
                ..crate::ShaderReadFlags::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: crate::Material3dFlags::default(),
        };
        let layer_and_prev_rstb = build_rstb(
            &[(0, "vs_main"), (1, "fs_main")],
            fb_bmap,
            &layer_and_prev_iface,
        );
        let mut lp_state = ShaderHookSurfaceState::default();
        let good_layer = make_canvas(64, 64, 9201);
        let bad_layer = make_canvas(77, 64, 9202);
        let tok_lp0 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_lp0));
        let lp_params0 = ShaderHookPassParams {
            asset_id: 21,
            artifact_bytes: &layer_and_prev_rstb,
            provenance: None,
            interface: &layer_and_prev_iface,
            frame: NuxFrameUniforms::default(),
            inputs_ubo: &[],
            geometry: ShaderHookDrawGeometry::Quad,
            paint_vertices: None,
            width: 64,
            height: 64,
            has_feedback: true,
            depth: false,
            layer_canvas: Some(&good_layer),
            user_textures: &[],
            scissor_rect: None,
            allow_capacity_reuse: false,
            allow_user_texture_cache: true,
        };
        let _ = cache
            .execute_pass(&mut factory, &mut lp_state, &lp_params0)
            .expect("lp f0");
        tok_lp0.mark_committed();
        assert!(lp_state.prev_valid);

        stats.borrow_mut().fail_canvas_wrap_width = Some(77);
        let wraps_before_fallback = stats.borrow().wrap_canvas;
        let tok_lp1 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_lp1));
        let lp_params1 = ShaderHookPassParams {
            layer_canvas: Some(&bad_layer),
            ..lp_params0
        };
        let _ = cache
            .execute_pass(&mut factory, &mut lp_state, &lp_params1)
            .expect("lp f1 fallback to prev");
        tok_lp1.mark_committed();
        stats.borrow_mut().fail_canvas_wrap_width = None;
        assert_eq!(
            stats.borrow().wrap_canvas,
            wraps_before_fallback + 1,
            "failed layer_canvas wrap with valid feedback must wrap state.prev as fallback"
        );
        assert_eq!(
            stats.borrow().last_bg0_tex0_id,
            stats.borrow().last_canvas_view_id,
            "Group 0 bind group must bind state.prev's view rather than transparent fallback"
        );

        // (b) Replacing a cached Group 1 user image with one whose wrap fails MUST evict
        //     the superseded cached entry (dropping the old image & view) instead of pinning it!
        let mut g1_evict_state = ShaderHookSurfaceState::default();
        let tok_g1a = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_g1a));
        let _ = run_layer(&mut cache, &mut factory, &mut g1_evict_state, &good_layer, &imm_img);
        tok_g1a.mark_committed();
        assert!(
            g1_evict_state
                .cached_group1
                .iter()
                .any(|e| !e._retained_images.is_empty()),
            "initial immutable image should populate Group 1 cache"
        );
        let broken_img = StubUserImage {
            identity: 0xCC99,
            deferred_id: Some(999),
            deferred_gen: Some(1),
            immutable: true,
            w: 64,
            h: 64,
            size_state: crate::RenderImageSizeState::default(),
        };
        stats.borrow_mut().fail_image_wrap_id = Some(999);
        let tok_g1b = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_g1b));
        let _ = run_layer(
            &mut cache,
            &mut factory,
            &mut g1_evict_state,
            &good_layer,
            &broken_img,
        );
        tok_g1b.mark_committed();
        stats.borrow_mut().fail_image_wrap_id = None;
        assert!(
            g1_evict_state
                .cached_group1
                .iter()
                .all(|e| e._retained_images.is_empty()),
            "failed replacement wrap must evict superseded Group 1 entry instead of retaining stale image"
        );

        // (c) Context::clearSharedCaches() resets the sweeper registry; a surviving surface
        //     re-registers automatically even on a warm cache hit, and eviction-gated sweep
        //     releases dead canvases only once `notify_pooled_canvas_evicted()` advances epoch!
        let mut reset_state = ShaderHookSurfaceState::default();
        let reset_layer = make_canvas(64, 64, 9301);
        let tok_r0 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_r0));
        let _ = run_layer(&mut cache, &mut factory, &mut reset_state, &reset_layer, &imm_img);
        tok_r0.mark_committed();
        let (r_bg0, r_view, r_tex) = {
            let s = stats.borrow();
            (s.last_bg0_id, s.last_canvas_view_id, s.last_canvas_tex_id)
        };
        // Reset shared caches on `ore` (dropping the old SharedCanvasBindGroupRegistry).
        ore.borrow().contextBase().clearSharedCaches();
        // Next warm frame hits cached Group 0 AND re-registers in the replacement registry!
        let tok_r1 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_r1));
        let _ = run_layer(&mut cache, &mut factory, &mut reset_state, &reset_layer, &imm_img);
        tok_r1.mark_committed();
        let _ = drop_stream.take_destroyed_handles();
        drop(reset_layer);
        // Eviction-gated sweep triggers immediately once pool notifies eviction!
        notify_pooled_canvas_evicted();
        sweep_dead_canvas_bind_groups_if_evicted(&ore);
        let swept_after_reset = drop_stream.take_destroyed_handles();
        assert!(
            swept_after_reset.contains(&r_bg0)
                && swept_after_reset.contains(&r_view)
                && swept_after_reset.contains(&r_tex),
            "surface must re-register after Context::clearSharedCaches() and sweep on eviction notification"
        );

        // 10. Pooled transient ShaderHook outputs + non-feedback @pass intermediates reuse
        //     RenderCanvasPool with 0 warm allocs & 0 warm color-view wraps across mount/unmount,
        //     while retained `nux_prev` feedback preserves history and recycles cleanly on retire!
        struct HookTestPool {
            available: Vec<RenderCanvasHandle>,
            in_use: Vec<RenderCanvasHandle>,
            allocs: usize,
            next_id: usize,
        }
        impl HookTestPool {
            fn new() -> Self {
                Self {
                    available: Vec::new(),
                    in_use: Vec::new(),
                    allocs: 0,
                    next_id: 80_000,
                }
            }
            fn begin_frame(&mut self) {
                let mut still = Vec::new();
                for c in self.in_use.drain(..) {
                    if Rc::strong_count(&c) == 1 {
                        self.available.push(c);
                    } else {
                        still.push(c);
                    }
                }
                self.in_use = still;
            }
        }
        impl crate::RenderCanvasPool for HookTestPool {
            fn acquire_bucketed_canvas(
                &mut self,
                _host: &mut dyn crate::DeferredCanvasHost,
                width: u32,
                height: u32,
                _max_dim: u32,
                _max_bucket_bytes: u64,
            ) -> Option<(RenderCanvasHandle, u32, u32)> {
                if let Some(pos) = self.available.iter().position(|c| {
                    let b = c.borrow();
                    b.width() >= width && b.height() >= height && Rc::strong_count(c) == 1
                }) {
                    let c = self.available.remove(pos);
                    let (w, h) = {
                        let b = c.borrow();
                        (b.width(), b.height())
                    };
                    let out = Rc::clone(&c);
                    self.in_use.push(c);
                    return Some((out, w, h));
                }
                self.allocs += 1;
                self.next_id += 1;
                let c = make_canvas(width, height, self.next_id);
                let out = Rc::clone(&c);
                self.in_use.push(c);
                Some((out, width, height))
            }
            fn acquire_exact_canvas(
                &mut self,
                host: &mut dyn crate::DeferredCanvasHost,
                width: u32,
                height: u32,
            ) -> Option<RenderCanvasHandle> {
                self.acquire_bucketed_canvas(host, width, height, 4096, u64::MAX)
                    .map(|(c, _, _)| c)
            }
            fn release_unused_canvas(&mut self, canvas: &RenderCanvasHandle) {
                if let Some(pos) = self.in_use.iter().position(|c| Rc::ptr_eq(c, canvas)) {
                    let c = self.in_use.remove(pos);
                    self.available.push(c);
                }
            }
            fn take_retained_canvas(
                &mut self,
                width: u32,
                height: u32,
                _allow_oversized: bool,
                _max_bucket_bytes: u64,
            ) -> Option<(RenderCanvasHandle, u32, u32)> {
                let pos = self.available.iter().position(|c| {
                    let b = c.borrow();
                    b.width() == width && b.height() == height && Rc::strong_count(c) == 1
                })?;
                let c = self.available.remove(pos);
                Some((c, width, height))
            }
            fn recycle_retained_canvas(
                &mut self,
                canvas: RenderCanvasHandle,
                _domain: Option<&crate::CanvasDomainTag>,
                deferred_leases: DeferredFrameLeases,
            ) {
                if Rc::strong_count(&canvas) == 1 && !deferred_leases.is_in_flight() {
                    self.available.push(canvas);
                } else {
                    self.in_use.push(canvas);
                }
            }
        }

        let mut hook_pool = HookTestPool::new();
        let pooled_layers: Vec<RenderCanvasHandle> = (0..4)
            .map(|i| make_canvas(128, 128, 8800 + i))
            .collect();
        let mut pooled_states: Vec<ShaderHookSurfaceState> =
            (0..4).map(|_| ShaderHookSurfaceState::default()).collect();
        let user_tex = [ShaderHookTextureBinding {
            binding: 1,
            image: &imm_img,
        }];

        // Frame 0: warm 4 transient pooled ShaderEffect passes.
        hook_pool.begin_frame();
        let tok_p0 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_p0));
        let mut f0_ptrs = Vec::new();
        {
            let mut outs = Vec::new();
            for (st, lc) in pooled_states.iter_mut().zip(pooled_layers.iter()) {
                let params = ShaderHookPassParams {
                    asset_id: 1,
                    artifact_bytes: &layer_rstb,
                    provenance: None,
                    interface: &layer_iface,
                    frame: NuxFrameUniforms::default(),
                    inputs_ubo: &ubo_bytes,
                    geometry: ShaderHookDrawGeometry::Quad,
                    paint_vertices: None,
                    width: 128,
                    height: 128,
                    has_feedback: false,
                    depth: false,
                    layer_canvas: Some(lc),
                    user_textures: &user_tex,
                    scissor_rect: None,
                    allow_capacity_reuse: true,
                    allow_user_texture_cache: true,
                };
                let out = cache
                    .execute_pass_with_pool(&mut factory, st, &params, Some(&mut hook_pool), false)
                    .expect("pooled hook f0")
                    .expect("pooled hook f0 output");
                assert!(!st.has_retained_targets(), "transient pooled shader must retain 0 private canvases");
                f0_ptrs.push(Rc::as_ptr(&out.canvas));
                outs.push(out.canvas);
            }
            tok_p0.mark_committed();
            drop(outs);
        }
        assert_eq!(hook_pool.allocs, 4);
        let color_wraps_after_f0 = stats.borrow().wrap_canvas_color;

        // Frames 1..=3 (including mount/unmount: fresh ShaderHookSurfaceState every frame!):
        // MUST incur 0 new canvas allocs and 0 new color-view wraps!
        for _ in 1..=3 {
            hook_pool.begin_frame();
            let tok = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok));
            let mut outs = Vec::new();
            let mut ptrs = Vec::new();
            for lc in &pooled_layers {
                let mut fresh_state = ShaderHookSurfaceState::default();
                let params = ShaderHookPassParams {
                    asset_id: 1,
                    artifact_bytes: &layer_rstb,
                    provenance: None,
                    interface: &layer_iface,
                    frame: NuxFrameUniforms::default(),
                    inputs_ubo: &ubo_bytes,
                    geometry: ShaderHookDrawGeometry::Quad,
                    paint_vertices: None,
                    width: 128,
                    height: 128,
                    has_feedback: false,
                    depth: false,
                    layer_canvas: Some(lc),
                    user_textures: &user_tex,
                    scissor_rect: None,
                    allow_capacity_reuse: true,
                    allow_user_texture_cache: true,
                };
                let out = cache
                    .execute_pass_with_pool(
                        &mut factory,
                        &mut fresh_state,
                        &params,
                        Some(&mut hook_pool),
                        false,
                    )
                    .expect("pooled hook mount/unmount")
                    .expect("pooled hook output");
                ptrs.push(Rc::as_ptr(&out.canvas));
                outs.push(out.canvas);
            }
            tok.mark_committed();
            assert_eq!(ptrs, f0_ptrs, "mounted siblings must reuse exact pooled canvases");
            drop(outs);
        }
        assert_eq!(hook_pool.allocs, 4, "0 warm canvas allocs across mount/unmount");
        assert_eq!(
            stats.borrow().wrap_canvas_color,
            color_wraps_after_f0,
            "0 warm color-view wraps across mount/unmount"
        );

        // Retained `nux_prev` feedback shader adopts from pool, preserves ping-pong history,
        // and recycles BOTH `front` and `prev` back into pool on `release_targets_into_pool`!
        let mut fb_state = ShaderHookSurfaceState::default();
        hook_pool.begin_frame();
        let allocs_before_fb = hook_pool.allocs;
        for frame_i in 0..2 {
            let tok = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok));
            let params = ShaderHookPassParams {
                asset_id: 1,
                artifact_bytes: &layer_rstb,
                provenance: None,
                interface: &layer_iface,
                frame: NuxFrameUniforms::default(),
                inputs_ubo: &ubo_bytes,
                geometry: ShaderHookDrawGeometry::Quad,
                paint_vertices: None,
                width: 128,
                height: 128,
                has_feedback: true,
                depth: false,
                layer_canvas: Some(&pooled_layers[0]),
                user_textures: &user_tex,
                scissor_rect: None,
                allow_capacity_reuse: false,
                allow_user_texture_cache: true,
            };
            let _ = cache
                .execute_pass_with_pool(&mut factory, &mut fb_state, &params, Some(&mut hook_pool), true)
                .expect("feedback pass")
                .expect("feedback output");
            tok.mark_committed();
            assert!(fb_state.prev_valid, "frame {frame_i}: nux_prev feedback must stay valid");
        }
        assert_eq!(
            hook_pool.allocs, allocs_before_fb,
            "feedback shader must adopt existing idle 128x128 canvases from pool (0 new allocs)"
        );
        let avail_before_retire = hook_pool.available.len();
        fb_state.release_targets_into_pool(&mut hook_pool);
        assert!(!fb_state.has_retained_targets());
        assert_eq!(
            hook_pool.available.len(),
            avail_before_retire + 2,
            "retiring feedback shader must recycle both front and prev canvases back into pool"
        );

        // Regression (Round 2 P2 #5): SharedCanvasViewCache accommodates > 32
        // simultaneous pooled outputs (e.g. 40 animated shaders across multiple
        // size buckets) without Belady LRU wrap thrashing!
        let mut many_pool = HookTestPool::new();
        let mut many_states: Vec<ShaderHookSurfaceState> =
            (0..40).map(|_| ShaderHookSurfaceState::default()).collect();
        let dims_cycle = [(64u32, 64u32), (80, 80), (96, 96)];
        // Warm Frame 0: 40 shaders allocate 40 pooled canvases + wrap 40 color views.
        many_pool.begin_frame();
        let tok_m0 = Arc::new(DeferredFrameCommitToken::new_pending());
        *token_slot.borrow_mut() = Some(Arc::clone(&tok_m0));
        let mut m0_outs = Vec::new();
        for (i, st) in many_states.iter_mut().enumerate() {
            let (w, h) = dims_cycle[i % dims_cycle.len()];
            let params = ShaderHookPassParams {
                asset_id: 1,
                artifact_bytes: &layer_rstb,
                provenance: None,
                interface: &layer_iface,
                frame: NuxFrameUniforms::default(),
                inputs_ubo: &ubo_bytes,
                geometry: ShaderHookDrawGeometry::Quad,
                paint_vertices: None,
                width: w,
                height: h,
                has_feedback: false,
                depth: false,
                layer_canvas: Some(&pooled_layers[0]),
                user_textures: &user_tex,
                scissor_rect: None,
                allow_capacity_reuse: false,
                allow_user_texture_cache: true,
            };
            let out = cache
                .execute_pass_with_pool(&mut factory, st, &params, Some(&mut many_pool), false)
                .expect("40-shader f0")
                .expect("out");
            m0_outs.push(out.canvas);
        }
        tok_m0.mark_committed();
        drop(m0_outs);
        let wraps_after_40 = stats.borrow().wrap_canvas_color;
        // Frames 1..=2 in identical order: 0 new color-view wraps (no >32 LRU thrash!).
        for frame_i in 1..=2 {
            many_pool.begin_frame();
            let tok = Arc::new(DeferredFrameCommitToken::new_pending());
            *token_slot.borrow_mut() = Some(Arc::clone(&tok));
            let mut outs = Vec::new();
            for (i, st) in many_states.iter_mut().enumerate() {
                let (w, h) = dims_cycle[i % dims_cycle.len()];
                let params = ShaderHookPassParams {
                    asset_id: 1,
                    artifact_bytes: &layer_rstb,
                    provenance: None,
                    interface: &layer_iface,
                    frame: NuxFrameUniforms::default(),
                    inputs_ubo: &ubo_bytes,
                    geometry: ShaderHookDrawGeometry::Quad,
                    paint_vertices: None,
                    width: w,
                    height: h,
                    has_feedback: false,
                    depth: false,
                    layer_canvas: Some(&pooled_layers[0]),
                    user_textures: &user_tex,
                    scissor_rect: None,
                    allow_capacity_reuse: false,
                    allow_user_texture_cache: true,
                };
                let out = cache
                    .execute_pass_with_pool(&mut factory, st, &params, Some(&mut many_pool), false)
                    .expect("40-shader warm")
                    .expect("out");
                outs.push(out.canvas);
            }
            tok.mark_committed();
            drop(outs);
            assert_eq!(
                stats.borrow().wrap_canvas_color,
                wraps_after_40,
                "frame {frame_i}: 40 pooled shader outputs must incur 0 color-view LRU thrash"
            );
        }

        // Regression (Round 3 P2 #3): Transient pooled shader with cached Group 1
        // user textures reports `has_cached_user_textures() == true` even with 0
        // retained targets, and `release_user_texture_caches()` frees them cleanly.
        assert!(!many_states[0].has_retained_targets());
        assert!(
            many_states[0].has_cached_user_textures(),
            "transient pooled shader with user texture must report cached Group 1 user textures"
        );
        many_states[0].release_user_texture_caches();
        assert!(
            !many_states[0].has_cached_user_textures(),
            "release_user_texture_caches must drop cached Group 1 user textures on sleep"
        );
    }
}
