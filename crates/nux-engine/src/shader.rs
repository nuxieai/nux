//! Flat DOD table (`ShaderTable`) for declarative GPU shader hooks:
//! - `ShaderDrawable` (`63000`): standalone shader surface (`shader` tag)
//! - `ShaderEffect` (`63001`): subtree post-processing filter (`shader-effect` tag)
//! - `ShaderPaint` (`63002`): procedural box/shape/text paint (`shader-paint` tag)
//! - `ShaderInput*` (`63003..=63011`): typed uniform & texture input children
//! - `ShaderPass` (`63012`): chained multi-pass GPU shader stages
//!
//! Zero Luau scripting VM, zero `wgpu`, zero idle cost when `reads.uses_time == false`.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use nux_kernels::math::mat2d::Mat2D;
use nux_render_api::shader_asset::{RSTB_MAGIC, RstbIndex};
use nux_render_api::{
    BlendMode, ColorInt, DeferredFrameCommitToken, DirectSurfaceBatchDraw, Factory,
    GpuCanvasShaderProvenance, ImageSampler,
    MAX_SHADER_AGGREGATE_TARGET_BYTES as RENDER_MAX_SHADER_AGGREGATE_TARGET_BYTES,
    Mat2D as RenderMat2D, NuxFrameUniforms, OreContextHandle, PaintGlyphMeta, PaintVertex,
    RenderCanvasHandle, RenderCanvasPool, RenderImage, Renderer, ShaderGeometryKind,
    ShaderHookDrawGeometry, ShaderHookGpuCache, ShaderHookKind, ShaderHookPassParams,
    ShaderHookSurfaceState, ShaderHookTextureBinding, ShaderInterface, ShaderUniformValue,
    WeakOreContextHandle, estimate_multipass_target_bytes, geometry_from_params,
    resolve_prewarm_ore, weak_ore_matches,
};

use crate::compact_map::{
    CompactFastU64HashSet, CompactFastU64U32Map, CompactStringHashMap, CompactStringU32Map,
    CompactU64HashMap,
};
use crate::id::{NodeIdx, ShaderId, VideoId};
use crate::media::MediaTable;
use crate::nxcb::BorrowedValue;
use crate::tree::TreeTable;
use crate::video::VideoTable;

pub const TYPE_SHADER_DRAWABLE: u16 = 63000;
pub const TYPE_SHADER_EFFECT: u16 = 63001;
pub const TYPE_SHADER_PAINT: u16 = 63002;
pub const TYPE_SHADER_INPUT_FLOAT: u16 = 63003;
pub const TYPE_SHADER_INPUT_VEC2: u16 = 63004;
pub const TYPE_SHADER_INPUT_VEC3: u16 = 63005;
pub const TYPE_SHADER_INPUT_VEC4: u16 = 63006;
pub const TYPE_SHADER_INPUT_COLOR: u16 = 63007;
pub const TYPE_SHADER_INPUT_BOOL: u16 = 63008;
pub const TYPE_SHADER_INPUT_INT: u16 = 63009;
pub const TYPE_SHADER_INPUT_IMAGE: u16 = 63010;
pub const TYPE_SHADER_INPUT_VIDEO: u16 = 63011;
pub const TYPE_SHADER_PASS: u16 = 63012;

pub const PROP_COMPONENT_NAME: u16 = 4;

// ShaderDrawable properties
pub const PROP_SHADER_DRAWABLE_ASSET_ID: u16 = 63000;
pub const PROP_SHADER_DRAWABLE_GEOMETRY_KIND: u16 = 63001;
pub const PROP_SHADER_DRAWABLE_GRID_COLUMNS: u16 = 63002;
pub const PROP_SHADER_DRAWABLE_GRID_ROWS: u16 = 63003;
pub const PROP_SHADER_DRAWABLE_INSTANCE_COUNT: u16 = 63004;
pub const PROP_SHADER_DRAWABLE_VERTEX_COUNT: u16 = 63005;
pub const PROP_SHADER_DRAWABLE_PAUSED: u16 = 63006;
pub const PROP_SHADER_DRAWABLE_TIME_SCALE: u16 = 63007;
pub const PROP_SHADER_DRAWABLE_HAS_FEEDBACK: u16 = 63008;
pub const PROP_SHADER_DRAWABLE_RESOLUTION_SCALE: u16 = 63009;
pub const PROP_SHADER_DRAWABLE_DEPTH: u16 = 63019;

// ShaderEffect properties
pub const PROP_SHADER_EFFECT_ASSET_ID: u16 = 63010;
pub const PROP_SHADER_EFFECT_ENABLED: u16 = 63011;
pub const PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET: u16 = 63012;
pub const PROP_SHADER_EFFECT_GEOMETRY_KIND: u16 = 63013;
pub const PROP_SHADER_EFFECT_GRID_COLUMNS: u16 = 63014;
pub const PROP_SHADER_EFFECT_GRID_ROWS: u16 = 63015;
pub const PROP_SHADER_EFFECT_PAUSED: u16 = 63016;
pub const PROP_SHADER_EFFECT_TIME_SCALE: u16 = 63017;
pub const PROP_SHADER_EFFECT_RESOLUTION_SCALE: u16 = 63018;

// ShaderPaint properties
pub const PROP_SHADER_PAINT_ASSET_ID: u16 = 63020;
pub const PROP_SHADER_PAINT_OPACITY: u16 = 63021;
pub const PROP_SHADER_PAINT_PAUSED: u16 = 63022;
pub const PROP_SHADER_PAINT_TIME_SCALE: u16 = 63023;

// ShaderInput* properties
pub const PROP_SHADER_INPUT_FLOAT_VALUE: u16 = 63030;
pub const PROP_SHADER_INPUT_VEC2_X: u16 = 63031;
pub const PROP_SHADER_INPUT_VEC2_Y: u16 = 63032;
pub const PROP_SHADER_INPUT_VEC3_X: u16 = 63033;
pub const PROP_SHADER_INPUT_VEC3_Y: u16 = 63034;
pub const PROP_SHADER_INPUT_VEC3_Z: u16 = 63035;
pub const PROP_SHADER_INPUT_VEC4_X: u16 = 63036;
pub const PROP_SHADER_INPUT_VEC4_Y: u16 = 63037;
pub const PROP_SHADER_INPUT_VEC4_Z: u16 = 63038;
pub const PROP_SHADER_INPUT_VEC4_W: u16 = 63039;
pub const PROP_SHADER_INPUT_COLOR_VALUE: u16 = 63040;
pub const PROP_SHADER_INPUT_BOOL_VALUE: u16 = 63041;
pub const PROP_SHADER_INPUT_INT_VALUE: u16 = 63042;
pub const PROP_SHADER_INPUT_IMAGE_ASSET_ID: u16 = 63043;
pub const PROP_SHADER_INPUT_VIDEO_ASSET_ID: u16 = 63044;

// ShaderPass properties
pub const PROP_SHADER_PASS_ASSET_ID: u16 = 63050;
pub const PROP_SHADER_PASS_ORDER: u16 = 63051;
pub const PROP_SHADER_PASS_RESOLUTION_SCALE: u16 = 63052;
pub const PROP_SHADER_PASS_HAS_FEEDBACK: u16 = 63053;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ShaderNodeRole {
    Surface = 0,
    Effect = 1,
    Paint = 2,
}

/// Retained ORE output canvas and its active top-left pixel sub-rectangle
/// `(active_width, active_height)` returned by GPU producers (`<shader>`,
/// `<shader-effect>`, `<scene3d>`, `<model3d>`) for zero-copy `backdrop-filter`
/// direct sampling.
#[derive(Clone)]
pub(crate) struct RenderedOreCanvas {
    pub canvas: RenderCanvasHandle,
    pub active_width: u32,
    pub active_height: u32,
}

/// Registered compiled RSTB v4 + `NXIF` shader asset.
#[derive(Clone, Debug)]
pub struct RegisteredShaderAsset {
    pub asset_id: u32,
    pub name: String,
    pub artifact_bytes: Arc<[u8]>,
    pub provenance: Option<GpuCanvasShaderProvenance>,
    pub interface: ShaderInterface,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShaderAssetRef {
    Name(String),
    Id(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ShaderInputSlotValue {
    Float(f32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Color(ColorInt),
    Bool(bool),
    Int(i32),
    Uint(u32),
    ImageAsset(Option<ShaderAssetRef>),
    VideoAsset(Option<ShaderAssetRef>),
}

impl ShaderInputSlotValue {
    pub fn to_uniform_value(&self) -> Option<ShaderUniformValue> {
        match *self {
            Self::Float(v) => Some(ShaderUniformValue::Float(v)),
            Self::Vec2(v) => Some(ShaderUniformValue::Vec2(v)),
            Self::Vec3(v) => Some(ShaderUniformValue::Vec3(v)),
            Self::Vec4(v) => Some(ShaderUniformValue::Vec4(v)),
            Self::Color(c) => Some(ShaderUniformValue::Color(c)),
            Self::Bool(b) => Some(ShaderUniformValue::Bool(b)),
            Self::Int(i) => Some(ShaderUniformValue::Int(i)),
            Self::Uint(u) => Some(ShaderUniformValue::Uint(u)),
            Self::ImageAsset(_) | Self::VideoAsset(_) => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ShaderInputSlot {
    pub alive: bool,
    pub owner: ShaderId,
    pub name: String,
    pub value: ShaderInputSlotValue,
    /// Dedicated video playback instance owned by a `ShaderInputVideo` slot.
    pub video_id: Option<VideoId>,
}

#[derive(Clone, Debug)]
pub struct ShaderPassEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner: ShaderId,
    pub asset_id: Option<u32>,
    pub asset_name: Option<String>,
    pub pass_order: u32,
    pub resolution_scale: f32,
    pub has_feedback: bool,
}

#[derive(Clone)]
pub(crate) struct CachedShaderRender {
    ore_context: WeakOreContextHandle,
    asset_id: u32,
    pixel_w: u32,
    pixel_h: u32,
    size_bits: [u32; 2],
    dpi_bits: u32,
    time_bits: u32,
    dt_bits: u32,
    pointer_bits: [u32; 2],
    pointer_down_bits: u32,
    scroll_bits: [u32; 2],
    safe_area_bits: [u32; 4],
    geom_tag: u8,
    geom_a: u32,
    geom_b: u32,
    depth: bool,
    inputs_ubo: Vec<u8>,
    texture_identities: Vec<(u8, usize, u32, u32)>,
    /// Strong handles keeping all bound user textures alive while cached so they
    /// cannot be deleted or pointer-ABA reused across frames.
    _retained_images: Vec<Rc<dyn RenderImage>>,
    /// Producing deferred frame's commit token (`None` on immediate backends),
    /// kept independent of read leases so cache hits never sample an output
    /// whose producing frame was abandoned or failed replay.
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

impl CachedShaderRender {
    fn matches(&self, ore: &OreContextHandle, other: &Self) -> bool {
        weak_ore_matches(&self.ore_context, ore)
            && self.asset_id == other.asset_id
            && self.pixel_w == other.pixel_w
            && self.pixel_h == other.pixel_h
            && self.size_bits == other.size_bits
            && self.dpi_bits == other.dpi_bits
            && self.time_bits == other.time_bits
            && self.dt_bits == other.dt_bits
            && self.pointer_bits == other.pointer_bits
            && self.pointer_down_bits == other.pointer_down_bits
            && self.scroll_bits == other.scroll_bits
            && self.safe_area_bits == other.safe_area_bits
            && self.geom_tag == other.geom_tag
            && self.geom_a == other.geom_a
            && self.geom_b == other.geom_b
            && self.depth == other.depth
            && self.inputs_ubo == other.inputs_ubo
            && self.texture_identities == other.texture_identities
    }
}

pub struct ShaderEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_node: NodeIdx,
    pub role: ShaderNodeRole,
    pub name: String,
    pub asset_id: Option<u32>,
    pub asset_name: Option<String>,
    pub geometry_kind: ShaderGeometryKind,
    pub grid_columns: u32,
    pub grid_rows: u32,
    pub vertex_count: u32,
    pub instance_count: u32,
    pub paused: bool,
    pub time_scale: f32,
    pub time: f32,
    pub last_dt: f32,
    pub has_feedback: bool,
    pub depth: bool,
    pub resolution_scale: f32,
    pub enabled: bool,
    pub max_sample_offset: f32,
    pub opacity: f32,
    pub pointer: [f32; 2],
    pub pointer_down: bool,
    pub pointer_owner: Option<i32>,
    pub scroll: [f32; 2],
    pub dpi: f32,
    pub dirty: bool,
    pub draw_count: u64,
    pub last_error: Option<String>,
    pub(crate) surface_state: ShaderHookSurfaceState,
    pub(crate) pass_states: CompactU64HashMap<u32, ShaderHookSurfaceState>,
    pub(crate) glyph_states: Vec<ShaderHookSurfaceState>,
    pub(crate) last_cached_render: Option<CachedShaderRender>,
    pub(crate) last_rendered_size: Option<(u32, u32)>,
}

const MAX_SHADER_PASSES: usize = 8;
/// Maximum combined mounted + deferred 2D shader variants prewarmed by a single
/// `ShaderTable` on an async prewarm backend. Kept strictly below Metal's
/// `MAX_PREWARMED_METAL_LIBRARIES` (128) with headroom for built-in Scene3D,
/// `Scene3dTable` deferred materials (capped at 48), and CSS filters so
/// deferred-route prewarming of an oversized scene can never wrap the backend
/// LRU and evict live mounted shaders.
const MAX_DEFERRED_SHADER_PREWARM_WORKING_SET: usize = 64;
/// Maximum combined mounted + deferred 2D shader PSOs prewarmed by a single
/// `ShaderTable` on an async prewarm backend. Because multi-pass `@pass`
/// shaders can enqueue up to `MAX_SHADER_PASSES` (8) PSOs per variant, capping
/// PSOs at 192 (half of `MAX_PREWARMED_METAL_PIPELINES = 384`) ensures deferred
/// multi-pass shaders can never wrap Metal's pipeline LRU and evict mounted
/// shaders, built-in Scene3D PSOs, or CSS filter PSOs.
const MAX_DEFERRED_SHADER_PREWARM_PSOS: usize = 192;
pub(crate) const MAX_SHADER_AGGREGATE_TARGET_BYTES: u64 = RENDER_MAX_SHADER_AGGREGATE_TARGET_BYTES;

/// Statistics returned by [`ShaderTable::advance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderAdvanceStats {
    pub ticked: usize,
    pub needs_redraw: bool,
}

/// Maximum aggregate RGBA8 bytes retained in `ShaderTable`'s content-keyed
/// shared static shader cache (`16 MiB`). Lets remounted and duplicate static
/// (`!uses_time`) surface shaders (e.g. repeated stamps/badges across page
/// transitions) share one cached output canvas with zero redundant GPU passes
/// or texture allocations.
const MAX_SHARED_STATIC_SHADER_CACHE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_SHARED_STATIC_SHADER_ENTRIES: usize = 32;
const SHARED_STATIC_SHADER_IDLE_EVICT_FRAMES: u64 = 600;

struct SharedStaticShaderEntry {
    key: CachedShaderRender,
    canvas: RenderCanvasHandle,
    bytes: u64,
    last_used_frame: u64,
    last_used_seq: u64,
}

/// One leading root-level surface `<shader>` draw queued by [`crate::draw_order::DrawOrder`]
/// for direct-to-screen rendering in a single merged `targetView()` pass.
#[derive(Clone, Copy, Debug)]
pub(crate) struct DirectScreenShaderRequest {
    pub shader_id: ShaderId,
    pub width: f32,
    pub height: f32,
    pub viewport: [f32; 4],
    pub scissor: [u32; 4],
}

/// Flat DOD shader table owned by [`crate::EngineScene`].
pub struct ShaderTable {
    assets: CompactU64HashMap<u32, RegisteredShaderAsset>,
    asset_names: CompactStringU32Map<u32>,
    shaders: Vec<ShaderEntry>,
    free_shaders: Vec<ShaderId>,
    inputs: Vec<ShaderInputSlot>,
    free_inputs: Vec<u32>,
    passes: Vec<ShaderPassEntry>,
    free_passes: Vec<u32>,
    owner_to_effect: CompactFastU64U32Map<NodeIdx, ShaderId>,
    owner_to_paint: CompactFastU64U32Map<NodeIdx, ShaderId>,
    node_to_shader: CompactFastU64U32Map<NodeIdx, ShaderId>,
    /// Live `ShaderNodeRole::Surface` instance counts keyed by `asset_id` for
    /// O(1) duplicate-sibling detection without scanning `self.shaders`.
    surface_asset_counts: CompactU64HashMap<u32, u32>,
    gpu_cache: ShaderHookGpuCache,
    shared_static_cache: Vec<SharedStaticShaderEntry>,
    shared_static_cache_bytes: u64,
    max_shared_static_cache_bytes: u64,
    shared_static_frame: u64,
    shared_static_use_seq: u64,
    prewarmed_assets: CompactFastU64HashSet<u64>,
    deferred_prewarm_done: bool,
    last_prewarm_ore: Option<WeakOreContextHandle>,
    last_prewarm_eviction_gen: u64,
    pixel_ratio: f32,
    reduce_motion: bool,
    pub(crate) flush_ore_before_draw: bool,
}

impl Default for ShaderTable {
    fn default() -> Self {
        Self::new()
    }
}

impl ShaderTable {
    pub fn new() -> Self {
        Self {
            assets: CompactU64HashMap::new(),
            asset_names: CompactStringU32Map::new(),
            shaders: Vec::new(),
            free_shaders: Vec::new(),
            inputs: Vec::new(),
            free_inputs: Vec::new(),
            passes: Vec::new(),
            free_passes: Vec::new(),
            owner_to_effect: CompactFastU64U32Map::new(),
            owner_to_paint: CompactFastU64U32Map::new(),
            node_to_shader: CompactFastU64U32Map::new(),
            surface_asset_counts: CompactU64HashMap::new(),
            gpu_cache: ShaderHookGpuCache::new(),
            shared_static_cache: Vec::new(),
            shared_static_cache_bytes: 0,
            max_shared_static_cache_bytes: MAX_SHARED_STATIC_SHADER_CACHE_BYTES,
            shared_static_frame: 0,
            shared_static_use_seq: 0,
            prewarmed_assets: CompactFastU64HashSet::new(),
            deferred_prewarm_done: false,
            last_prewarm_ore: None,
            last_prewarm_eviction_gen: 0,
            pixel_ratio: 1.0,
            reduce_motion: false,
            flush_ore_before_draw: false,
        }
    }

    /// Advances the frame counter for the content-keyed shared static shader
    /// cache and evicts idle/abandoned entries.
    pub(crate) fn begin_frame(&mut self, factory: &mut dyn Factory) {
        self.shared_static_frame = self.shared_static_frame.saturating_add(1);
        if self.shared_static_cache.is_empty() {
            return;
        }
        let ore_opt = factory.ore();
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        let now = self.shared_static_frame;
        let mut retained = Vec::with_capacity(self.shared_static_cache.len());
        let mut total_bytes = 0u64;
        for entry in self.shared_static_cache.drain(..) {
            let ore_ok = ore_opt
                .as_ref()
                .is_some_and(|ore| weak_ore_matches(&entry.key.ore_context, ore));
            let token_ok = entry.key.commit_token.as_ref().is_none_or(|tok| {
                tok.is_committed()
                    || current_token
                        .as_ref()
                        .is_some_and(|cur| Arc::ptr_eq(tok, cur))
            });
            let idle = now.saturating_sub(entry.last_used_frame)
                >= SHARED_STATIC_SHADER_IDLE_EVICT_FRAMES;
            if ore_ok && token_ok && !idle {
                total_bytes = total_bytes.saturating_add(entry.bytes);
                retained.push(entry);
            }
        }
        self.shared_static_cache = retained;
        self.shared_static_cache_bytes = total_bytes;
    }

    fn lookup_shared_static_shader_in(
        cache: &mut [SharedStaticShaderEntry],
        frame_counter: u64,
        use_seq: &mut u64,
        ore: &OreContextHandle,
        candidate: &CachedShaderRender,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
    ) -> Option<(RenderCanvasHandle, bool)> {
        let pos = cache.iter().position(|e| {
            e.key.matches(ore, candidate)
                && e.key.commit_token.as_ref().is_none_or(|tok| {
                    tok.is_committed()
                        || current_token.is_some_and(|cur| Arc::ptr_eq(tok, cur))
                })
        })?;
        *use_seq = use_seq.saturating_add(1);
        let entry = cache.get_mut(pos)?;
        entry.last_used_frame = frame_counter;
        entry.last_used_seq = *use_seq;
        let same_frame_uncommitted = entry
            .key
            .commit_token
            .as_ref()
            .is_some_and(|tok| !tok.is_committed());
        Some((Rc::clone(&entry.canvas), same_frame_uncommitted))
    }

    fn store_shared_static_shader(
        &mut self,
        ore: &OreContextHandle,
        key: CachedShaderRender,
        canvas: RenderCanvasHandle,
    ) -> bool {
        if self.max_shared_static_cache_bytes == 0 {
            return false;
        }
        let (bw, bh) = {
            let b = canvas.borrow();
            (b.width(), b.height())
        };
        if bw != key.pixel_w || bh != key.pixel_h {
            return false;
        }
        let Some(output_bytes) = u64::from(bw)
            .checked_mul(u64::from(bh))
            .and_then(|px| px.checked_mul(4))
        else {
            return false;
        };
        // Charge both the output canvas AND any strong retained source images
        // (`_retained_images`) against `max_shared_static_cache_bytes` so small
        // static shaders sampling large images cannot pin unbounded texture RAM.
        let mut bytes = output_bytes;
        for img in &key._retained_images {
            let img_bytes = u64::from(img.width())
                .saturating_mul(u64::from(img.height()))
                .saturating_mul(4);
            bytes = bytes.saturating_add(img_bytes);
        }
        if bytes > self.max_shared_static_cache_bytes {
            return false;
        }
        if let Some(existing) = self
            .shared_static_cache
            .iter_mut()
            .find(|e| e.key.matches(ore, &key))
        {
            self.shared_static_use_seq = self.shared_static_use_seq.saturating_add(1);
            self.shared_static_cache_bytes = self
                .shared_static_cache_bytes
                .saturating_sub(existing.bytes)
                .saturating_add(bytes);
            existing.key = key;
            existing.canvas = canvas;
            existing.bytes = bytes;
            existing.last_used_frame = self.shared_static_frame;
            existing.last_used_seq = self.shared_static_use_seq;
            return true;
        }
        while self.shared_static_cache.len() >= MAX_SHARED_STATIC_SHADER_ENTRIES
            || self.shared_static_cache_bytes.saturating_add(bytes)
                > self.max_shared_static_cache_bytes
        {
            let Some(victim_idx) = self
                .shared_static_cache
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| (e.last_used_frame, e.last_used_seq))
                .map(|(i, _)| i)
            else {
                break;
            };
            let removed = self.shared_static_cache.swap_remove(victim_idx);
            self.shared_static_cache_bytes =
                self.shared_static_cache_bytes.saturating_sub(removed.bytes);
        }
        self.shared_static_use_seq = self.shared_static_use_seq.saturating_add(1);
        self.shared_static_cache_bytes = self.shared_static_cache_bytes.saturating_add(bytes);
        self.shared_static_cache.push(SharedStaticShaderEntry {
            key,
            canvas,
            bytes,
            last_used_frame: self.shared_static_frame,
            last_used_seq: self.shared_static_use_seq,
        });
        true
    }

    fn invalidate_shared_static_asset(&mut self, asset_id: u32) {
        if self.shared_static_cache.is_empty() {
            return;
        }
        let mut retained = Vec::with_capacity(self.shared_static_cache.len());
        let mut total_bytes = 0u64;
        for entry in self.shared_static_cache.drain(..) {
            if entry.key.asset_id != asset_id {
                total_bytes = total_bytes.saturating_add(entry.bytes);
                retained.push(entry);
            }
        }
        self.shared_static_cache = retained;
        self.shared_static_cache_bytes = total_bytes;
    }

    #[inline]
    fn bump_surface_asset_count(&mut self, old: Option<u32>, new: Option<u32>) {
        if old == new {
            return;
        }
        if let Some(prev) = old
            && let Some(cnt) = self.surface_asset_counts.get_mut(&prev)
        {
            if *cnt <= 1 {
                self.surface_asset_counts.remove(&prev);
            } else {
                *cnt = cnt.saturating_sub(1);
            }
        }
        if let Some(next) = new {
            let entry = self.surface_asset_counts.get_or_default(next);
            if let Some(cnt) = entry {
                *cnt = cnt.saturating_add(1);
            }
        }
    }

    #[inline]
    fn surface_asset_count(&self, asset_id: u32) -> u32 {
        self.surface_asset_counts.get(&asset_id).copied().unwrap_or(0)
    }

    /// Returns `true` when at least one live `Surface` `<shader>` has a bound asset.
    #[inline]
    pub(crate) fn has_any_surface_shader(&self) -> bool {
        !self.surface_asset_counts.is_empty()
    }

    fn touch_or_store_shared_static_shader(
        &mut self,
        ore: &OreContextHandle,
        key: CachedShaderRender,
        canvas: RenderCanvasHandle,
    ) -> bool {
        if let Some(existing) = self
            .shared_static_cache
            .iter_mut()
            .find(|e| e.key.matches(ore, &key) && Rc::ptr_eq(&e.canvas, &canvas))
        {
            self.shared_static_use_seq = self.shared_static_use_seq.saturating_add(1);
            existing.last_used_frame = self.shared_static_frame;
            existing.last_used_seq = self.shared_static_use_seq;
            return true;
        }
        self.store_shared_static_shader(ore, key, canvas)
    }

    /// Evicts any shared static shader cache entries that retain user image
    /// textures so replaced or unloaded image assets are released immediately.
    pub(crate) fn invalidate_shared_static_images(&mut self) {
        if self.shared_static_cache.is_empty() {
            return;
        }
        let mut retained = Vec::with_capacity(self.shared_static_cache.len());
        let mut total_bytes = 0u64;
        for entry in self.shared_static_cache.drain(..) {
            if entry.key._retained_images.is_empty() {
                total_bytes = total_bytes.saturating_add(entry.bytes);
                retained.push(entry);
            }
        }
        self.shared_static_cache = retained;
        self.shared_static_cache_bytes = total_bytes;
    }

    /// Clears all entries retained in the content-keyed shared static shader
    /// cache (called on full scene sleep to release 100% of GPU textures).
    pub(crate) fn clear_shared_static_cache(&mut self) {
        self.shared_static_cache.clear();
        self.shared_static_cache_bytes = 0;
    }

    #[cfg(test)]
    pub(crate) fn shared_static_cache_count(&self) -> usize {
        self.shared_static_cache.len()
    }

    #[cfg(test)]
    pub(crate) fn shared_static_cache_canvas_ptrs(&self) -> Vec<usize> {
        self.shared_static_cache
            .iter()
            .map(|e| Rc::as_ptr(&e.canvas) as usize)
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn set_max_shared_static_cache_bytes(&mut self, max_bytes: u64) {
        self.max_shared_static_cache_bytes = max_bytes;
        if max_bytes == 0 {
            self.clear_shared_static_cache();
        }
    }

    /// Updates host reduced-motion state so time-only shaders whose `nux.time`
    /// clock is frozen retain static output caching on unrelated redraws.
    #[inline]
    pub fn set_reduce_motion(&mut self, reduced: bool) {
        self.reduce_motion = reduced;
    }

    #[inline]
    fn effective_geom_tag(
        interface: &ShaderInterface,
        geometry_override: Option<ShaderGeometryKind>,
    ) -> u8 {
        if interface.hook_kind == ShaderHookKind::Paint {
            3
        } else {
            geometry_override.unwrap_or(interface.geometry) as u8
        }
    }

    #[inline]
    fn prewarm_key(asset_id: u32, geom_tag: u8, depth: bool) -> u64 {
        (u64::from(asset_id) << 4) | (u64::from(geom_tag & 0x7) << 1) | u64::from(depth)
    }

    #[inline]
    fn estimated_prewarm_pso_count(interface: &ShaderInterface) -> usize {
        if interface.passes.is_empty() {
            1
        } else {
            interface
                .plan_passes()
                .map(|p| p.execution_order.len().max(1))
                .unwrap_or(1)
        }
    }

    #[inline]
    fn has_any_prewarmed_variant(&self, asset_id: u32) -> bool {
        (0u8..=3u8).any(|geom_tag| {
            self.prewarmed_assets
                .contains(&Self::prewarm_key(asset_id, geom_tag, false))
                || self
                    .prewarmed_assets
                    .contains(&Self::prewarm_key(asset_id, geom_tag, true))
        })
    }

    fn prepare_prewarm_context(
        &mut self,
        factory: &mut dyn Factory,
    ) -> Option<(OreContextHandle, bool, u64)> {
        if self.assets.is_empty() {
            return None;
        }
        let target_ore = resolve_prewarm_ore(factory)?;
        let (supports_async, eviction_gen) = {
            let ctx = target_ore.borrow();
            let supports = ctx.supportsShaderPrewarm();
            let eviction_gen = if supports {
                ctx.shaderPrewarmEvictionGeneration()
            } else {
                0
            };
            (supports, eviction_gen)
        };
        let identity_ore: WeakOreContextHandle = if supports_async {
            target_ore
                .borrow()
                .inlineReplayContext()
                .unwrap_or_else(|| Rc::downgrade(&target_ore))
        } else {
            let ore = factory.ore()?;
            Rc::downgrade(&ore)
        };
        let same_ore = self
            .last_prewarm_ore
            .as_ref()
            .is_some_and(|w| w.upgrade().is_some() && std::rc::Weak::ptr_eq(w, &identity_ore));
        if !same_ore {
            if !supports_async {
                self.gpu_cache.clear();
            }
            self.prewarmed_assets.clear();
            self.deferred_prewarm_done = false;
            self.last_prewarm_ore = Some(identity_ore);
            self.last_prewarm_eviction_gen = eviction_gen;
        } else if supports_async && eviction_gen != self.last_prewarm_eviction_gen {
            self.prewarmed_assets.clear();
            self.deferred_prewarm_done = false;
            self.last_prewarm_eviction_gen = eviction_gen;
        }
        if supports_async && !target_ore.borrow().hasShaderPrewarmCapacity() {
            return None;
        }
        Some((target_ore, supports_async, eviction_gen))
    }

    fn run_prewarm_candidates(
        &mut self,
        factory: &mut dyn Factory,
        target_ore: &OreContextHandle,
        supports_async: bool,
        eviction_gen: u64,
        candidates: Vec<(u32, Option<ShaderGeometryKind>, u8, bool)>,
    ) -> (bool, bool) {
        if candidates.is_empty() {
            return (true, false);
        }
        if supports_async {
            let mut current_gen = eviction_gen;
            let mut all_admitted = true;
            let mut any_eviction = false;
            for (asset_id, geom_override, geom_tag, depth) in candidates {
                let admitted = if let Some(asset) = self.assets.get(&asset_id) {
                    ShaderHookGpuCache::prewarm_asset_async(
                        target_ore,
                        asset_id,
                        &asset.artifact_bytes,
                        asset.provenance.clone(),
                        &asset.interface,
                        geom_override,
                        depth,
                        false,
                    )
                } else {
                    true
                };
                if !admitted {
                    // Bounded background prewarm queue is temporarily full; retry remaining
                    // assets on the next frame instead of dropping them permanently.
                    all_admitted = false;
                    break;
                }
                let after_gen = target_ore.borrow().shaderPrewarmEvictionGeneration();
                if after_gen != current_gen {
                    // An eviction occurred while admitting this item: earlier entries
                    // (from prior frames OR earlier in this batch) may have been evicted,
                    // so drop them before recording only this just-admitted MRU item.
                    self.prewarmed_assets.clear();
                    self.deferred_prewarm_done = false;
                    current_gen = after_gen;
                    self.last_prewarm_eviction_gen = current_gen;
                    any_eviction = true;
                }
                self.prewarmed_assets
                    .insert(Self::prewarm_key(asset_id, geom_tag, depth));
            }
            return (all_admitted, any_eviction);
        }

        for (asset_id, geom_override, geom_tag, depth) in candidates {
            if let Some(asset) = self.assets.get(&asset_id) {
                self.gpu_cache.prewarm_asset_with_geometry(
                    factory,
                    asset_id,
                    &asset.artifact_bytes,
                    asset.provenance.clone(),
                    &asset.interface,
                    geom_override,
                    depth,
                );
            }
            self.prewarmed_assets
                .insert(Self::prewarm_key(asset_id, geom_tag, depth));
        }
        (true, false)
    }

    /// Pre-compiles or asynchronously prewarms ORE pipelines for live mounted
    /// non-`Material3d` shaders and passes ahead of built-in 3D / filter /
    /// deferred-route shaders so Frame-0 visible draws compile first.
    pub fn prewarm_mounted_assets(&mut self, factory: &mut dyn Factory) {
        let Some((target_ore, supports_async, eviction_gen)) =
            self.prepare_prewarm_context(factory)
        else {
            return;
        };
        let mut mounted: Vec<(u32, Option<ShaderGeometryKind>, u8, bool)> = Vec::new();
        let mut seen_keys: CompactFastU64HashSet<u64> = CompactFastU64HashSet::new();
        for s in &self.shaders {
            if !s.alive {
                continue;
            }
            let Some(aid) = s.asset_id else {
                continue;
            };
            let Some(asset) = self.assets.get(&aid) else {
                continue;
            };
            if asset.interface.hook_kind == ShaderHookKind::Material3d {
                continue;
            }
            let depth = s.depth && asset.interface.hook_kind != ShaderHookKind::Paint;
            let geom_override = (s.role != ShaderNodeRole::Paint
                && asset.interface.hook_kind != ShaderHookKind::Paint)
                .then_some(s.geometry_kind);
            let geom_tag = Self::effective_geom_tag(&asset.interface, geom_override);
            let key = Self::prewarm_key(aid, geom_tag, depth);
            if !self.prewarmed_assets.contains(&key) && seen_keys.insert(key) {
                mounted.push((aid, geom_override, geom_tag, depth));
            }
        }
        if !self.passes.is_empty() {
            // Mirror `draw_shader_inner`'s `(pass_order, pass_idx)` ordering:
            // the first ordered child pass of a depth-enabled `Surface` inherits
            // `depth = true` while using its own interface geometry (`None`).
            let mut first_pass_by_owner: CompactU64HashMap<u32, (u32, usize)> =
                CompactU64HashMap::new();
            for (pass_idx, p) in self.passes.iter().enumerate() {
                if !p.alive || p.asset_id.is_none() {
                    continue;
                }
                let owner_key = p.owner.0;
                let ord = (p.pass_order, pass_idx);
                match first_pass_by_owner.get_mut(&owner_key) {
                    Some(cur) => {
                        if ord < *cur {
                            *cur = ord;
                        }
                    }
                    None => {
                        first_pass_by_owner.insert(owner_key, ord);
                    }
                }
            }
            for (pass_idx, p) in self.passes.iter().enumerate() {
                if !p.alive {
                    continue;
                }
                let Some(aid) = p.asset_id else {
                    continue;
                };
                let Some(asset) = self.assets.get(&aid) else {
                    continue;
                };
                if asset.interface.hook_kind == ShaderHookKind::Material3d {
                    continue;
                }
                let is_first_pass = first_pass_by_owner
                    .get(&p.owner.0)
                    .is_some_and(|&(_, first_idx)| first_idx == pass_idx);
                let owner_wants_depth = is_first_pass
                    && self
                        .shader(p.owner)
                        .is_some_and(|owner| owner.role == ShaderNodeRole::Surface && owner.depth);
                let child_depth =
                    owner_wants_depth && asset.interface.hook_kind != ShaderHookKind::Paint;
                let geom_tag = Self::effective_geom_tag(&asset.interface, None);
                let key = Self::prewarm_key(aid, geom_tag, child_depth);
                if !self.prewarmed_assets.contains(&key) && seen_keys.insert(key) {
                    mounted.push((aid, None, geom_tag, child_depth));
                }
            }
        }
        mounted.sort_unstable_by_key(|&(aid, _, geom_tag, depth)| (aid, geom_tag, depth));
        let _ =
            self.run_prewarm_candidates(factory, &target_ore, supports_async, eviction_gen, mounted);
    }

    /// Pre-compiles or asynchronously prewarms ORE pipelines for unmounted
    /// deferred-route non-`Material3d` shader assets after mounted Frame-0 2D,
    /// 3D, and filter shaders have been scheduled.
    pub fn prewarm_deferred_assets(&mut self, factory: &mut dyn Factory) {
        let Some((target_ore, supports_async, eviction_gen)) =
            self.prepare_prewarm_context(factory)
        else {
            return;
        };
        if self.deferred_prewarm_done {
            return;
        }
        let async_budgets = if supports_async {
            let rem_variants = MAX_DEFERRED_SHADER_PREWARM_WORKING_SET
                .saturating_sub(self.prewarmed_assets.len());
            let mut used_psos = 0usize;
            for key in self.prewarmed_assets.iter() {
                let aid = (key >> 4) as u32;
                let pso_cost = self
                    .assets
                    .get(&aid)
                    .map_or(1, |a| Self::estimated_prewarm_pso_count(&a.interface));
                used_psos = used_psos.saturating_add(pso_cost);
            }
            let rem_psos = MAX_DEFERRED_SHADER_PREWARM_PSOS.saturating_sub(used_psos);
            if rem_variants == 0 || rem_psos == 0 {
                self.deferred_prewarm_done = true;
                return;
            }
            Some((rem_variants, rem_psos))
        } else {
            None
        };
        let mut mounted_ids: Option<CompactFastU64HashSet<u64>> = None;
        let mut deferred: Vec<(u32, Option<ShaderGeometryKind>, u8, bool)> = Vec::new();
        for (aid, asset) in self.assets.iter() {
            if asset.interface.hook_kind == ShaderHookKind::Material3d {
                continue;
            }
            // Fast O(1) check before lazily building the mounted-ID hash set.
            if self.has_any_prewarmed_variant(aid) {
                continue;
            }
            let mounted = mounted_ids.get_or_insert_with(|| {
                let mut set = CompactFastU64HashSet::new();
                for s in &self.shaders {
                    if s.alive
                        && let Some(id) = s.asset_id
                    {
                        set.insert(u64::from(id));
                    }
                }
                for p in &self.passes {
                    if p.alive
                        && let Some(id) = p.asset_id
                    {
                        set.insert(u64::from(id));
                    }
                }
                set
            });
            if mounted.contains(&u64::from(aid)) {
                continue;
            }
            let geom_tag = Self::effective_geom_tag(&asset.interface, None);
            deferred.push((aid, None, geom_tag, false));
        }
        deferred.sort_unstable_by_key(|&(aid, _, _, _)| aid);
        if let Some((mut rem_variants, mut rem_psos)) = async_budgets {
            let mut budgeted = Vec::with_capacity(deferred.len().min(rem_variants));
            for item in deferred {
                if rem_variants == 0 || rem_psos == 0 {
                    break;
                }
                let pso_cost = self
                    .assets
                    .get(&item.0)
                    .map_or(1, |a| Self::estimated_prewarm_pso_count(&a.interface));
                if pso_cost > rem_psos {
                    continue;
                }
                rem_variants = rem_variants.saturating_sub(1);
                rem_psos = rem_psos.saturating_sub(pso_cost);
                budgeted.push(item);
            }
            deferred = budgeted;
        }
        let (all_admitted, any_eviction) = self.run_prewarm_candidates(
            factory,
            &target_ore,
            supports_async,
            eviction_gen,
            deferred,
        );
        if all_admitted && !any_eviction {
            self.deferred_prewarm_done = true;
        }
    }

    /// Pre-compiles or asynchronously prewarms ORE pipelines for registered
    /// non-`Material3d` shader assets not yet warmed on the active GPU context,
    /// prioritizing live mounted shaders/passes ahead of deferred-route shaders
    /// so Frame-0 draws compile first and route/visibility switches incur zero
    /// warm synchronous shader/PSO stalls.
    pub fn prewarm_registered_assets(&mut self, factory: &mut dyn Factory) {
        self.prewarm_mounted_assets(factory);
        self.prewarm_deferred_assets(factory);
    }

    /// Returns `true` if `id` uses temporal feedback (`has_feedback`, `nux_prev`,
    /// or any child pass with feedback), so occlusion culling never freezes
    /// stateful simulation shaders.
    pub fn shader_uses_feedback(&self, id: ShaderId) -> bool {
        let Some(entry) = self.shader(id) else {
            return false;
        };
        if entry.has_feedback {
            return true;
        }
        if entry
            .asset_id
            .and_then(|aid| self.assets.get(&aid))
            .is_some_and(|a| a.interface.effective_uses_prev())
        {
            return true;
        }
        self.passes.iter().any(|p| {
            p.alive
                && p.owner == id
                && (p.has_feedback
                    || p.asset_id
                        .and_then(|aid| self.assets.get(&aid))
                        .is_some_and(|a| a.interface.effective_uses_prev()))
        })
    }

    /// Updates the display pixel ratio used to size shader render targets.
    /// Returns `true` if the effective ratio changed and dirtied live shaders.
    pub fn set_pixel_ratio(&mut self, pixel_ratio: f32) -> bool {
        let clamped = if pixel_ratio.is_finite() && pixel_ratio > 0.0 {
            pixel_ratio.max(1.0)
        } else {
            1.0
        };
        if self.pixel_ratio.to_bits() == clamped.to_bits() {
            return false;
        }
        self.pixel_ratio = clamped;
        let mut dirtied = false;
        for entry in &mut self.shaders {
            if entry.alive {
                entry.dpi = clamped;
                entry.dirty = true;
                entry.last_cached_render = None;
                dirtied = true;
            }
        }
        dirtied
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.shaders.is_empty()
    }

    /// Registers a compiled RSTB v4 + `NXIF` shader asset by `asset_id` and `name`
    /// without native Metal/Vulkan provenance (portable WebGPU/WebGL2 path).
    pub fn register_shader_asset(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        artifact_bytes: Vec<u8>,
    ) -> Result<ShaderInterface, String> {
        self.register_shader_asset_with_provenance(asset_id, name, artifact_bytes, None)
    }

    /// Registers a compiled RSTB v4 + `NXIF` shader asset with optional host-issued
    /// [`GpuCanvasShaderProvenance`] authorizing native Metal/Vulkan execution.
    pub fn register_shader_asset_with_provenance(
        &mut self,
        asset_id: u32,
        name: impl Into<String>,
        artifact_bytes: Vec<u8>,
        provenance: Option<GpuCanvasShaderProvenance>,
    ) -> Result<ShaderInterface, String> {
        self.register_shader_asset_with_provenance_inner(
            asset_id,
            name.into(),
            artifact_bytes,
            provenance,
        )
    }

    #[inline(never)]
    fn register_shader_asset_with_provenance_inner(
        &mut self,
        asset_id: u32,
        name: String,
        mut artifact_bytes: Vec<u8>,
        provenance: Option<GpuCanvasShaderProvenance>,
    ) -> Result<ShaderInterface, String> {
        // `RstbIndex::parse` expects the 1-byte signed-content envelope (`0x00` for
        // unsigned, `flags | 0x80` + 64-byte signature for signed). When a portable
        // caller supplies raw un-enveloped RSTB (`"BTSR"...`) without provenance,
        // normalize it to an unsigned envelope while leaving enveloped bytes intact
        // so Metal/Vulkan provenance digests remain exact.
        if provenance.is_none() && artifact_bytes.starts_with(&RSTB_MAGIC.to_le_bytes()) {
            artifact_bytes.insert(0, 0);
        }
        let index = RstbIndex::parse(&artifact_bytes).map_err(|e| e.to_string())?;
        let interface = index
            .decode_nux_interface()
            .map_err(|e| e.to_string())?
            .ok_or_else(|| "shader asset has no NXIF hook interface section".to_owned())?;
        self.gpu_cache.invalidate_asset(asset_id);
        self.invalidate_shared_static_asset(asset_id);
        for geom_tag in 0u8..=3u8 {
            self.prewarmed_assets
                .remove(&Self::prewarm_key(asset_id, geom_tag, false));
            self.prewarmed_assets
                .remove(&Self::prewarm_key(asset_id, geom_tag, true));
        }
        self.deferred_prewarm_done = false;
        if !name.is_empty() {
            self.asset_names.insert(name.clone(), asset_id);
        }
        self.assets.insert(
            asset_id,
            RegisteredShaderAsset {
                asset_id,
                name: name.clone(),
                artifact_bytes: Arc::from(artifact_bytes),
                provenance,
                interface: interface.clone(),
            },
        );
        // Re-resolve any shader or pass nodes referencing this asset by id or name.
        let mut surface_asset_transitions: Vec<(Option<u32>, Option<u32>)> = Vec::new();
        for s in &mut self.shaders {
            if !s.alive {
                continue;
            }
            let matches_id = s.asset_id == Some(asset_id);
            let matches_name = !name.is_empty() && s.asset_name.as_deref() == Some(name.as_str());
            if matches_id || matches_name {
                if s.role == ShaderNodeRole::Surface && s.asset_id != Some(asset_id) {
                    surface_asset_transitions.push((s.asset_id, Some(asset_id)));
                }
                s.asset_id = Some(asset_id);
                s.surface_state.invalidate_feedback_history();
                for gs in &mut s.glyph_states {
                    gs.invalidate_feedback_history();
                }
                s.pass_states.for_each_mut(|_, ps| {
                    ps.invalidate_feedback_history();
                });
                s.dirty = true;
                s.last_cached_render = None;
                s.last_error = None;
            }
        }
        for (old_aid, new_aid) in surface_asset_transitions {
            self.bump_surface_asset_count(old_aid, new_aid);
        }
        for (pass_idx, p) in self.passes.iter_mut().enumerate() {
            if !p.alive {
                continue;
            }
            let matches_id = p.asset_id == Some(asset_id);
            let matches_name = !name.is_empty() && p.asset_name.as_deref() == Some(name.as_str());
            if matches_id || matches_name {
                p.asset_id = Some(asset_id);
                if let Some(owner) = self.shaders.get_mut(p.owner.as_usize()) {
                    owner.pass_states.remove(&(pass_idx as u32));
                    owner.dirty = true;
                    owner.last_cached_render = None;
                    owner.last_error = None;
                }
            }
        }
        Ok(interface)
    }

    pub fn registered_asset(&self, asset_id: u32) -> Option<&RegisteredShaderAsset> {
        self.assets.get(&asset_id)
    }

    pub fn asset_matches(
        &self,
        asset_id: u32,
        name: &str,
        bytes: &[u8],
        provenance: Option<&GpuCanvasShaderProvenance>,
    ) -> bool {
        self.assets.get(&asset_id).is_some_and(|a| {
            if a.name != name || a.provenance.as_ref() != provenance {
                return false;
            }
            if a.artifact_bytes.as_ref() == bytes {
                return true;
            }
            provenance.is_none()
                && bytes.starts_with(&RSTB_MAGIC.to_le_bytes())
                && a.artifact_bytes.first() == Some(&0)
                && &a.artifact_bytes[1..] == bytes
        })
    }

    pub fn alloc_shader(
        &mut self,
        node: NodeIdx,
        owner_node: NodeIdx,
        role: ShaderNodeRole,
    ) -> ShaderId {
        let entry = ShaderEntry {
            alive: true,
            node,
            owner_node,
            role,
            name: String::new(),
            asset_id: None,
            asset_name: None,
            geometry_kind: ShaderGeometryKind::Quad,
            grid_columns: 16,
            grid_rows: 16,
            vertex_count: 3,
            instance_count: 1,
            paused: false,
            time_scale: 1.0,
            time: 0.0,
            last_dt: 0.0,
            has_feedback: false,
            depth: false,
            resolution_scale: 1.0,
            enabled: true,
            max_sample_offset: 0.0,
            opacity: 1.0,
            pointer: [0.0, 0.0],
            pointer_down: false,
            pointer_owner: None,
            scroll: [0.0, 0.0],
            dpi: self.pixel_ratio,
            dirty: true,
            draw_count: 0,
            last_error: None,
            surface_state: ShaderHookSurfaceState::default(),
            pass_states: CompactU64HashMap::new(),
            glyph_states: Vec::new(),
            last_cached_render: None,
            last_rendered_size: None,
        };
        let id = if let Some(reused) = self.free_shaders.pop() {
            if let Some(slot) = self.shaders.get_mut(reused.as_usize()) {
                *slot = entry;
            }
            reused
        } else {
            let id = ShaderId(self.shaders.len() as u32);
            self.shaders.push(entry);
            id
        };
        self.node_to_shader.insert(node, id);
        match role {
            ShaderNodeRole::Effect if owner_node.is_some() => {
                self.owner_to_effect.insert(owner_node, id);
            }
            ShaderNodeRole::Paint if owner_node.is_some() => {
                self.owner_to_paint.insert(owner_node, id);
            }
            _ => {}
        }
        id
    }

    pub fn retire_shader(&mut self, id: ShaderId) {
        self.retire_shader_into_pool(id, None);
    }

    pub fn retire_shader_into_pool<'p>(
        &mut self,
        id: ShaderId,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) {
        let Some(entry) = self.shaders.get_mut(id.as_usize()) else {
            return;
        };
        if !entry.alive {
            return;
        }
        entry.alive = false;
        let retired_surface_asset = (entry.role == ShaderNodeRole::Surface)
            .then_some(entry.asset_id)
            .flatten();
        self.node_to_shader.remove(&entry.node);
        if entry.role == ShaderNodeRole::Effect
            && self.owner_to_effect.get(&entry.owner_node) == Some(id)
        {
            self.owner_to_effect.remove(&entry.owner_node);
        }
        if entry.role == ShaderNodeRole::Paint
            && self.owner_to_paint.get(&entry.owner_node) == Some(id)
        {
            self.owner_to_paint.remove(&entry.owner_node);
        }
        if let Some(p) = pool {
            entry.surface_state.release_targets_into_pool(p);
            entry.pass_states.for_each_mut(|_, ps| {
                ps.release_targets_into_pool(p);
            });
            for gs in &mut entry.glyph_states {
                gs.release_targets_into_pool(p);
            }
        }
        entry.surface_state = ShaderHookSurfaceState::default();
        entry.pass_states.clear();
        entry.glyph_states.clear();
        entry.last_cached_render = None;
        entry.last_rendered_size = None;
        if let Some(old_aid) = retired_surface_asset {
            self.bump_surface_asset_count(Some(old_aid), None);
        }
        self.deferred_prewarm_done = false;
        self.free_shaders.push(id);
    }

    /// Returns `true` if any alive shader node (and its owner) is currently awake in `tree`.
    pub fn has_any_awake_shader(&self, tree: &TreeTable) -> bool {
        if self.shaders.is_empty() {
            return false;
        }
        self.shaders.iter().any(|entry| {
            entry.alive
                && tree.node_is_awake_in_tree(entry.node)
                && (entry.owner_node.is_none() || tree.node_is_awake_in_tree(entry.owner_node))
        })
    }

    pub fn shader(&self, id: ShaderId) -> Option<&ShaderEntry> {
        self.shaders.get(id.as_usize()).filter(|e| e.alive)
    }

    pub fn shader_mut(&mut self, id: ShaderId) -> Option<&mut ShaderEntry> {
        self.shaders.get_mut(id.as_usize()).filter(|e| e.alive)
    }

    #[inline]
    pub fn owner_effect(&self, owner_box: NodeIdx) -> Option<ShaderId> {
        let id = self.owner_to_effect.get(&owner_box)?;
        self.shader(id).map(|_| id)
    }

    #[inline]
    pub fn owner_paint(&self, owner_node: NodeIdx) -> Option<ShaderId> {
        let id = self.owner_to_paint.get(&owner_node)?;
        self.shader(id).map(|_| id)
    }

    /// Returns the active, awake, non-collapsed `ShaderPaint` for `owner_node`.
    #[inline]
    pub fn owner_paint_awake(&self, owner_node: NodeIdx, tree: &TreeTable) -> Option<ShaderId> {
        let id = self.owner_paint(owner_node)?;
        let entry = self.shader(id)?;
        let flags = tree.flags(entry.node);
        if flags.intersects(crate::tree::NodeFlags(
            crate::tree::NodeFlags::ASLEEP.0 | crate::tree::NodeFlags::COLLAPSED.0,
        )) {
            return None;
        }
        Some(id)
    }

    /// Unified render-target memory preflight for a shader instance across its
    /// optional `ShaderEffect` layer capture canvas (`capture_dims`) and either its
    /// primary pass or all active child `ShaderPass` targets (including feedback
    /// ping-pong surfaces and per-pass `resolution_scale` / `dpi`).
    ///
    /// Returns `None` if `id` is not alive or exceeds `MAX_SHADER_PASSES`.
    pub fn estimate_total_target_bytes(
        &self,
        id: ShaderId,
        width: f32,
        height: f32,
        capture_dims: Option<(u32, u32)>,
    ) -> Option<u64> {
        let entry = self.shader(id)?;
        let dpi = entry.dpi.max(1.0);
        let mut total_bytes = capture_dims.map_or(0u64, |(cw, ch)| {
            u64::from(cw)
                .saturating_mul(u64::from(ch))
                .saturating_mul(4)
        });

        let mut active_passes: Vec<(u32, usize, u32, f32, bool)> = self
            .passes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alive && p.owner == id)
            .filter_map(|(idx, p)| {
                p.asset_id
                    .map(|aid| (p.pass_order, idx, aid, p.resolution_scale, p.has_feedback))
            })
            .collect();
        if active_passes.len() > MAX_SHADER_PASSES {
            return None;
        }
        crate::compact_sort::sort_by_key(&mut active_passes, |p| (p.0, p.1));

        let mut pass_bytes = 0u64;
        for (pass_pos, &(_, _, pass_aid, pass_scale, pass_feedback)) in
            active_passes.iter().enumerate()
        {
            let Some(pass_asset) = self.assets.get(&pass_aid) else {
                continue;
            };
            let pw = ((width * dpi * pass_scale).round() as u32).clamp(1, 4096);
            let ph = ((height * dpi * pass_scale).round() as u32).clamp(1, 4096);
            let child_depth = entry.role == ShaderNodeRole::Surface && entry.depth && pass_pos == 0;
            let child_bytes = estimate_multipass_target_bytes(
                pw,
                ph,
                &pass_asset.interface,
                pass_feedback,
                child_depth,
            )
            .ok()?;
            pass_bytes = pass_bytes.saturating_add(child_bytes);
        }

        if active_passes.is_empty() {
            let pw = ((width * dpi * entry.resolution_scale).round() as u32).clamp(1, 4096);
            let ph = ((height * dpi * entry.resolution_scale).round() as u32).clamp(1, 4096);
            let use_depth = entry.role == ShaderNodeRole::Surface && entry.depth;
            let primary_bytes =
                if let Some(asset) = entry.asset_id.and_then(|aid| self.assets.get(&aid)) {
                    estimate_multipass_target_bytes(
                        pw,
                        ph,
                        &asset.interface,
                        entry.has_feedback,
                        use_depth,
                    )
                    .ok()?
                } else {
                    let surfaces = if entry.has_feedback { 2u64 } else { 1u64 };
                    let color_bytes = u64::from(pw)
                        .saturating_mul(u64::from(ph))
                        .saturating_mul(4)
                        .saturating_mul(surfaces);
                    let depth_bytes = if use_depth {
                        u64::from(pw)
                            .saturating_mul(u64::from(ph))
                            .saturating_mul(4)
                    } else {
                        0
                    };
                    color_bytes.saturating_add(depth_bytes)
                };
            total_bytes = total_bytes.saturating_add(primary_bytes);
        } else {
            total_bytes = total_bytes.saturating_add(pass_bytes);
        }

        Some(total_bytes)
    }

    /// Returns the total render-target bytes an effect instance will allocate
    /// (capture canvas + output/feedback/pass targets) using the unified preflight.
    pub fn effect_total_target_bytes(
        &self,
        id: ShaderId,
        logical_w: f32,
        logical_h: f32,
        target_w: u32,
        target_h: u32,
    ) -> u64 {
        self.estimate_total_target_bytes(id, logical_w, logical_h, Some((target_w, target_h)))
            .unwrap_or(u64::MAX)
    }

    /// Marks the owning shader of input slot `slot_id` dirty (e.g. when a new
    /// decoded frame is uploaded to a `ShaderInputVideo` slot).
    pub fn mark_input_owner_dirty(&mut self, slot_id: u32) {
        if let Some(owner) = self
            .inputs
            .get(slot_id as usize)
            .filter(|s| s.alive)
            .map(|s| s.owner)
            && let Some(shader) = self.shaders.get_mut(owner.as_usize())
        {
            shader.dirty = true;
        }
    }

    pub fn alloc_input_slot(
        &mut self,
        owner: ShaderId,
        initial: ShaderInputSlotValue,
        video_id: Option<VideoId>,
    ) -> u32 {
        let slot = ShaderInputSlot {
            alive: true,
            owner,
            name: String::new(),
            value: initial,
            video_id,
        };
        let slot_id = if let Some(reused) = self.free_inputs.pop() {
            if let Some(dst) = self.inputs.get_mut(reused as usize) {
                *dst = slot;
            }
            reused
        } else {
            let id = self.inputs.len() as u32;
            self.inputs.push(slot);
            id
        };
        if let Some(s) = self.shaders.get_mut(owner.as_usize()) {
            s.dirty = true;
        }
        slot_id
    }

    pub fn input_slot(&self, slot_id: u32) -> Option<&ShaderInputSlot> {
        self.inputs.get(slot_id as usize).filter(|s| s.alive)
    }

    pub fn input_video_id(&self, slot_id: u32) -> Option<VideoId> {
        self.inputs
            .get(slot_id as usize)
            .filter(|s| s.alive)
            .and_then(|s| s.video_id)
    }

    pub fn retire_input_slot(&mut self, slot_id: u32) -> Option<VideoId> {
        let slot = self.inputs.get_mut(slot_id as usize)?;
        if !slot.alive {
            return None;
        }
        slot.alive = false;
        let owner = slot.owner;
        let vid = slot.video_id.take();
        self.free_inputs.push(slot_id);
        if let Some(s) = self.shaders.get_mut(owner.as_usize()) {
            s.dirty = true;
        }
        vid
    }

    pub fn alloc_pass(&mut self, node: NodeIdx, owner: ShaderId) -> u32 {
        let entry = ShaderPassEntry {
            alive: true,
            node,
            owner,
            asset_id: None,
            asset_name: None,
            pass_order: 0,
            resolution_scale: 1.0,
            has_feedback: false,
        };
        let pass_id = if let Some(reused) = self.free_passes.pop() {
            if let Some(dst) = self.passes.get_mut(reused as usize) {
                *dst = entry;
            }
            reused
        } else {
            let id = self.passes.len() as u32;
            self.passes.push(entry);
            id
        };
        if let Some(s) = self.shaders.get_mut(owner.as_usize()) {
            s.pass_states.remove(&pass_id);
            s.dirty = true;
        }
        pass_id
    }

    pub fn retire_pass(&mut self, pass_id: u32) {
        let Some(pass) = self.passes.get_mut(pass_id as usize) else {
            return;
        };
        if !pass.alive {
            return;
        }
        pass.alive = false;
        let owner = pass.owner;
        self.deferred_prewarm_done = false;
        self.free_passes.push(pass_id);
        if let Some(s) = self.shaders.get_mut(owner.as_usize()) {
            s.pass_states.remove(&pass_id);
            s.dirty = true;
        }
    }

    fn resolve_asset_ref(&self, value: BorrowedValue<'_>) -> (Option<u32>, Option<String>) {
        match value {
            BorrowedValue::Unsigned(v) => (if v == u32::MAX { None } else { Some(v) }, None),
            BorrowedValue::Asset(name) => {
                let id = self.asset_names.get(name);
                (id, Some(name.to_owned()))
            }
            BorrowedValue::Text(name) => {
                let id = self.asset_names.get(name);
                (id, Some(name.to_owned()))
            }
            _ => (None, None),
        }
    }

    pub fn set_shader_property(
        &mut self,
        id: ShaderId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let resolved_asset = if matches!(
            property,
            PROP_SHADER_DRAWABLE_ASSET_ID
                | PROP_SHADER_EFFECT_ASSET_ID
                | PROP_SHADER_PAINT_ASSET_ID
        ) {
            Some(self.resolve_asset_ref(value))
        } else {
            None
        };
        let Some(entry) = self.shaders.get_mut(id.as_usize()).filter(|e| e.alive) else {
            return false;
        };
        match property {
            PROP_COMPONENT_NAME => {
                if let BorrowedValue::Text(name) = value {
                    entry.name = name.to_owned();
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_ASSET_ID
            | PROP_SHADER_EFFECT_ASSET_ID
            | PROP_SHADER_PAINT_ASSET_ID => {
                if let Some((aid, aname)) = resolved_asset {
                    let prev_aid = entry.asset_id;
                    let is_surface = entry.role == ShaderNodeRole::Surface;
                    if prev_aid != aid {
                        entry.surface_state.invalidate_feedback_history();
                        for gs in &mut entry.glyph_states {
                            gs.invalidate_feedback_history();
                        }
                        entry.pass_states.for_each_mut(|_, ps| {
                            ps.invalidate_feedback_history();
                        });
                    }
                    entry.asset_id = aid;
                    entry.asset_name = aname;
                    entry.dirty = true;
                    if is_surface {
                        self.bump_surface_asset_count(prev_aid, aid);
                    }
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_GEOMETRY_KIND | PROP_SHADER_EFFECT_GEOMETRY_KIND => {
                if let BorrowedValue::Unsigned(v) = value
                    && let Some(kind) = ShaderGeometryKind::from_wire(v as u8)
                {
                    entry.geometry_kind = kind;
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_GRID_COLUMNS | PROP_SHADER_EFFECT_GRID_COLUMNS => {
                if let BorrowedValue::Unsigned(v) = value {
                    entry.grid_columns = v.clamp(1, 256);
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_GRID_ROWS | PROP_SHADER_EFFECT_GRID_ROWS => {
                if let BorrowedValue::Unsigned(v) = value {
                    entry.grid_rows = v.clamp(1, 256);
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_INSTANCE_COUNT => {
                if let BorrowedValue::Unsigned(v) = value {
                    entry.instance_count = v.clamp(1, 65_536);
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_VERTEX_COUNT => {
                if let BorrowedValue::Unsigned(v) = value {
                    entry.vertex_count = v.clamp(1, 65_536);
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_PAUSED | PROP_SHADER_EFFECT_PAUSED | PROP_SHADER_PAINT_PAUSED => {
                if let Some(b) = value_as_bool(value) {
                    entry.paused = b;
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_TIME_SCALE
            | PROP_SHADER_EFFECT_TIME_SCALE
            | PROP_SHADER_PAINT_TIME_SCALE => {
                if let Some(v) = value_as_f32(value) {
                    entry.time_scale = if v.is_finite() { v } else { 1.0 };
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_HAS_FEEDBACK => {
                if let Some(b) = value_as_bool(value) {
                    entry.has_feedback = b;
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_DEPTH => {
                if let Some(b) = value_as_bool(value) {
                    entry.depth = b;
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_DRAWABLE_RESOLUTION_SCALE | PROP_SHADER_EFFECT_RESOLUTION_SCALE => {
                if let Some(v) = value_as_f32(value) {
                    entry.resolution_scale = if v.is_finite() {
                        v.clamp(0.25, 2.0)
                    } else {
                        1.0
                    };
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_EFFECT_ENABLED => {
                if let Some(b) = value_as_bool(value) {
                    entry.enabled = b;
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET => {
                if let Some(v) = value_as_f32(value) {
                    entry.max_sample_offset = if v.is_finite() { v.max(0.0) } else { 0.0 };
                    entry.dirty = true;
                    return true;
                }
            }
            PROP_SHADER_PAINT_OPACITY => {
                if let Some(v) = value_as_f32(value) {
                    entry.opacity = if v.is_finite() {
                        v.clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    entry.dirty = true;
                    return true;
                }
            }
            _ => {}
        }
        false
    }

    pub fn set_input_property(
        &mut self,
        slot_id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(slot) = self.inputs.get_mut(slot_id as usize).filter(|s| s.alive) else {
            return false;
        };
        let owner = slot.owner;
        let changed = match property {
            PROP_COMPONENT_NAME => {
                if let BorrowedValue::Text(name) = value {
                    slot.name = name.to_owned();
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_INPUT_FLOAT_VALUE => {
                if let Some(v) = value_as_f32(value) {
                    slot.value = ShaderInputSlotValue::Float(v);
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_INPUT_VEC2_X | PROP_SHADER_INPUT_VEC2_Y => {
                if let Some(v) = value_as_f32(value) {
                    let mut arr = match slot.value {
                        ShaderInputSlotValue::Vec2(a) => a,
                        _ => [0.0; 2],
                    };
                    arr[usize::from(property == PROP_SHADER_INPUT_VEC2_Y)] = v;
                    slot.value = ShaderInputSlotValue::Vec2(arr);
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_INPUT_VEC3_X | PROP_SHADER_INPUT_VEC3_Y | PROP_SHADER_INPUT_VEC3_Z => {
                if let Some(v) = value_as_f32(value) {
                    let mut arr = match slot.value {
                        ShaderInputSlotValue::Vec3(a) => a,
                        _ => [0.0; 3],
                    };
                    let idx = match property {
                        PROP_SHADER_INPUT_VEC3_X => 0,
                        PROP_SHADER_INPUT_VEC3_Y => 1,
                        _ => 2,
                    };
                    arr[idx] = v;
                    slot.value = ShaderInputSlotValue::Vec3(arr);
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_INPUT_VEC4_X
            | PROP_SHADER_INPUT_VEC4_Y
            | PROP_SHADER_INPUT_VEC4_Z
            | PROP_SHADER_INPUT_VEC4_W => {
                if let Some(v) = value_as_f32(value) {
                    let mut arr = match slot.value {
                        ShaderInputSlotValue::Vec4(a) => a,
                        _ => [0.0; 4],
                    };
                    let idx = match property {
                        PROP_SHADER_INPUT_VEC4_X => 0,
                        PROP_SHADER_INPUT_VEC4_Y => 1,
                        PROP_SHADER_INPUT_VEC4_Z => 2,
                        _ => 3,
                    };
                    arr[idx] = v;
                    slot.value = ShaderInputSlotValue::Vec4(arr);
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_INPUT_COLOR_VALUE => match value {
                BorrowedValue::Color(c) | BorrowedValue::Unsigned(c) => {
                    slot.value = ShaderInputSlotValue::Color(c);
                    true
                }
                _ => false,
            },
            PROP_SHADER_INPUT_BOOL_VALUE => {
                if let Some(b) = value_as_bool(value) {
                    slot.value = ShaderInputSlotValue::Bool(b);
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_INPUT_INT_VALUE => match value {
                BorrowedValue::Unsigned(u) => {
                    slot.value = ShaderInputSlotValue::Uint(u);
                    true
                }
                BorrowedValue::Number(v) if v.is_finite() => {
                    if v >= 0.0 && v <= u32::MAX as f32 && v > i32::MAX as f32 {
                        slot.value = ShaderInputSlotValue::Uint(v.round() as u32);
                    } else {
                        slot.value = ShaderInputSlotValue::Int(v.round() as i32);
                    }
                    true
                }
                _ => false,
            },
            PROP_SHADER_INPUT_IMAGE_ASSET_ID => match value {
                BorrowedValue::Asset(name) | BorrowedValue::Text(name) => {
                    slot.value = ShaderInputSlotValue::ImageAsset(
                        (!name.is_empty()).then(|| ShaderAssetRef::Name(name.to_owned())),
                    );
                    true
                }
                BorrowedValue::Unsigned(v) => {
                    slot.value = ShaderInputSlotValue::ImageAsset(
                        (v != u32::MAX).then_some(ShaderAssetRef::Id(v)),
                    );
                    true
                }
                _ => false,
            },
            PROP_SHADER_INPUT_VIDEO_ASSET_ID => match value {
                BorrowedValue::Asset(name) | BorrowedValue::Text(name) => {
                    slot.value = ShaderInputSlotValue::VideoAsset(
                        (!name.is_empty()).then(|| ShaderAssetRef::Name(name.to_owned())),
                    );
                    true
                }
                BorrowedValue::Unsigned(v) => {
                    slot.value = ShaderInputSlotValue::VideoAsset(
                        (v != u32::MAX).then_some(ShaderAssetRef::Id(v)),
                    );
                    true
                }
                _ => false,
            },
            _ => false,
        };
        if changed && let Some(s) = self.shaders.get_mut(owner.as_usize()) {
            s.dirty = true;
        }
        changed
    }

    pub fn set_pass_property(
        &mut self,
        pass_id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let resolved_asset = if property == PROP_SHADER_PASS_ASSET_ID {
            Some(self.resolve_asset_ref(value))
        } else {
            None
        };
        let Some(pass) = self.passes.get_mut(pass_id as usize).filter(|p| p.alive) else {
            return false;
        };
        let owner = pass.owner;
        let changed = match property {
            PROP_SHADER_PASS_ASSET_ID => {
                if let Some((aid, aname)) = resolved_asset {
                    let asset_changed = pass.asset_id != aid;
                    pass.asset_id = aid;
                    pass.asset_name = aname;
                    if asset_changed && let Some(s) = self.shaders.get_mut(owner.as_usize()) {
                        s.pass_states.remove(&pass_id);
                    }
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_PASS_ORDER => {
                if let BorrowedValue::Unsigned(v) = value {
                    pass.pass_order = v;
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_PASS_RESOLUTION_SCALE => {
                if let Some(v) = value_as_f32(value) {
                    pass.resolution_scale = if v.is_finite() {
                        v.clamp(0.25, 2.0)
                    } else {
                        1.0
                    };
                    true
                } else {
                    false
                }
            }
            PROP_SHADER_PASS_HAS_FEEDBACK => {
                if let Some(b) = value_as_bool(value) {
                    pass.has_feedback = b;
                    true
                } else {
                    false
                }
            }
            _ => false,
        };
        if changed && let Some(s) = self.shaders.get_mut(owner.as_usize()) {
            s.dirty = true;
        }
        changed
    }

    /// Advances shader clocks by `dt` seconds ONLY for live, awake, unpaused
    /// shaders whose reflected `NXIF` `reads.uses_time` flag is true (or that
    /// own a pass with `reads.uses_time == true`). Static shaders pay zero
    /// idle cost and never trigger redraws.
    ///
    /// When `reduce_motion` is `true`, continuous `nux.time` advancement is
    /// frozen and `uses_time`-only shaders do not report `needs_redraw`.
    /// When `dt == 0.0` (e.g. intra-frame settle steps), `last_dt` is preserved
    /// so `nux.dt` still reflects the presentation frame delta.
    pub fn advance(
        &mut self,
        dt: f32,
        reduce_motion: bool,
        tree: &TreeTable,
    ) -> ShaderAdvanceStats {
        self.reduce_motion = reduce_motion;
        if self.shaders.is_empty() || !dt.is_finite() || dt < 0.0 {
            return ShaderAdvanceStats::default();
        }
        let mut stats = ShaderAdvanceStats::default();
        for i in 0..self.shaders.len() {
            let (alive, node, role, enabled, paused, asset_id) = {
                let s = &self.shaders[i];
                (s.alive, s.node, s.role, s.enabled, s.paused, s.asset_id)
            };
            if !alive || paused || (role == ShaderNodeRole::Effect && !enabled) {
                continue;
            }
            if !tree.node_is_awake_in_tree(node) {
                continue;
            }
            let id = ShaderId(i as u32);
            let mut uses_time = asset_id
                .and_then(|aid| self.assets.get(&aid))
                .is_some_and(|a| a.interface.reads.uses_time);
            let mut uses_feedback = self.shaders[i].has_feedback
                || asset_id
                    .and_then(|aid| self.assets.get(&aid))
                    .is_some_and(|a| a.interface.effective_uses_prev());
            for p in &self.passes {
                if p.alive && p.owner == id {
                    if p.has_feedback {
                        uses_feedback = true;
                    }
                    if let Some(a) = p.asset_id.and_then(|aid| self.assets.get(&aid)) {
                        if a.interface.reads.uses_time {
                            uses_time = true;
                        }
                        if a.interface.effective_uses_prev() {
                            uses_feedback = true;
                        }
                    }
                }
            }
            let active_time = uses_time && !reduce_motion;
            if !active_time && !uses_feedback {
                if uses_time
                    && reduce_motion
                    && dt > 0.0
                    && let Some(s) = self.shaders.get_mut(i)
                {
                    s.last_dt = 0.0;
                }
                continue;
            }
            if let Some(s) = self.shaders.get_mut(i) {
                if active_time && dt > 0.0 {
                    let scaled_dt = dt * s.time_scale;
                    s.last_dt = scaled_dt;
                    s.time += scaled_dt;
                    stats.ticked += 1;
                }
                s.dirty = true;
                stats.needs_redraw = true;
            }
        }
        stats
    }

    /// Returns true if any live, awake, unpaused shader currently reads `nux.time`
    /// or requires continuous feedback redraws (`nux_prev`).
    pub fn has_active_time_shaders(&self, tree: &TreeTable) -> bool {
        self.has_active_redraw_shaders(false, tree)
    }

    /// Returns true if any live, awake, unpaused shader currently requires
    /// continuous redraws under the given `reduce_motion` setting.
    pub fn has_active_redraw_shaders(&self, reduce_motion: bool, tree: &TreeTable) -> bool {
        if self.shaders.is_empty() {
            return false;
        }
        for (i, s) in self.shaders.iter().enumerate() {
            if !s.alive || s.paused || (s.role == ShaderNodeRole::Effect && !s.enabled) {
                continue;
            }
            if !tree.node_is_awake_in_tree(s.node) {
                continue;
            }
            if s.has_feedback
                || s.asset_id
                    .and_then(|aid| self.assets.get(&aid))
                    .is_some_and(|a| {
                        (!reduce_motion && a.interface.reads.uses_time)
                            || a.interface.effective_uses_prev()
                    })
            {
                return true;
            }
            let id = ShaderId(i as u32);
            if self.passes.iter().any(|p| {
                p.alive
                    && p.owner == id
                    && (p.has_feedback
                        || p.asset_id
                            .and_then(|aid| self.assets.get(&aid))
                            .is_some_and(|a| {
                                (!reduce_motion && a.interface.reads.uses_time)
                                    || a.interface.effective_uses_prev()
                            }))
            }) {
                return true;
            }
        }
        false
    }

    /// Sweeps dead-canvas BindGroup and wrapped-view caches registered on the
    /// active ORE context only if a pooled canvas was evicted since the last
    /// sweep (O(1) no-op on steady-state frames and across sibling scenes).
    pub fn sweep_dead_canvas_caches_if_evicted(&self) {
        self.gpu_cache.sweep_dead_canvas_caches_if_evicted();
    }

    /// Releases cached GPU render targets (front, feedback `prev`, multi-pass
    /// intermediates, depth buffer, child `ShaderPass` states, glyph states,
    /// and `ShaderEffect` layer capture canvas) for one shader instance.
    pub fn release_targets(&mut self, id: ShaderId) {
        if let Some(entry) = self.shaders.get_mut(id.as_usize()).filter(|e| e.alive) {
            entry.surface_state.release_targets();
            entry.pass_states.clear();
            entry.glyph_states.clear();
            entry.last_cached_render = None;
            entry.last_rendered_size = None;
            entry.dirty = true;
        }
    }

    /// Releases cached GPU render targets for every live shader currently asleep
    /// in `tree` (called on full scene sleep). Also clears the content-keyed
    /// shared static shader cache so full sleep releases all retained GPU memory.
    pub fn release_asleep_targets(&mut self, tree: &TreeTable) -> usize {
        self.clear_shared_static_cache();
        self.release_asleep_targets_into_pool(tree, None)
    }

    /// Releases cached GPU render targets for every live shader currently asleep
    /// in `tree`, recycling retained [`RenderCanvasHandle`]s back into `pool`
    /// so waking or sibling shaders reuse existing GPU textures with zero allocs.
    pub fn release_asleep_targets_into_pool<'p>(
        &mut self,
        tree: &TreeTable,
        mut pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) -> usize {
        if self.shaders.is_empty() {
            return 0;
        }
        let mut released = 0usize;
        for entry in &mut self.shaders {
            if !entry.alive || tree.node_is_awake_in_tree(entry.node) {
                continue;
            }
            let had_targets = entry.surface_state.has_retained_targets()
                || !entry.pass_states.is_empty()
                || !entry.glyph_states.is_empty();
            if had_targets {
                if let Some(p) = pool.as_deref_mut() {
                    entry.surface_state.release_targets_into_pool(p);
                    entry.pass_states.for_each_mut(|_, ps| {
                        ps.release_targets_into_pool(p);
                    });
                    for gs in &mut entry.glyph_states {
                        gs.release_targets_into_pool(p);
                    }
                } else {
                    entry.surface_state.release_targets();
                }
                entry.pass_states.clear();
                entry.glyph_states.clear();
                entry.last_cached_render = None;
                entry.last_rendered_size = None;
                entry.dirty = true;
                released = released.saturating_add(1);
            } else if entry.surface_state.has_cached_user_textures() {
                // Transient pooled shaders have no retained front/prev target,
                // yet cached Group 1 bind groups can still retain replaced user
                // image assets and wrapped texture views while sleeping.
                entry.surface_state.release_user_texture_caches();
                entry.dirty = true;
                released = released.saturating_add(1);
            }
        }
        released
    }

    /// Updates pointer coordinates on `node`'s shader (if it exists and reads
    /// `nux.pointer` / `nux.pointer_down`). Returns true if it dirtied a shader.
    pub fn notify_pointer(
        &mut self,
        node: NodeIdx,
        local_x: f32,
        local_y: f32,
        down: bool,
    ) -> bool {
        let Some(id) = self.node_to_shader.get(&node) else {
            return false;
        };
        let uses_pointer = self
            .shader(id)
            .and_then(|s| s.asset_id)
            .and_then(|aid| self.assets.get(&aid))
            .is_some_and(|a| a.interface.reads.uses_pointer);
        let Some(s) = self.shaders.get_mut(id.as_usize()) else {
            return false;
        };
        s.pointer = [local_x, local_y];
        s.pointer_down = down;
        if uses_pointer {
            s.dirty = true;
            return true;
        }
        false
    }

    /// Dispatches a scene pointer event `(x, y, down_override)` to every live,
    /// awake, visible shader whose reflected interface reads `nux.pointer_*`,
    /// converting world coordinates into each shader box's normalized `[0, 1]` UV space.
    /// Pass `Some(true)` on pointer down, `None` on pointer move (preserving current
    /// pressed state), and `Some(false)` on pointer up/cancel.
    pub fn dispatch_pointer(
        &mut self,
        x: f32,
        y: f32,
        pointer_id: i32,
        down_override: Option<bool>,
        tree: &TreeTable,
        layout: &crate::layout::LayoutTable,
        transforms: &crate::transform::TransformTable,
    ) -> bool {
        if self.shaders.is_empty() {
            return false;
        }
        let mut any_changed = false;
        for (idx, s) in self.shaders.iter_mut().enumerate() {
            if !s.alive {
                continue;
            }
            let sid = ShaderId(idx as u32);
            let uses_pointer = s
                .asset_id
                .and_then(|aid| self.assets.get(&aid))
                .is_some_and(|a| a.interface.reads.uses_pointer)
                || self.passes.iter().any(|p| {
                    p.alive
                        && p.owner == sid
                        && p.asset_id
                            .and_then(|aid| self.assets.get(&aid))
                            .is_some_and(|a| a.interface.reads.uses_pointer)
                });
            if !uses_pointer {
                continue;
            }
            // If another pointer currently owns a press on this shader, ignore
            // unrelated pointers so a second finger cannot clear or overwrite it.
            if let Some(owner_id) = s.pointer_owner
                && owner_id != pointer_id
            {
                continue;
            }
            // Always release matching pointer ownership on up/cancel even if the
            // shader became hidden, asleep, or singular since pointer down.
            if down_override == Some(false) && s.pointer_owner == Some(pointer_id) {
                s.pointer_down = false;
                s.pointer_owner = None;
                s.dirty = true;
                any_changed = true;
            }
            let target_node = match s.role {
                ShaderNodeRole::Surface => s.node,
                ShaderNodeRole::Effect | ShaderNodeRole::Paint => {
                    if s.owner_node.is_some() {
                        s.owner_node
                    } else {
                        tree.parent(s.node)
                    }
                }
            };
            if !target_node.is_some() {
                continue;
            }
            if !tree.node_is_awake_in_tree(target_node) || !tree.node_is_css_visible(target_node) {
                continue;
            }
            let (w, h) = if tree.kind(target_node).is_layout_box() {
                let rect = layout.solved_rect(crate::id::BoxId(tree.payload(target_node)));
                (rect.width, rect.height)
            } else {
                let leaf = layout.leaf_solved_rect(target_node);
                if leaf.width > 0.0 && leaf.height > 0.0 {
                    (leaf.width, leaf.height)
                } else {
                    let ni = target_node.as_usize();
                    let tw = transforms.width.get(ni).copied().unwrap_or(0.0);
                    let th = transforms.height.get(ni).copied().unwrap_or(0.0);
                    if tw > 0.0 && th > 0.0 {
                        (tw, th)
                    } else {
                        let parent = tree.parent(target_node);
                        if parent.is_some() && tree.kind(parent).is_layout_box() {
                            let pr = layout.solved_rect(crate::id::BoxId(tree.payload(parent)));
                            (pr.width, pr.height)
                        } else {
                            (0.0, 0.0)
                        }
                    }
                }
            };
            if w <= 0.0 || h <= 0.0 {
                continue;
            }
            let world = transforms.world(target_node);
            let mut inv = Mat2D::default();
            if !world.invert(&mut inv) {
                continue;
            }
            let m = inv.values();
            let lx = m[0] * x + m[2] * y + m[4];
            let ly = m[1] * x + m[3] * y + m[5];
            let inside = lx >= 0.0 && lx <= w && ly >= 0.0 && ly <= h;
            let (next_down, next_owner) = match down_override {
                Some(true) => {
                    if inside {
                        (true, Some(pointer_id))
                    } else {
                        (false, None)
                    }
                }
                Some(false) => (false, None),
                None => (s.pointer_down, s.pointer_owner),
            };
            let next_pointer = if inside || next_down {
                [(lx / w).clamp(0.0, 1.0), (ly / h).clamp(0.0, 1.0)]
            } else {
                [-1.0, -1.0]
            };
            if (s.pointer[0] - next_pointer[0]).abs() > 1e-4
                || (s.pointer[1] - next_pointer[1]).abs() > 1e-4
                || s.pointer_down != next_down
                || s.pointer_owner != next_owner
            {
                s.pointer = next_pointer;
                s.pointer_down = next_down;
                s.pointer_owner = next_owner;
                s.dirty = true;
                any_changed = true;
            }
        }
        any_changed
    }

    /// Clears any active pointer press across all shaders (e.g. pointer cancel without ID).
    pub fn clear_pointer_presses(&mut self) -> bool {
        let mut any = false;
        for s in &mut self.shaders {
            if s.alive && (s.pointer_down || s.pointer_owner.is_some()) {
                s.pointer_down = false;
                s.pointer_owner = None;
                s.pointer = [-1.0, -1.0];
                s.dirty = true;
                any = true;
            }
        }
        any
    }

    /// Collects all live uniform inputs belonging to `id`.
    pub fn collect_uniform_inputs(&self, id: ShaderId) -> HashMap<String, ShaderUniformValue> {
        let mut out = HashMap::new();
        for slot in &self.inputs {
            if slot.alive
                && slot.owner == id
                && !slot.name.is_empty()
                && let Some(uval) = slot.value.to_uniform_value()
            {
                out.insert(slot.name.clone(), uval);
            }
        }
        out
    }

    fn collect_uniform_inputs_compact(
        &self,
        id: ShaderId,
    ) -> CompactStringHashMap<ShaderUniformValue> {
        let mut out = CompactStringHashMap::new();
        for slot in &self.inputs {
            if slot.alive
                && slot.owner == id
                && !slot.name.is_empty()
                && let Some(uval) = slot.value.to_uniform_value()
            {
                out.insert(slot.name.clone(), uval);
            }
        }
        out
    }

    /// Packs Group 0 [`NuxFrameUniforms`] and Group 1 `Inputs` UBO bytes for `id`.
    pub fn pack_frame_and_inputs(
        &self,
        id: ShaderId,
        width: f32,
        height: f32,
    ) -> Option<(NuxFrameUniforms, Vec<u8>)> {
        let entry = self.shader(id)?;
        let asset = entry.asset_id.and_then(|aid| self.assets.get(&aid))?;
        let frame = NuxFrameUniforms {
            size: [width.max(0.0), height.max(0.0)],
            time: entry.time,
            dt: entry.last_dt,
            pointer: entry.pointer,
            pointer_down: if entry.pointer_down { 1.0 } else { 0.0 },
            dpi: entry.dpi.max(1.0),
            scroll: entry.scroll,
            _pad0: [0.0, 0.0],
            safe_area: [0.0; 4],
            ..NuxFrameUniforms::default()
        };
        let overrides = self.collect_uniform_inputs_compact(id);
        let inputs_ubo = asset
            .interface
            .pack_inputs_ubo_dyn(&|name| overrides.get(name).copied());
        Some((frame, inputs_ubo))
    }

    /// Returns whether `ShaderEffect` `id` is alive, enabled, and bound to a valid asset.
    pub fn is_effect_active(&self, id: ShaderId) -> bool {
        let Some(entry) = self.shader(id) else {
            return false;
        };
        entry.role == ShaderNodeRole::Effect
            && entry.enabled
            && entry
                .asset_id
                .is_some_and(|aid| self.assets.contains_key(&aid))
    }

    pub fn effect_sample_offset(&self, id: ShaderId) -> f32 {
        self.shader(id)
            .map_or(0.0, |e| e.max_sample_offset.max(0.0))
    }

    pub fn effect_resolution_scale(&self, id: ShaderId) -> f32 {
        self.shader(id)
            .map_or(1.0, |e| e.resolution_scale.clamp(0.25, 2.0))
    }

    /// Returns `true` when `ShaderEffect` `id` can safely sample `nux_layer`
    /// from a 64px-bucketed offscreen capture canvas whose backing dimensions
    /// exceed its active `(exact_w, exact_h)` sub-rect.
    ///
    /// Requires explicit compiler proof (`reads.supports_layer_subrect`) so
    /// legacy precompiled artifacts (bit 6 = 0) and unnamed `@group(0) @binding(1)`
    /// layer bindings always remain on exact-size capture.
    pub(crate) fn effect_supports_bucketed_layer(&self, id: ShaderId) -> bool {
        let Some(entry) = self.shader(id) else {
            return false;
        };
        let Some(asset) = entry.asset_id.and_then(|aid| self.assets.get(&aid)) else {
            return false;
        };
        let mut child_passes: Vec<(u32, u32, u32)> = self
            .passes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alive && p.owner == id)
            .filter_map(|(idx, p)| p.asset_id.map(|aid| (p.pass_order, idx as u32, aid)))
            .collect();
        if !child_passes.is_empty() {
            crate::compact_sort::sort_by_key(&mut child_passes, |p| (p.0, p.1));
            if let Some(&(_, _, first_aid)) = child_passes.first() {
                let Some(first_asset) = self.assets.get(&first_aid) else {
                    return false;
                };
                return first_asset.interface.reads.supports_layer_subrect;
            }
        }
        asset.interface.reads.supports_layer_subrect
    }

    /// Predicts the exact active pixel dimensions `(pixel_w, pixel_h)` that
    /// `draw_shader_inner` will render into a retained ORE canvas for `id`,
    /// returning `None` if `id` is ineligible (paint role, disabled effect,
    /// missing asset, budget overflow, or non-1x final inline `@pass`).
    pub(crate) fn predict_direct_backdrop_pixel_size(
        &self,
        id: ShaderId,
        width: f32,
        height: f32,
        capture_dims: Option<(u32, u32)>,
    ) -> Option<(u32, u32)> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        let entry = self.shader(id)?;
        if entry.role == ShaderNodeRole::Paint {
            return None;
        }
        if entry.role == ShaderNodeRole::Effect && !entry.enabled {
            return None;
        }
        let aid = entry.asset_id?;
        let asset = self.assets.get(&aid)?;
        let dpi = entry.dpi.max(1.0);
        let mut child_passes: Vec<(u32, u32, u32, f32)> = self
            .passes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alive && p.owner == id)
            .filter_map(|(pass_idx, p)| {
                p.asset_id
                    .map(|pass_aid| (p.pass_order, pass_idx as u32, pass_aid, p.resolution_scale))
            })
            .collect();
        if child_passes.len() > MAX_SHADER_PASSES {
            return None;
        }
        let total_target_bytes = self.estimate_total_target_bytes(id, width, height, capture_dims)?;
        if total_target_bytes > MAX_SHADER_AGGREGATE_TARGET_BYTES {
            return None;
        }
        if child_passes.is_empty() {
            if let Some(last_inline) = asset.interface.passes.last()
                && (last_inline.scale - 1.0).abs() > 1e-4
            {
                return None;
            }
            let pixel_w = ((width * dpi * entry.resolution_scale).round() as u32).clamp(1, 4096);
            let pixel_h = ((height * dpi * entry.resolution_scale).round() as u32).clamp(1, 4096);
            Some((pixel_w, pixel_h))
        } else {
            crate::compact_sort::sort_by_key(&mut child_passes, |p| (p.0, p.1));
            let &(_, _, pass_aid, pass_scale) = child_passes
                .iter()
                .rev()
                .find(|&&(_, _, pass_aid, _)| self.assets.contains_key(&pass_aid))?;
            if let Some(pass_asset) = self.assets.get(&pass_aid)
                && let Some(last_inline) = pass_asset.interface.passes.last()
                && (last_inline.scale - 1.0).abs() > 1e-4
            {
                return None;
            }
            let pw = ((width * dpi * pass_scale).round() as u32).clamp(1, 4096);
            let ph = ((height * dpi * pass_scale).round() as u32).clamp(1, 4096);
            Some((pw, ph))
        }
    }

    /// Returns true if `id`'s resolved `NXIF` interface reads `NuxPaint.stroke_uv`.
    pub fn paint_uses_stroke_uv(&self, id: ShaderId) -> bool {
        self.shader(id)
            .and_then(|e| e.asset_id)
            .and_then(|aid| self.assets.get(&aid))
            .is_some_and(|a| a.interface.reads.uses_stroke_uv)
    }

    /// Returns true if `id`'s resolved `NXIF` interface reads per-glyph paint
    /// metadata and requests separate-glyph shaping (`reads.separate_glyphs`).
    pub fn paint_separate_glyphs(&self, id: ShaderId) -> bool {
        self.shader(id)
            .and_then(|e| e.asset_id)
            .and_then(|aid| self.assets.get(&aid))
            .is_some_and(|a| a.interface.reads.separate_glyphs)
    }

    /// Returns all live owner nodes that currently have a `ShaderPaint` attached.
    pub fn paint_owner_nodes(&self) -> Vec<NodeIdx> {
        self.owner_to_paint.keys().collect()
    }

    /// Shrinks per-glyph retained GPU surface states on `id` to `glyph_count`
    /// so text edits that reduce glyph count do not retain stale GPU targets.
    pub fn trim_glyph_states(&mut self, id: ShaderId, glyph_count: usize) {
        if let Some(entry) = self.shaders.get_mut(id.as_usize()).filter(|e| e.alive) {
            entry.glyph_states.truncate(glyph_count);
        }
    }

    /// Estimates the aggregate GPU render-target bytes across all laid-out glyphs
    /// for a text `ShaderPaint` (including feedback ping-pong surfaces when
    /// `has_feedback || reads.uses_prev`, and any active child `ShaderPass` targets).
    ///
    /// Returns `None` if `id` is not alive or exceeds `MAX_SHADER_PASSES`.
    pub fn estimate_glyph_batch_target_bytes(
        &self,
        id: ShaderId,
        glyph_boxes: &[[f32; 4]],
    ) -> Option<u64> {
        let entry = self.shader(id)?;
        let dpi = entry.dpi.max(1.0);

        let mut active_passes: Vec<(u32, f32, bool)> = Vec::new();
        for p in &self.passes {
            if !p.alive || p.owner != id {
                continue;
            }
            let Some(pass_aid) = p.asset_id else {
                continue;
            };
            if active_passes.len() >= MAX_SHADER_PASSES {
                return None;
            }
            active_passes.push((pass_aid, p.resolution_scale, p.has_feedback));
        }

        let primary_asset = entry.asset_id.and_then(|aid| self.assets.get(&aid));

        let mut total_bytes = 0u64;
        for &[_, _, gw, gh] in glyph_boxes {
            if !gw.is_finite() || !gh.is_finite() || gw <= 0.0 || gh <= 0.0 {
                continue;
            }
            if active_passes.is_empty() {
                let pw = ((gw * dpi * entry.resolution_scale).round() as u32).clamp(1, 4096);
                let ph = ((gh * dpi * entry.resolution_scale).round() as u32).clamp(1, 4096);
                let glyph_bytes = if let Some(asset) = primary_asset {
                    estimate_multipass_target_bytes(
                        pw,
                        ph,
                        &asset.interface,
                        entry.has_feedback,
                        false,
                    )
                    .ok()?
                } else {
                    let surfaces = if entry.has_feedback { 2u64 } else { 1u64 };
                    u64::from(pw)
                        .saturating_mul(u64::from(ph))
                        .saturating_mul(4)
                        .saturating_mul(surfaces)
                };
                total_bytes = total_bytes.saturating_add(glyph_bytes);
            } else {
                for &(pass_aid, pass_scale, pass_feedback) in &active_passes {
                    let Some(pass_asset) = self.assets.get(&pass_aid) else {
                        continue;
                    };
                    let pw = ((gw * dpi * pass_scale).round() as u32).clamp(1, 4096);
                    let ph = ((gh * dpi * pass_scale).round() as u32).clamp(1, 4096);
                    let glyph_pass_bytes = estimate_multipass_target_bytes(
                        pw,
                        ph,
                        &pass_asset.interface,
                        pass_feedback,
                        false,
                    )
                    .ok()?;
                    total_bytes = total_bytes.saturating_add(glyph_pass_bytes);
                }
            }
        }
        Some(total_bytes)
    }

    /// Preflights the aggregate GPU target memory budget across all glyphs of a
    /// text `ShaderPaint`. When the total exceeds `MAX_SHADER_AGGREGATE_TARGET_BYTES`
    /// (64 MiB), releases retained glyph targets, records `last_error`, and returns
    /// `false` so the caller falls back cleanly to normal text drawing.
    pub fn preflight_glyph_batch(&mut self, id: ShaderId, glyph_boxes: &[[f32; 4]]) -> bool {
        let total_bytes = self
            .estimate_glyph_batch_target_bytes(id, glyph_boxes)
            .unwrap_or(u64::MAX);
        if total_bytes > MAX_SHADER_AGGREGATE_TARGET_BYTES {
            if let Some(entry) = self.shaders.get_mut(id.as_usize()).filter(|e| e.alive) {
                entry.glyph_states.clear();
                entry.dirty = false;
                entry.draw_count = entry.draw_count.saturating_add(1);
                entry.last_error = Some(format!(
                    "glyph shader batch target allocation ({total_bytes} bytes) exceeds per-instance budget of {MAX_SHADER_AGGREGATE_TARGET_BYTES} bytes"
                ));
            }
            return false;
        }
        true
    }

    /// Draws a `ShaderDrawable` (or `ShaderEffect` pass with `layer_canvas`) into
    /// `renderer` at `world` covering `(width, height)` in logical CSS pixels.
    /// Returns true if a shader draw was recorded.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shader(
        &mut self,
        id: ShaderId,
        width: f32,
        height: f32,
        world: Mat2D,
        opacity: f32,
        layer_canvas: Option<&RenderCanvasHandle>,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> bool {
        self.draw_shader_inner(
            id,
            width,
            height,
            world,
            opacity,
            layer_canvas,
            None,
            None,
            None,
            media,
            videos,
            renderer,
            None,
            factory,
        )
        .is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_shader_with_pool(
        &mut self,
        id: ShaderId,
        width: f32,
        height: f32,
        world: Mat2D,
        opacity: f32,
        layer_canvas: Option<&RenderCanvasHandle>,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        pool: &mut dyn RenderCanvasPool,
        factory: &mut dyn Factory,
    ) -> bool {
        self.draw_shader_inner(
            id,
            width,
            height,
            world,
            opacity,
            layer_canvas,
            None,
            None,
            None,
            media,
            videos,
            renderer,
            Some(pool),
            factory,
        )
        .is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_shader_returning_output<'p>(
        &mut self,
        id: ShaderId,
        width: f32,
        height: f32,
        world: Mat2D,
        opacity: f32,
        layer_canvas: Option<&RenderCanvasHandle>,
        layer_active_px: Option<(u32, u32)>,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> Option<RenderedOreCanvas> {
        self.draw_shader_inner(
            id,
            width,
            height,
            world,
            opacity,
            layer_canvas,
            layer_active_px,
            None,
            None,
            media,
            videos,
            renderer,
            pool,
            factory,
        )
    }

    /// Draws a `ShaderDrawable` with optional shader-local visible viewport bounds
    /// `(min_x, min_y, max_x, max_y)` for off-screen culling and hardware scissor
    /// clipping of animated/resizing shaders.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shader_with_viewport_bounds(
        &mut self,
        id: ShaderId,
        width: f32,
        height: f32,
        world: Mat2D,
        opacity: f32,
        visible_local_bounds: Option<(f32, f32, f32, f32)>,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> bool {
        self.draw_shader_inner(
            id,
            width,
            height,
            world,
            opacity,
            None,
            None,
            None,
            visible_local_bounds,
            media,
            videos,
            renderer,
            None,
            factory,
        )
        .is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_shader_with_viewport_bounds_returning_output<'p>(
        &mut self,
        id: ShaderId,
        width: f32,
        height: f32,
        world: Mat2D,
        opacity: f32,
        visible_local_bounds: Option<(f32, f32, f32, f32)>,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> Option<RenderedOreCanvas> {
        self.draw_shader_inner(
            id,
            width,
            height,
            world,
            opacity,
            None,
            None,
            None,
            visible_local_bounds,
            media,
            videos,
            renderer,
            pool,
            factory,
        )
    }

    /// Draws a `ShaderPaint` using a custom tessellated [`PaintVertex`] triangle
    /// stream (e.g. a stroked shape ribbon with arc-length `stroke_uv`).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shader_paint_vertices(
        &mut self,
        id: ShaderId,
        width: f32,
        height: f32,
        paint_vertices: &[PaintVertex],
        world: Mat2D,
        opacity: f32,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> bool {
        self.draw_shader_inner(
            id,
            width,
            height,
            world,
            opacity,
            None,
            None,
            Some(paint_vertices),
            None,
            media,
            videos,
            renderer,
            None,
            factory,
        )
        .is_some()
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_shader_paint_vertices_with_pool(
        &mut self,
        id: ShaderId,
        width: f32,
        height: f32,
        paint_vertices: &[PaintVertex],
        world: Mat2D,
        opacity: f32,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        pool: &mut dyn RenderCanvasPool,
        factory: &mut dyn Factory,
    ) -> bool {
        self.draw_shader_inner(
            id,
            width,
            height,
            world,
            opacity,
            None,
            None,
            Some(paint_vertices),
            None,
            media,
            videos,
            renderer,
            Some(pool),
            factory,
        )
        .is_some()
    }

    /// Draws one laid-out glyph of a `Text` node's `ShaderPaint` with its exact
    /// [`PaintGlyphMeta`] (`glyph_box`, `glyph_index`, `glyph_count`, `line_index`,
    /// `index_in_line`, `run_index`) and glyph-normalized `glyph_uv`.
    ///
    /// Uses a dedicated per-glyph [`ShaderHookSurfaceState`] (`glyph_slot`)
    /// sized to the glyph's bounding box so multiple glyphs rendered in the same
    /// deferred frame never alias or overwrite each other's render canvas.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_shader_paint_glyph(
        &mut self,
        id: ShaderId,
        glyph_slot: usize,
        text_width: f32,
        text_height: f32,
        glyph_meta: PaintGlyphMeta,
        world: Mat2D,
        opacity: f32,
        count_draw: bool,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> bool {
        self.draw_shader_paint_glyph_with_pool(
            id,
            glyph_slot,
            text_width,
            text_height,
            glyph_meta,
            world,
            opacity,
            count_draw,
            media,
            videos,
            renderer,
            None,
            factory,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_shader_paint_glyph_with_pool<'p>(
        &mut self,
        id: ShaderId,
        glyph_slot: usize,
        text_width: f32,
        text_height: f32,
        glyph_meta: PaintGlyphMeta,
        world: Mat2D,
        opacity: f32,
        count_draw: bool,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> bool {
        let [gx, gy, gw, gh] = glyph_meta.glyph_box;
        if text_width <= 0.0 || text_height <= 0.0 || gw <= 0.0 || gh <= 0.0 || opacity <= 0.0 {
            return false;
        }
        let Some((frame, _)) = self.pack_frame_and_inputs(id, text_width, text_height) else {
            return false;
        };
        let (asset_id, resolution_scale, has_feedback, dpi, paint_opacity) = {
            let Some(entry) = self.shader(id) else {
                return false;
            };
            let Some(aid) = entry.asset_id else {
                return false;
            };
            (
                aid,
                entry.resolution_scale,
                entry.has_feedback,
                entry.dpi.max(1.0),
                entry.opacity,
            )
        };
        if paint_opacity <= 0.0 {
            return false;
        }
        let Some(asset) = self.assets.get(&asset_id) else {
            return false;
        };

        let overrides = self.collect_uniform_inputs_compact(id);
        let inputs_ubo = asset
            .interface
            .pack_inputs_ubo_dyn(&|name| overrides.get(name).copied());

        let mut user_textures = Vec::new();
        for tex_slot in &asset.interface.textures {
            if tex_slot.group != 1 || !(1..=7).contains(&tex_slot.binding) {
                continue;
            }
            for input in &self.inputs {
                if !input.alive || input.owner != id || input.name != tex_slot.name {
                    continue;
                }
                let found: Option<&dyn RenderImage> = match &input.value {
                    ShaderInputSlotValue::ImageAsset(Some(ShaderAssetRef::Name(n))) => {
                        media.render_image_by_name(n)
                    }
                    ShaderInputSlotValue::ImageAsset(Some(ShaderAssetRef::Id(aid))) => {
                        media.render_image_by_asset_id(*aid)
                    }
                    ShaderInputSlotValue::VideoAsset(Some(ShaderAssetRef::Name(n))) => input
                        .video_id
                        .and_then(|vid| videos.render_image_for_video(vid))
                        .or_else(|| videos.render_image_by_name(n)),
                    ShaderInputSlotValue::VideoAsset(Some(ShaderAssetRef::Id(aid))) => input
                        .video_id
                        .and_then(|vid| videos.render_image_for_video(vid))
                        .or_else(|| videos.render_image_by_asset_id(*aid)),
                    _ => None,
                };
                if let Some(img) = found {
                    user_textures.push(ShaderHookTextureBinding {
                        binding: tex_slot.binding,
                        image: img,
                    });
                }
            }
        }

        let pixel_w = ((gw * dpi * resolution_scale).round() as u32).clamp(1, 4096);
        let pixel_h = ((gh * dpi * resolution_scale).round() as u32).clamp(1, 4096);
        let target_bytes = estimate_multipass_target_bytes(
            pixel_w,
            pixel_h,
            &asset.interface,
            has_feedback,
            false,
        )
        .unwrap_or(u64::MAX);

        let mut final_canvas: Option<RenderCanvasHandle> = None;
        let mut err: Option<String> = None;
        let ore_begin = if self.flush_ore_before_draw {
            factory.canvas_content_host().and_then(|host| {
                let h = host.borrow();
                h.supports_interleaved_ore()
                    .then(|| h.begin_independent_ore())
                    .flatten()
            })
        } else {
            None
        };
        if target_bytes > MAX_SHADER_AGGREGATE_TARGET_BYTES {
            err = Some(format!(
                "glyph shader target allocation ({target_bytes} bytes) exceeds per-instance budget of {MAX_SHADER_AGGREGATE_TARGET_BYTES} bytes"
            ));
        } else {
            let has_video_input = self.inputs.iter().any(|input| {
                input.alive
                    && input.owner == id
                    && matches!(input.value, ShaderInputSlotValue::VideoAsset(_))
            });
            let params = ShaderHookPassParams {
                asset_id,
                artifact_bytes: &asset.artifact_bytes,
                provenance: asset.provenance.clone(),
                interface: &asset.interface,
                frame,
                inputs_ubo: &inputs_ubo,
                geometry: ShaderHookDrawGeometry::Paint {
                    logical_width: text_width,
                    logical_height: text_height,
                    glyph_meta: Some(glyph_meta),
                },
                paint_vertices: None,
                width: pixel_w,
                height: pixel_h,
                has_feedback,
                depth: false,
                layer_canvas: None,
                user_textures: &user_textures,
                scissor_rect: None,
                allow_capacity_reuse: false,
                allow_user_texture_cache: !has_video_input,
            };
            let retain_glyph = has_feedback || asset.interface.effective_uses_prev();
            if let Some(entry) = self.shaders.get_mut(id.as_usize()) {
                if entry.glyph_states.len() <= glyph_slot {
                    entry
                        .glyph_states
                        .resize_with(glyph_slot + 1, ShaderHookSurfaceState::default);
                }
                match self.gpu_cache.execute_pass_with_pool(
                    factory,
                    &mut entry.glyph_states[glyph_slot],
                    &params,
                    pool,
                    retain_glyph,
                ) {
                    Ok(out) => final_canvas = out.map(|o| o.canvas),
                    Err(e) => err = Some(e),
                }
            }
        }

        let succeeded = err.is_none() && final_canvas.is_some();
        if let Some(entry) = self.shaders.get_mut(id.as_usize()) {
            entry.dirty = false;
            if count_draw {
                entry.draw_count = entry.draw_count.saturating_add(1);
            }
            if err.is_some() || count_draw {
                entry.last_error = err;
            }
        }

        if let Some(canvas) = final_canvas
            && succeeded
        {
            if self.flush_ore_before_draw
                && let Some(host) = factory.canvas_content_host()
                && host.borrow().supports_interleaved_ore()
            {
                host.borrow_mut().hoist_independent_ore(&canvas, ore_begin);
            }
            let effective_opacity = (opacity * paint_opacity).clamp(0.0, 1.0);
            let img = canvas.borrow().render_image();
            let actual_w = img.width().max(1) as f32;
            let actual_h = img.height().max(1) as f32;
            let scale_x = gw / actual_w;
            let scale_y = gh / actual_h;
            let xform = world * Mat2D::from_translate(gx, gy) * Mat2D::from_scale(scale_x, scale_y);
            renderer.save();
            renderer.transform(RenderMat2D(*xform.values()));
            renderer.draw_image(
                Some(img.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                effective_opacity,
            );
            renderer.restore();
            return true;
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_shader_inner<'p>(
        &mut self,
        id: ShaderId,
        width: f32,
        height: f32,
        world: Mat2D,
        opacity: f32,
        layer_canvas: Option<&RenderCanvasHandle>,
        layer_active_px: Option<(u32, u32)>,
        paint_vertices: Option<&[PaintVertex]>,
        visible_local_bounds: Option<(f32, f32, f32, f32)>,
        media: &MediaTable,
        videos: &VideoTable,
        renderer: &mut dyn Renderer,
        mut output_pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> Option<RenderedOreCanvas> {
        if width <= 0.0 || height <= 0.0 || opacity <= 0.0 {
            return None;
        }
        let (mut frame, _) = self.pack_frame_and_inputs(id, width, height)?;
        if let Some(canvas) = layer_canvas {
            let (bw, bh) = {
                let c = canvas.borrow();
                (c.width().max(1), c.height().max(1))
            };
            if let Some((aw, ah)) = layer_active_px
                && (aw < bw || ah < bh)
            {
                frame.set_layer_subrect(aw, ah, bw, bh);
            } else {
                frame.reset_layer_subrect();
            }
        }
        let (
            asset_id,
            geometry,
            resolution_scale,
            has_feedback,
            depth_enabled,
            dpi,
            paint_opacity,
            role,
            paused,
            entry_dirty,
            last_rendered_size,
        ) = {
            let entry = self.shader(id)?;
            let aid = entry.asset_id?;
            (
                aid,
                geometry_from_params(
                    entry.geometry_kind,
                    entry.grid_columns,
                    entry.grid_rows,
                    entry.vertex_count,
                    entry.instance_count,
                ),
                entry.resolution_scale,
                entry.has_feedback,
                entry.depth,
                entry.dpi.max(1.0),
                entry.opacity,
                entry.role,
                entry.paused,
                entry.dirty,
                entry.last_rendered_size,
            )
        };

        if role == ShaderNodeRole::Paint && paint_opacity <= 0.0 {
            return None;
        }
        let asset = self.assets.get(&asset_id)?;

        let overrides = self.collect_uniform_inputs_compact(id);
        let inputs_ubo = asset
            .interface
            .pack_inputs_ubo_dyn(&|name| overrides.get(name).copied());
        let has_video_input = self.inputs.iter().any(|input| {
            input.alive
                && input.owner == id
                && matches!(input.value, ShaderInputSlotValue::VideoAsset(_))
        });

        let resolve_textures = |iface: &ShaderInterface| -> Vec<ShaderHookTextureBinding<'_>> {
            let mut out = Vec::new();
            for tex_slot in &iface.textures {
                if tex_slot.group != 1 || !(1..=7).contains(&tex_slot.binding) {
                    continue;
                }
                for input in &self.inputs {
                    if !input.alive || input.owner != id || input.name != tex_slot.name {
                        continue;
                    }
                    let found: Option<&dyn RenderImage> = match &input.value {
                        ShaderInputSlotValue::ImageAsset(Some(ShaderAssetRef::Name(n))) => {
                            media.render_image_by_name(n)
                        }
                        ShaderInputSlotValue::ImageAsset(Some(ShaderAssetRef::Id(aid))) => {
                            media.render_image_by_asset_id(*aid)
                        }
                        ShaderInputSlotValue::VideoAsset(Some(ShaderAssetRef::Name(n))) => input
                            .video_id
                            .and_then(|vid| videos.render_image_for_video(vid))
                            .or_else(|| videos.render_image_by_name(n)),
                        ShaderInputSlotValue::VideoAsset(Some(ShaderAssetRef::Id(aid))) => input
                            .video_id
                            .and_then(|vid| videos.render_image_for_video(vid))
                            .or_else(|| videos.render_image_by_asset_id(*aid)),
                        _ => None,
                    };
                    if let Some(img) = found {
                        out.push(ShaderHookTextureBinding {
                            binding: tex_slot.binding,
                            image: img,
                        });
                    }
                }
            }
            out
        };

        let effective_geometry = if role == ShaderNodeRole::Paint {
            ShaderHookDrawGeometry::Paint {
                logical_width: width,
                logical_height: height,
                glyph_meta: None,
            }
        } else {
            geometry
        };

        let pixel_w = ((width * dpi * resolution_scale).round() as u32).clamp(1, 4096);
        let pixel_h = ((height * dpi * resolution_scale).round() as u32).clamp(1, 4096);

        // Collect optional ordered child ShaderPass entries for multi-pass chaining,
        // keyed by pass_id so reordering passes never aliases another pass's feedback state.
        let mut child_passes: Vec<(u32, u32, u32, f32, bool)> = self
            .passes
            .iter()
            .enumerate()
            .filter(|(_, p)| p.alive && p.owner == id)
            .filter_map(|(pass_idx, p)| {
                p.asset_id.map(|aid| {
                    (
                        p.pass_order,
                        pass_idx as u32,
                        aid,
                        p.resolution_scale,
                        p.has_feedback,
                    )
                })
            })
            .collect();
        crate::compact_sort::sort_by_key(&mut child_passes, |p| (p.0, p.1));

        // Completely off-screen non-feedback shaders skip GPU execution entirely.
        let is_stateful_feedback = has_feedback || asset.interface.effective_uses_prev();
        if child_passes.is_empty()
            && !is_stateful_feedback
            && let Some((vx0, vy0, vx1, vy1)) = visible_local_bounds
            && (vx1 <= vx0 || vy1 <= vy0)
        {
            return None;
        }

        // Compute optional viewport scissor for actively animated or resizing single-pass
        // shaders so off-screen pixels (e.g. off-screen overhang of rotated/cropped plates
        // or tall bottles) are not fragment-shaded. Static steady-state shaders render full
        // un-scissored once and hit the static render cache on every subsequent frame.
        let is_actively_changing =
            (asset.interface.reads.uses_time && !paused && !self.reduce_motion)
                || last_rendered_size.is_some_and(|prev| prev != (pixel_w, pixel_h));
        let scissor_rect = if is_actively_changing
            && layer_canvas.is_none()
            && paint_vertices.is_none()
            && child_passes.is_empty()
            && asset.interface.passes.is_empty()
            && !is_stateful_feedback
            && let Some((vx0, vy0, vx1, vy1)) = visible_local_bounds
            && (vx0 > 0.0 || vy0 > 0.0 || vx1 < width || vy1 < height)
        {
            let sx0 = ((vx0 / width) * pixel_w as f32).floor().max(0.0) as u32;
            let sy0 = ((vy0 / height) * pixel_h as f32).floor().max(0.0) as u32;
            let sx1 = ((vx1 / width) * pixel_w as f32).ceil().max(0.0) as u32;
            let sy1 = ((vy1 / height) * pixel_h as f32).ceil().max(0.0) as u32;
            let x0 = sx0.saturating_sub(2).min(pixel_w);
            let y0 = sy0.saturating_sub(2).min(pixel_h);
            let x1 = sx1.saturating_add(2).min(pixel_w);
            let y1 = sy1.saturating_add(2).min(pixel_h);
            if x1 <= x0 || y1 <= y0 {
                return None;
            }
            if x0 == 0 && y0 == 0 && x1 == pixel_w && y1 == pixel_h {
                None
            } else {
                Some([x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0)])
            }
        } else {
            None
        };

        // Execute primary pass (or chained passes) on ORE when factory exposes ORE.
        let mut final_canvas: Option<RenderCanvasHandle> = None;
        let mut active_dims: Option<(u32, u32)> = None;
        let mut used_cached_render = false;
        let mut shared_hit_same_frame_uncommitted = false;
        let mut new_cache_entry: Option<CachedShaderRender> = None;
        let mut publish_new_to_shared = false;
        let mut deferred_shared_publish: Option<(CachedShaderRender, RenderCanvasHandle)> = None;
        let mut err: Option<String> = None;
        let capture_dims = layer_canvas.map(|c| {
            let b = c.borrow();
            (b.width(), b.height())
        });

        let ore_begin = if self.flush_ore_before_draw && layer_canvas.is_none() {
            factory.canvas_content_host().and_then(|host| {
                let h = host.borrow();
                h.supports_interleaved_ore()
                    .then(|| h.begin_independent_ore())
                    .flatten()
            })
        } else {
            None
        };
        if child_passes.len() > MAX_SHADER_PASSES {
            err = Some(format!(
                "shader pass count ({}) exceeds per-instance budget of {MAX_SHADER_PASSES}",
                child_passes.len()
            ));
        } else {
            let total_target_bytes = self
                .estimate_total_target_bytes(id, width, height, capture_dims)
                .unwrap_or(u64::MAX);
            if total_target_bytes > MAX_SHADER_AGGREGATE_TARGET_BYTES {
                err = Some(format!(
                    "shader target allocation ({total_target_bytes} bytes) exceeds per-instance budget of {MAX_SHADER_AGGREGATE_TARGET_BYTES} bytes"
                ));
            } else if child_passes.is_empty() {
                let user_textures = resolve_textures(&asset.interface);
                let pass_layer = if asset.interface.effective_uses_prev()
                    && !asset.interface.effective_uses_layer()
                {
                    None
                } else {
                    layer_canvas
                };
                let ore_opt = factory.ore();
                let is_time_animated =
                    asset.interface.reads.uses_time && !paused && !self.reduce_motion;
                let all_user_images_immutable = user_textures
                    .iter()
                    .all(|t| t.image.has_immutable_content());
                let can_cache_static = ore_opt.is_some()
                    && pass_layer.is_none()
                    && paint_vertices.is_none()
                    && !is_stateful_feedback
                    && !has_video_input
                    && all_user_images_immutable
                    && scissor_rect.is_none()
                    && !is_time_animated;
                let retain_output = is_stateful_feedback || can_cache_static;
                let current_token = if can_cache_static {
                    factory
                        .canvas_content_host()
                        .and_then(|h| h.borrow().deferred_frame_commit_token())
                } else {
                    None
                };
                let candidate_key = if let (true, Some(ore)) = (can_cache_static, ore_opt.as_ref())
                {
                    let (geom_tag, geom_a, geom_b) = match effective_geometry {
                        ShaderHookDrawGeometry::Quad => (0u8, 0, 0),
                        ShaderHookDrawGeometry::Grid { columns, rows } => (1u8, columns, rows),
                        ShaderHookDrawGeometry::Custom {
                            vertex_count,
                            instance_count,
                        } => (2u8, vertex_count, instance_count),
                        ShaderHookDrawGeometry::Paint {
                            logical_width,
                            logical_height,
                            ..
                        } => (3u8, logical_width.to_bits(), logical_height.to_bits()),
                    };
                    let texture_identities: Vec<(u8, usize, u32, u32)> = user_textures
                        .iter()
                        .map(|t| {
                            (
                                t.binding,
                                t.image.image_identity(),
                                t.image.width(),
                                t.image.height(),
                            )
                        })
                        .collect();
                    let retained_images: Vec<Rc<dyn RenderImage>> = user_textures
                        .iter()
                        .map(|t| t.image.retain_image())
                        .collect();
                    let time_bits = if asset.interface.reads.uses_time {
                        frame.time.to_bits()
                    } else {
                        0
                    };
                    let dt_bits = if asset.interface.reads.uses_time {
                        frame.dt.to_bits()
                    } else {
                        0
                    };
                    let pointer_bits = if asset.interface.reads.uses_pointer {
                        [frame.pointer[0].to_bits(), frame.pointer[1].to_bits()]
                    } else {
                        [0, 0]
                    };
                    let pointer_down_bits = if asset.interface.reads.uses_pointer {
                        frame.pointer_down.to_bits()
                    } else {
                        0
                    };
                    Some(CachedShaderRender {
                        ore_context: Rc::downgrade(ore),
                        asset_id,
                        pixel_w,
                        pixel_h,
                        size_bits: [frame.size[0].to_bits(), frame.size[1].to_bits()],
                        dpi_bits: frame.dpi.to_bits(),
                        time_bits,
                        dt_bits,
                        pointer_bits,
                        pointer_down_bits,
                        scroll_bits: [frame.scroll[0].to_bits(), frame.scroll[1].to_bits()],
                        safe_area_bits: [
                            frame.safe_area[0].to_bits(),
                            frame.safe_area[1].to_bits(),
                            frame.safe_area[2].to_bits(),
                            frame.safe_area[3].to_bits(),
                        ],
                        geom_tag,
                        geom_a,
                        geom_b,
                        depth: role == ShaderNodeRole::Surface && depth_enabled,
                        inputs_ubo: inputs_ubo.clone(),
                        texture_identities,
                        _retained_images: retained_images,
                        commit_token: current_token.clone(),
                    })
                } else {
                    None
                };

                // Fast path: reuse retained static GPU canvas without re-running the ORE
                // shader pass when neither inputs, frame uniforms, dimensions, nor textures
                // changed since the previous render, the producing deferred frame committed
                // (or is this exact open frame), AND the backing target has settled to
                // exact `(pixel_w, pixel_h)` (allowing oversized post-resize targets to
                // run `execute_pass` and shrink back to exact dimensions after 4 frames).
                let allows_shared_static = !asset.interface.reads.uses_pointer;
                let entry_draw_count = self.shaders.get(id.as_usize()).map_or(0, |e| e.draw_count);
                let has_live_asset_sibling = allows_shared_static
                    && candidate_key.is_some()
                    && entry_draw_count == 0
                    && self.surface_asset_count(asset_id) >= 2;
                let cache_commit_ok = |cached: &CachedShaderRender| {
                    cached.commit_token.as_ref().is_none_or(|tok| {
                        tok.is_committed()
                            || current_token
                                .as_ref()
                                .is_some_and(|cur| Arc::ptr_eq(tok, cur))
                    })
                };
                if !entry_dirty
                    && let Some(ref ore) = ore_opt
                    && let Some(ref key) = candidate_key
                    && let Some(entry) = self.shaders.get_mut(id.as_usize())
                    && entry
                        .last_cached_render
                        .as_ref()
                        .is_some_and(|cached| cached.matches(ore, key) && cache_commit_ok(cached))
                    && entry.surface_state.active_dimensions() == Some((pixel_w, pixel_h))
                    && entry.surface_state.backing_dimensions() == Some((pixel_w, pixel_h))
                    && let Some(canvas) = entry.surface_state.current_canvas().cloned()
                {
                    entry
                        .surface_state
                        .record_deferred_use(current_token.as_ref());
                    factory.ensure_canvas_backing(&canvas);
                    // Promote to the cross-node shared static cache once inputs
                    // stay unchanged across consecutive frames, and refresh or
                    // restore shared-cache residency on subsequent local hits so
                    // long-lived static producers never decay past the idle TTL.
                    if allows_shared_static
                        && let Some(cached_key) = entry.last_cached_render.clone()
                    {
                        deferred_shared_publish = Some((cached_key, Rc::clone(&canvas)));
                    }
                    final_canvas = Some(canvas);
                    active_dims = Some((pixel_w, pixel_h));
                    used_cached_render = true;
                } else if allows_shared_static
                    && (!entry_dirty
                        || self
                            .shaders
                            .get(id.as_usize())
                            .is_some_and(|e| e.draw_count == 0 || e.last_cached_render.is_none()))
                    && let Some(ref ore) = ore_opt
                    && let Some(ref key) = candidate_key
                    && let Some((shared_canvas, uncommitted)) = Self::lookup_shared_static_shader_in(
                        &mut self.shared_static_cache,
                        self.shared_static_frame,
                        &mut self.shared_static_use_seq,
                        ore,
                        key,
                        current_token.as_ref(),
                    )
                {
                    factory.ensure_canvas_backing(&shared_canvas);
                    final_canvas = Some(shared_canvas);
                    active_dims = Some((pixel_w, pixel_h));
                    used_cached_render = true;
                    shared_hit_same_frame_uncommitted = uncommitted;
                } else {
                    let allow_capacity_reuse =
                        matches!(role, ShaderNodeRole::Surface | ShaderNodeRole::Effect)
                            && (role == ShaderNodeRole::Effect || resolution_scale >= 1.0)
                            && !is_stateful_feedback
                            && asset.interface.passes.is_empty()
                            && !depth_enabled;
                    let params = ShaderHookPassParams {
                        asset_id,
                        artifact_bytes: &asset.artifact_bytes,
                        provenance: asset.provenance.clone(),
                        interface: &asset.interface,
                        frame,
                        inputs_ubo: &inputs_ubo,
                        geometry: effective_geometry,
                        paint_vertices,
                        width: pixel_w,
                        height: pixel_h,
                        has_feedback,
                        depth: role == ShaderNodeRole::Surface && depth_enabled,
                        layer_canvas: pass_layer,
                        user_textures: &user_textures,
                        scissor_rect,
                        allow_capacity_reuse,
                        allow_user_texture_cache: !has_video_input,
                    };
                    if let Some(entry) = self.shaders.get_mut(id.as_usize()) {
                        match self.gpu_cache.execute_pass_with_pool(
                            factory,
                            &mut entry.surface_state,
                            &params,
                            output_pool.as_deref_mut(),
                            retain_output,
                        ) {
                            Ok(Some(out)) => {
                                active_dims = Some((out.active_width, out.active_height));
                                new_cache_entry = candidate_key;
                                publish_new_to_shared = has_live_asset_sibling;
                                final_canvas = Some(out.canvas);
                            }
                            Ok(None) => {
                                final_canvas = None;
                            }
                            Err(e) => err = Some(e),
                        }
                    }
                }
            } else {
                let mut prev_pass_canvas: Option<RenderCanvasHandle> = layer_canvas.cloned();
                let mut prev_is_layer_capture = layer_canvas.is_some();
                let mut produced_any = false;
                let (grid_cols, grid_rows, vert_cnt, inst_cnt) =
                    self.shader(id).map_or((16, 16, 3, 1), |e| {
                        (
                            e.grid_columns,
                            e.grid_rows,
                            e.vertex_count,
                            e.instance_count,
                        )
                    });
                let last_resolved_idx = child_passes
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|&(_, &(_, _, pass_aid, _, _))| self.assets.contains_key(&pass_aid))
                    .map(|(i, _)| i);
                let ribbon_chain_unsupported = paint_vertices.is_some()
                    && last_resolved_idx.is_some_and(|last_i| {
                        let pass_aid = child_passes[last_i].2;
                        self.assets
                            .get(&pass_aid)
                            .is_some_and(|a| a.interface.hook_kind != ShaderHookKind::Paint)
                    });
                if ribbon_chain_unsupported {
                    err = Some(
                        "chained non-paint ShaderPass is not supported on stroked ShaderPaint ribbon"
                            .to_owned(),
                    );
                } else {
                    for (pass_pos, &(_, pass_id, pass_aid, pass_scale, pass_feedback)) in
                        child_passes.iter().enumerate()
                    {
                        let Some(pass_asset) = self.assets.get(&pass_aid) else {
                            continue;
                        };
                        let is_final_ribbon_pass =
                            paint_vertices.is_some() && last_resolved_idx == Some(pass_pos);
                        let pw = ((width * dpi * pass_scale).round() as u32).clamp(1, 4096);
                        let ph = ((height * dpi * pass_scale).round() as u32).clamp(1, 4096);
                        let pass_ubo = pass_asset
                            .interface
                            .pack_inputs_ubo_dyn(&|name| overrides.get(name).copied());
                        let pass_textures = resolve_textures(&pass_asset.interface);
                        let pass_layer = if pass_asset.interface.effective_uses_prev()
                            && !pass_asset.interface.effective_uses_layer()
                        {
                            None
                        } else {
                            prev_pass_canvas.as_ref()
                        };
                        let child_depth =
                            role == ShaderNodeRole::Surface && depth_enabled && pass_pos == 0;
                        let mut pass_frame = frame;
                        if !prev_is_layer_capture {
                            pass_frame.reset_layer_subrect();
                        }
                        let params = ShaderHookPassParams {
                            asset_id: pass_aid,
                            artifact_bytes: &pass_asset.artifact_bytes,
                            provenance: pass_asset.provenance.clone(),
                            interface: &pass_asset.interface,
                            frame: pass_frame,
                            inputs_ubo: &pass_ubo,
                            geometry: if is_final_ribbon_pass {
                                effective_geometry
                            } else {
                                geometry_from_params(
                                    pass_asset.interface.geometry,
                                    grid_cols,
                                    grid_rows,
                                    vert_cnt,
                                    inst_cnt,
                                )
                            },
                            paint_vertices: if is_final_ribbon_pass {
                                paint_vertices
                            } else {
                                None
                            },
                            width: pw,
                            height: ph,
                            has_feedback: pass_feedback,
                            depth: child_depth,
                            layer_canvas: pass_layer,
                            user_textures: &pass_textures,
                            scissor_rect: None,
                            allow_capacity_reuse: false,
                            allow_user_texture_cache: !has_video_input,
                        };
                        let pass_retain =
                            pass_feedback || pass_asset.interface.effective_uses_prev();
                        if let Some(entry) = self.shaders.get_mut(id.as_usize())
                            && let Some(pass_state) = entry.pass_states.get_or_default(pass_id)
                        {
                            match self.gpu_cache.execute_pass_with_pool(
                                factory,
                                pass_state,
                                &params,
                                output_pool.as_deref_mut(),
                                pass_retain,
                            ) {
                                Ok(Some(out)) => {
                                    prev_pass_canvas = Some(out.canvas);
                                    prev_is_layer_capture = false;
                                    produced_any = true;
                                }
                                Ok(None) => {
                                    prev_pass_canvas = None;
                                    produced_any = false;
                                    break;
                                }
                                Err(e) => {
                                    err = Some(e);
                                    prev_pass_canvas = None;
                                    produced_any = false;
                                    break;
                                }
                            }
                        }
                    }
                    if produced_any && err.is_none() {
                        final_canvas = prev_pass_canvas;
                    }
                }
            }
        }

        let succeeded = err.is_none() && final_canvas.is_some();
        let mut published_to_shared_cache = false;
        if succeeded
            && !used_cached_render
            && publish_new_to_shared
            && let Some(ref key) = new_cache_entry
            && let Some(ref canvas) = final_canvas
            && let Some(ore) = factory.ore()
        {
            published_to_shared_cache =
                self.store_shared_static_shader(&ore, key.clone(), Rc::clone(canvas));
        } else if succeeded
            && used_cached_render
            && let Some((cached_key, cached_canvas)) = deferred_shared_publish
            && let Some(ore) = factory.ore()
        {
            published_to_shared_cache =
                self.touch_or_store_shared_static_shader(&ore, cached_key, cached_canvas);
        }
        if let Some(entry) = self.shaders.get_mut(id.as_usize()) {
            entry.dirty = false;
            entry.draw_count = entry.draw_count.saturating_add(1);
            entry.last_error = err;
            if succeeded {
                if published_to_shared_cache {
                    entry.surface_state.mark_front_shared_immutable();
                }
                if !used_cached_render {
                    entry.last_cached_render = new_cache_entry;
                }
                entry.last_rendered_size = Some((pixel_w, pixel_h));
            } else {
                entry.last_cached_render = None;
            }
        }

        if let Some(canvas) = final_canvas
            && succeeded
        {
            if self.flush_ore_before_draw
                && let Some(host) = factory.canvas_content_host()
                && host.borrow().supports_interleaved_ore()
            {
                if !used_cached_render {
                    if layer_canvas.is_none() {
                        host.borrow_mut().hoist_independent_ore(&canvas, ore_begin);
                    } else {
                        host.borrow_mut().flush_interleaved_ore();
                    }
                } else if shared_hit_same_frame_uncommitted {
                    // A same-frame uncommitted producer may still have pending
                    // ORE commands in the trailing stream; flush before this
                    // offscreen capture samples the shared output canvas!
                    host.borrow_mut().flush_interleaved_ore();
                }
            }
            let effective_opacity = if role == ShaderNodeRole::Paint {
                (opacity * paint_opacity).clamp(0.0, 1.0)
            } else {
                opacity.clamp(0.0, 1.0)
            };
            let img = canvas.borrow().render_image();
            let (actual_w_u32, actual_h_u32) =
                active_dims.unwrap_or_else(|| (img.width(), img.height()));
            crate::draw_order::draw_subrect_image(
                factory,
                renderer,
                img.as_ref(),
                actual_w_u32,
                actual_h_u32,
                width,
                height,
                world,
                effective_opacity,
            );
            return Some(RenderedOreCanvas {
                canvas,
                active_width: actual_w_u32,
                active_height: actual_h_u32,
            });
        }
        None
    }

    /// Returns `true` when `id` is a single-pass, time-animated, non-feedback,
    /// non-depth `Surface` `Quad` shader that can render directly into the host
    /// screen `targetView()` without an intermediate offscreen `RenderCanvas`.
    ///
    /// Static (`!uses_time` / paused) shaders stay on the offscreen static cache
    /// path so they execute zero ORE passes on subsequent frames.
    pub(crate) fn is_direct_screen_surface_eligible(&self, id: ShaderId) -> bool {
        let Some(entry) = self.shader(id) else {
            return false;
        };
        if !entry.enabled
            || entry.role != ShaderNodeRole::Surface
            || entry.geometry_kind != ShaderGeometryKind::Quad
            || entry.has_feedback
            || entry.depth
            || (entry.resolution_scale - 1.0).abs() > 1e-4
        {
            return false;
        }
        let Some(asset_id) = entry.asset_id else {
            return false;
        };
        let Some(asset) = self.assets.get(&asset_id) else {
            return false;
        };
        if asset.interface.hook_kind != ShaderHookKind::Surface
            || asset.interface.geometry != ShaderGeometryKind::Quad
            || !asset.interface.passes.is_empty()
            || asset.interface.effective_uses_prev()
            || asset.interface.effective_uses_layer()
        {
            return false;
        }
        let is_time_animated =
            asset.interface.reads.uses_time && !entry.paused && !self.reduce_motion;
        if !is_time_animated {
            return false;
        }
        let has_child_passes = self.passes.iter().any(|p| p.alive && p.owner == id);
        !has_child_passes
    }

    /// Executes a batch of leading direct-to-screen surface `<shader>` requests
    /// inside ONE merged `targetView()` ORE render pass.
    ///
    /// Returns `true` when every shader in `requests` was rendered directly into
    /// `targetView()`, or `false` if direct rendering is unavailable (caller
    /// falls back cleanly to the standard offscreen draw path).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn execute_direct_screen_batch<'p>(
        &mut self,
        requests: &[DirectScreenShaderRequest],
        expected_target_size: (u32, u32),
        clear_color: ColorInt,
        media: &MediaTable,
        videos: &VideoTable,
        mut output_pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> bool {
        if requests.is_empty() {
            return false;
        }
        struct OwnedDrawInputs {
            shader_id: ShaderId,
            asset_id: u32,
            frame: NuxFrameUniforms,
            inputs_ubo: Vec<u8>,
            has_video_input: bool,
            viewport: [f32; 4],
            scissor: [u32; 4],
        }

        let mut prepared_meta: Vec<OwnedDrawInputs> = Vec::with_capacity(requests.len());
        let mut states: Vec<ShaderHookSurfaceState> = Vec::with_capacity(requests.len());

        for req in requests {
            let Some(entry) = self.shader(req.shader_id) else {
                return false;
            };
            let Some(asset_id) = entry.asset_id else {
                return false;
            };
            let Some((frame, inputs_ubo)) =
                self.pack_frame_and_inputs(req.shader_id, req.width, req.height)
            else {
                return false;
            };
            let has_video_input = self.inputs.iter().any(|input| {
                input.alive
                    && input.owner == req.shader_id
                    && matches!(input.value, ShaderInputSlotValue::VideoAsset(_))
            });
            prepared_meta.push(OwnedDrawInputs {
                shader_id: req.shader_id,
                asset_id,
                frame,
                inputs_ubo,
                has_video_input,
                viewport: req.viewport,
                scissor: req.scissor,
            });
        }

        // Move per-shader `ShaderHookSurfaceState`s out temporarily so
        // `gpu_cache.execute_direct_surface_batch` can borrow all of them at once.
        for item in &prepared_meta {
            if let Some(entry) = self.shaders.get_mut(item.shader_id.as_usize()) {
                states.push(std::mem::take(&mut entry.surface_state));
            } else {
                for (prev, st) in prepared_meta.iter().zip(states.into_iter()) {
                    if let Some(e) = self.shaders.get_mut(prev.shader_id.as_usize()) {
                        e.surface_state = st;
                    }
                }
                return false;
            }
        }

        let mut texture_lists: Vec<Vec<ShaderHookTextureBinding<'_>>> =
            Vec::with_capacity(prepared_meta.len());
        for item in &prepared_meta {
            let mut out = Vec::new();
            if let Some(asset) = self.assets.get(&item.asset_id) {
                for tex_slot in &asset.interface.textures {
                    if tex_slot.group != 1 || !(1..=7).contains(&tex_slot.binding) {
                        continue;
                    }
                    for input in &self.inputs {
                        if !input.alive
                            || input.owner != item.shader_id
                            || input.name != tex_slot.name
                        {
                            continue;
                        }
                        let found: Option<&dyn RenderImage> = match &input.value {
                            ShaderInputSlotValue::ImageAsset(Some(ShaderAssetRef::Name(n))) => {
                                media.render_image_by_name(n)
                            }
                            ShaderInputSlotValue::ImageAsset(Some(ShaderAssetRef::Id(aid))) => {
                                media.render_image_by_asset_id(*aid)
                            }
                            ShaderInputSlotValue::VideoAsset(Some(ShaderAssetRef::Name(n))) => {
                                input
                                    .video_id
                                    .and_then(|vid| videos.render_image_for_video(vid))
                                    .or_else(|| videos.render_image_by_name(n))
                            }
                            ShaderInputSlotValue::VideoAsset(Some(ShaderAssetRef::Id(aid))) => {
                                input
                                    .video_id
                                    .and_then(|vid| videos.render_image_for_video(vid))
                                    .or_else(|| videos.render_image_by_asset_id(*aid))
                            }
                            _ => None,
                        };
                        if let Some(img) = found {
                            out.push(ShaderHookTextureBinding {
                                binding: tex_slot.binding,
                                image: img,
                            });
                        }
                    }
                }
            }
            texture_lists.push(out);
        }

        let result = {
            let mut batch: Vec<(&mut ShaderHookSurfaceState, DirectSurfaceBatchDraw<'_>)> =
                Vec::with_capacity(prepared_meta.len());
            let mut all_assets_found = true;
            for ((item, state), texs) in prepared_meta
                .iter()
                .zip(states.iter_mut())
                .zip(texture_lists.iter())
            {
                let Some(asset) = self.assets.get(&item.asset_id) else {
                    all_assets_found = false;
                    break;
                };
                batch.push((
                    state,
                    DirectSurfaceBatchDraw {
                        asset_id: item.asset_id,
                        artifact_bytes: &asset.artifact_bytes,
                        provenance: asset.provenance.clone(),
                        interface: &asset.interface,
                        frame: item.frame,
                        inputs_ubo: &item.inputs_ubo,
                        user_textures: texs.as_slice(),
                        allow_user_texture_cache: !item.has_video_input,
                        viewport: item.viewport,
                        scissor: item.scissor,
                    },
                ));
            }
            if all_assets_found {
                self.gpu_cache.execute_direct_surface_batch(
                    factory,
                    &mut batch,
                    expected_target_size,
                    clear_color,
                    output_pool.as_deref_mut(),
                )
            } else {
                Ok(false)
            }
        };

        let rendered_ok = matches!(result, Ok(true));
        let err_msg = result.as_ref().err().cloned();
        for (item, st) in prepared_meta.iter().zip(states.into_iter()) {
            if let Some(entry) = self.shaders.get_mut(item.shader_id.as_usize()) {
                entry.surface_state = st;
                if rendered_ok {
                    entry.dirty = false;
                    entry.draw_count = entry.draw_count.saturating_add(1);
                    entry.last_error = None;
                    entry.last_cached_render = None;
                    entry.last_rendered_size = Some((
                        item.viewport[2].round().max(1.0) as u32,
                        item.viewport[3].round().max(1.0) as u32,
                    ));
                } else if let Some(ref e) = err_msg {
                    entry.last_error = Some(e.clone());
                }
            }
        }
        rendered_ok
    }
}

fn value_as_f32(value: BorrowedValue<'_>) -> Option<f32> {
    match value {
        BorrowedValue::Number(v) => Some(v),
        BorrowedValue::Unsigned(v) => Some(v as f32),
        _ => None,
    }
}

fn value_as_bool(value: BorrowedValue<'_>) -> Option<bool> {
    match value {
        BorrowedValue::Bool(b) => Some(b),
        BorrowedValue::Unsigned(v) => Some(v != 0),
        BorrowedValue::Number(v) => Some(v != 0.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use nux_render_api::shader_asset::{
        APPLE_METAL_BINDING_MAP_TARGET, APPLE_METAL_SOURCE_TARGET, ENTRY_BINDINGS_SECTION,
        NUX_INTERFACE_SECTION, RSTB_MAGIC, RSTB_VERSION, RstbTargetProfile,
        SUPPLEMENTAL_REFLECTION_SECTION, VULKAN_SPIRV_BINDING_MAP_TARGET,
        VULKAN_SPIRV_SOURCE_TARGET, WEBGL2_BINDING_MAP_TARGET, WEBGL2_FRAGMENT_FIXUP_TARGET,
        WEBGL2_SOURCE_TARGET, WEBGL2_VERTEX_FIXUP_TARGET, WGSL_BINDING_MAP_TARGET,
        WGSL_SOURCE_TARGET, slice_enveloped_rstb,
    };
    use nux_render_api::{
        Material3dFlags, ShaderGeometryKind, ShaderHookKind, ShaderReadFlags,
        encode_shader_interface,
    };

    fn sample_enveloped_all_targets() -> (Vec<u8>, ShaderInterface) {
        let iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags {
                uses_time: true,
                ..ShaderReadFlags::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: Material3dFlags::default(),
        };
        let nxif = encode_shader_interface(&iface).unwrap();
        let whole_module = |src: &[u8]| -> Vec<u8> {
            let mut b = vec![1u8, 1u8]; // 1 fragment entry
            b.extend_from_slice(&(7u16).to_le_bytes());
            b.extend_from_slice(b"fs_main");
            b.extend_from_slice(&(7u16).to_le_bytes());
            b.extend_from_slice(b"fs_main");
            b.extend_from_slice(&(src.len() as u32).to_le_bytes());
            b.extend_from_slice(src);
            b
        };
        let per_entry = |src: &[u8]| -> Vec<u8> {
            let mut b = vec![1u8, 1u8]; // 1 fragment entry
            b.extend_from_slice(&(7u16).to_le_bytes());
            b.extend_from_slice(b"fs_main");
            b.extend_from_slice(&(4u16).to_le_bytes());
            b.extend_from_slice(b"main");
            b.extend_from_slice(&(src.len() as u32).to_le_bytes());
            b.extend_from_slice(src);
            b
        };
        let wgsl_blob = whole_module(b"wgsl");
        let glsl_blob = per_entry(b"#version 300 es\nvoid main(){}");
        let msl_blob = whole_module(b"msl");
        let spv_blob = whole_module(&[0x03, 0x02, 0x23, 0x07]);
        // Canonical empty BindingMap v3 header (12 bytes).
        let bmap: Vec<u8> = vec![3, 2, 18, 0, 0, 0, 0, 0, 9, 0, 0, 0];
        // SHA-256 digests of `msl_blob` and `bmap` above for Metal supplemental reflection.
        const MSL_SHA256: [u8; 32] = [
            221, 121, 70, 81, 201, 45, 194, 137, 150, 207, 149, 208, 211, 26, 107, 140, 119, 245,
            252, 169, 16, 218, 42, 34, 104, 243, 223, 9, 71, 219, 19, 105,
        ];
        const BMAP_SHA256: [u8; 32] = [
            243, 41, 21, 53, 92, 67, 255, 85, 239, 229, 13, 156, 104, 28, 221, 155, 122, 225, 21,
            221, 88, 173, 143, 28, 7, 238, 41, 56, 37, 214, 26, 133,
        ];
        let mut refl = vec![1u8]; // SUPPLEMENTAL_REFLECTION_VERSION
        refl.extend_from_slice(&MSL_SHA256);
        refl.extend_from_slice(&BMAP_SHA256);
        refl.push(1); // 1 entry: fs_main
        refl.push(1); // stage = Fragment
        refl.extend_from_slice(&(7u16).to_le_bytes());
        refl.extend_from_slice(b"fs_main");
        refl.extend_from_slice(&(7u16).to_le_bytes());
        refl.extend_from_slice(b"fs_main");
        for wg in [1u32, 1, 1] {
            refl.extend_from_slice(&wg.to_le_bytes());
        }
        refl.extend_from_slice(&[0, 0]); // 0 inputs, 0 outputs
        refl.extend_from_slice(&0u16.to_le_bytes()); // 0 bindings

        let mut entry_bindings = vec![1u8, 1u8]; // 1 fragment entry
        entry_bindings.extend_from_slice(&(7u16).to_le_bytes());
        entry_bindings.extend_from_slice(b"fs_main");
        entry_bindings.push(0); // 0 bindings

        let variants: &[(u8, &[u8])] = &[
            (WGSL_SOURCE_TARGET, &wgsl_blob),
            (WGSL_BINDING_MAP_TARGET, &bmap),
            (WEBGL2_SOURCE_TARGET, &glsl_blob),
            (WEBGL2_BINDING_MAP_TARGET, &bmap),
            (WEBGL2_VERTEX_FIXUP_TARGET, b"\x01\x00\x00"),
            (WEBGL2_FRAGMENT_FIXUP_TARGET, b"\x01\x00\x00"),
            (APPLE_METAL_SOURCE_TARGET, &msl_blob),
            (APPLE_METAL_BINDING_MAP_TARGET, &bmap),
            (VULKAN_SPIRV_SOURCE_TARGET, &spv_blob),
            (VULKAN_SPIRV_BINDING_MAP_TARGET, &bmap),
        ];
        let sections: &[(u8, &[u8])] = &[
            (ENTRY_BINDINGS_SECTION, &entry_bindings),
            (SUPPLEMENTAL_REFLECTION_SECTION, &refl),
            (NUX_INTERFACE_SECTION, &nxif),
        ];

        let mut out = vec![0u8];
        out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
        out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
        out.push(variants.len() as u8);
        out.push(sections.len() as u8);
        let mut offset = 0u32;
        for &(target, blob) in variants {
            out.push(target);
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
            offset += blob.len() as u32;
        }
        for &(tag, payload) in sections {
            out.push(tag);
            out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            out.extend_from_slice(payload);
        }
        for &(_, blob) in variants {
            out.extend_from_slice(blob);
        }
        (out, iface)
    }

    #[test]
    fn shader_table_registers_sliced_platform_envelopes() {
        let (full, expected_iface) = sample_enveloped_all_targets();
        let apple = slice_enveloped_rstb(&full, RstbTargetProfile::AppleMetal).unwrap();
        let android = slice_enveloped_rstb(&full, RstbTargetProfile::AndroidVulkan).unwrap();
        let web = slice_enveloped_rstb(&full, RstbTargetProfile::Web).unwrap();

        let mut table = ShaderTable::new();
        assert_eq!(
            table
                .register_shader_asset(1, "fx/apple.wgsl", apple.clone())
                .unwrap(),
            expected_iface
        );
        assert!(table.asset_matches(1, "fx/apple.wgsl", &apple, None));
        assert!(!table.asset_matches(1, "fx/apple.wgsl", &full, None));

        assert_eq!(
            table
                .register_shader_asset(2, "fx/android.wgsl", android.clone())
                .unwrap(),
            expected_iface
        );
        assert!(table.asset_matches(2, "fx/android.wgsl", &android, None));

        assert_eq!(
            table
                .register_shader_asset(3, "fx/web.wgsl", web.clone())
                .unwrap(),
            expected_iface
        );
        assert!(table.asset_matches(3, "fx/web.wgsl", &web, None));

        // Truncated or malformed sliced envelopes fail closed.
        assert!(table.register_shader_asset(4, "fx/bad.wgsl", apple[..10].to_vec()).is_err());
    }

    #[test]
    fn prewarm_warms_deferred_non_material3d_assets_skips_material3d_and_resets_on_ore_switch() {
        use nux_ore_metal::context::{Context, ContextApi, FrameDescriptor};
        use nux_ore_metal::gpu_resource::AnyResourceHandle;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use nux_render_api::{
            ColorInt, FillRule, NullFactory, RenderBuffer, RenderBufferFlags, RenderBufferType,
            RenderPath, RenderShader,
        };
        use std::cell::{Cell, RefCell};
        use std::ffi::c_void;

        struct StubOre {
            base: Context,
            shader_module_calls: Rc<Cell<usize>>,
        }
        impl ContextApi for StubOre {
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
                None
            }
            fn makeShaderModule(&mut self, _: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                self.shader_module_calls
                    .set(self.shader_module_calls.get().saturating_add(1));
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
            fn shaderTarget(&self) -> nux_ore_metal::context::ShaderTarget {
                nux_ore_metal::context::ShaderTarget::wgsl
            }
        }

        struct OreFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for OreFactory {
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                sz: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, sz)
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
                r: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, colors, stops)
            }
            fn make_render_path(
                &mut self,
                raw: nux_render_api::RawPath,
                rule: FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(raw, rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn nux_render_api::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
        }

        let build_envelope = |hook_kind: ShaderHookKind| -> Vec<u8> {
            let iface = ShaderInterface {
                hook_kind,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags::default(),
            };
            let nxif = encode_shader_interface(&iface).unwrap_or_default();
            let mut wgsl_container = Vec::new();
            wgsl_container.push(2u8); // entry_count = 2 (vs_main + fs_main)
            for (stage, name) in [(0u8, b"vs_main" as &[u8]), (1u8, b"fs_main" as &[u8])] {
                wgsl_container.push(stage);
                wgsl_container.extend_from_slice(&(name.len() as u16).to_le_bytes());
                wgsl_container.extend_from_slice(name);
                wgsl_container.extend_from_slice(&(name.len() as u16).to_le_bytes());
                wgsl_container.extend_from_slice(name);
            }
            let src = b"@vertex fn vs_main() {} @fragment fn fs_main() {}";
            wgsl_container.extend_from_slice(&(src.len() as u32).to_le_bytes());
            wgsl_container.extend_from_slice(src);
            // Valid empty WGSL binding map (version=3, allocator=2, entry_size=18, counts=0).
            let binding_map: [u8; 12] = [3, 2, 18, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let variants: &[(u8, &[u8])] = &[
                (WGSL_SOURCE_TARGET, wgsl_container.as_slice()),
                (WGSL_BINDING_MAP_TARGET, binding_map.as_slice()),
            ];
            let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, nxif.as_slice())];
            let mut out = vec![0u8];
            out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
            out.push(variants.len() as u8);
            out.push(sections.len() as u8);
            let mut offset = 0u32;
            for &(target, blob) in variants {
                out.push(target);
                out.extend_from_slice(&offset.to_le_bytes());
                out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
                offset = offset.saturating_add(blob.len() as u32);
            }
            for &(tag, payload) in sections {
                out.push(tag);
                out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
                out.extend_from_slice(payload);
            }
            for &(_, blob) in variants {
                out.extend_from_slice(blob);
            }
            out
        };

        let mut table = ShaderTable::new();
        assert!(
            table
                .register_shader_asset(1, "live_depth.wgsl", build_envelope(ShaderHookKind::Surface))
                .is_ok()
        );
        assert!(
            table
                .register_shader_asset(
                    2,
                    "deferred_surface.wgsl",
                    build_envelope(ShaderHookKind::Surface),
                )
                .is_ok()
        );
        assert!(
            table
                .register_shader_asset(3, "deferred_paint.wgsl", build_envelope(ShaderHookKind::Paint))
                .is_ok()
        );
        assert!(
            table
                .register_shader_asset(
                    4,
                    "deferred_effect.wgsl",
                    build_envelope(ShaderHookKind::LayerEffect),
                )
                .is_ok()
        );
        assert!(
            table
                .register_shader_asset(5, "mat3d.wgsl", build_envelope(ShaderHookKind::Material3d))
                .is_ok()
        );

        // Mount only asset 1 (Surface with depth=true) and asset 5 (Material3d) on Frame 0;
        // leave assets 2 (Surface), 3 (Paint), and 4 (LayerEffect) unmounted (deferred routes).
        let s1 = table.alloc_shader(NodeIdx(1), NodeIdx::NONE, ShaderNodeRole::Surface);
        table.set_shader_property(s1, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(1));
        table.set_shader_property(s1, PROP_SHADER_DRAWABLE_DEPTH, BorrowedValue::Bool(true));
        let s5 = table.alloc_shader(NodeIdx(5), NodeIdx::NONE, ShaderNodeRole::Surface);
        table.set_shader_property(s5, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(5));

        let ore1_calls = Rc::new(Cell::new(0usize));
        let ore1: OreContextHandle = Rc::new(RefCell::new(StubOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            shader_module_calls: Rc::clone(&ore1_calls),
        }));
        let mut fac1 = OreFactory {
            inner: NullFactory,
            ore: Rc::clone(&ore1),
        };
        table.prewarm_registered_assets(&mut fac1);
        assert!(
            table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(1, 0, true)),
            "live depth=true Surface asset must be prewarmed with depth=true"
        );
        assert!(
            !table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(1, 0, false)),
            "live depth=true asset must not redundantly prewarm depth=false"
        );
        assert!(
            table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(2, 0, false)),
            "deferred Surface asset must be prewarmed on Frame 0 with depth=false"
        );
        assert!(
            table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(3, 3, false)),
            "deferred Paint asset must be prewarmed on Frame 0"
        );
        assert!(
            table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(4, 0, false)),
            "deferred LayerEffect asset must be prewarmed on Frame 0"
        );
        assert!(
            !table.has_any_prewarmed_variant(5),
            "Material3d asset must NOT be prewarmed as a 2D hook"
        );
        let calls_after_frame0 = ore1_calls.get();
        assert_eq!(
            calls_after_frame0, 4,
            "exactly the 4 non-Material3d assets must compile on Frame 0"
        );

        // Second Frame-0/steady call on same OreContext must be a zero-compile no-op.
        table.prewarm_registered_assets(&mut fac1);
        assert_eq!(ore1_calls.get(), calls_after_frame0);

        // Mounting deferred asset 2 later with depth=true prewarms its depth=true variant cleanly.
        let s2 = table.alloc_shader(NodeIdx(2), NodeIdx::NONE, ShaderNodeRole::Surface);
        table.set_shader_property(s2, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(2));
        table.set_shader_property(s2, PROP_SHADER_DRAWABLE_DEPTH, BorrowedValue::Bool(true));
        table.prewarm_registered_assets(&mut fac1);
        assert!(
            table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(2, 0, true))
        );
        assert_eq!(ore1_calls.get(), calls_after_frame0 + 1);

        // Switching OreContext clears prewarmed set & gpu_cache, tracks the new context,
        // and re-warms registered non-Material3d assets on the new OreContext.
        let ore2_calls = Rc::new(Cell::new(0usize));
        let ore2: OreContextHandle = Rc::new(RefCell::new(StubOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            shader_module_calls: Rc::clone(&ore2_calls),
        }));
        let mut fac2 = OreFactory {
            inner: NullFactory,
            ore: Rc::clone(&ore2),
        };
        table.retire_shader(s1);
        table.retire_shader(s2);
        table.prewarm_registered_assets(&mut fac2);
        assert!(
            !table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(1, 0, true)),
            "OreContext switch must drop prior live-only depth=true entries"
        );
        assert!(
            table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(1, 0, false))
                && table
                    .prewarmed_assets
                    .contains(&ShaderTable::prewarm_key(2, 0, false))
                && table
                    .prewarmed_assets
                    .contains(&ShaderTable::prewarm_key(3, 3, false))
                && table
                    .prewarmed_assets
                    .contains(&ShaderTable::prewarm_key(4, 0, false)),
            "OreContext switch must re-warm registered non-Material3d assets on the new context"
        );
        assert!(
            !table.has_any_prewarmed_variant(5),
            "Material3d asset must stay excluded after OreContext switch"
        );
        assert_eq!(ore2_calls.get(), 4);
        assert!(
            table
                .last_prewarm_ore
                .as_ref()
                .is_some_and(|w| weak_ore_matches(w, &ore2))
        );
    }

    #[test]
    fn prewarm_registered_assets_async_prioritizes_mounted_then_deferred_and_retries_capacity() {
        use nux_ore_metal::context::{
            Context, ContextApi, FrameDescriptor, ShaderPrewarmPipelineHint, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::AnyResourceHandle;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureFormat,
            TextureViewDesc,
        };
        use nux_render_api::shader_asset::{
            RSTB_VERSION, WGSL_BINDING_MAP_TARGET, WGSL_SOURCE_TARGET,
        };
        use nux_render_api::{
            ColorInt, FillRule, Material3dFlags, NUX_INTERFACE_SECTION, NullFactory, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderPath, RenderShader, ShaderReadFlags,
            encode_shader_interface,
        };
        use std::cell::{Cell, RefCell};
        use std::ffi::c_void;

        struct AsyncPrewarmOre {
            base: Context,
            admit_limit: Rc<Cell<usize>>,
            eviction_gen: Rc<Cell<u64>>,
            admitted: Rc<RefCell<Vec<(String, usize, bool, bool)>>>,
            sync_module_calls: Rc<Cell<usize>>,
        }
        #[allow(non_snake_case)]
        impl ContextApi for AsyncPrewarmOre {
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
                None
            }
            fn makeShaderModule(&mut self, _: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
                self.sync_module_calls.set(self.sync_module_calls.get() + 1);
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
            fn supportsShaderPrewarm(&self) -> bool {
                true
            }
            fn hasShaderPrewarmCapacity(&self) -> bool {
                self.admitted.borrow().len() < self.admit_limit.get()
            }
            fn shaderPrewarmEvictionGeneration(&self) -> u64 {
                self.eviction_gen.get()
            }
            fn prewarmShaderSource(
                &mut self,
                code: &[u8],
                hint: Option<&ShaderPrewarmPipelineHint>,
            ) -> bool {
                if self.admitted.borrow().len() >= self.admit_limit.get() {
                    return false;
                }
                let tag = std::str::from_utf8(code)
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                let (vb_count, has_depth, spec) = hint.map_or((0, false, false), |h| {
                    (
                        h.vertex_buffers.len(),
                        h.depth_format == TextureFormat::depth32float,
                        h.speculative,
                    )
                });
                self.admitted
                    .borrow_mut()
                    .push((tag, vb_count, has_depth, spec));
                true
            }
        }

        struct OreFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for OreFactory {
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                sz: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, sz)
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
                r: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, colors, stops)
            }
            fn make_render_path(
                &mut self,
                raw: nux_render_api::RawPath,
                rule: FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(raw, rule)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn nux_render_api::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                bytes: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(bytes)
            }
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
            }
        }

        let build_envelope = |tag: &str, hook_kind: ShaderHookKind| -> Vec<u8> {
            let iface = ShaderInterface {
                hook_kind,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags::default(),
            };
            let nxif = encode_shader_interface(&iface).unwrap();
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
            let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, nxif.as_slice())];
            let mut out = vec![0u8];
            out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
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

        let mut table = ShaderTable::new();
        // Register deferred route-2 shaders with LOWER asset_ids than mounted Frame-0 shader (20)
        // to verify mounted Frame-0 shaders are prioritized STRICTLY ahead of deferred routes.
        table
            .register_shader_asset(1, "route2_surface.wgsl", build_envelope("route2_surf", ShaderHookKind::Surface))
            .unwrap();
        table
            .register_shader_asset(2, "route2_paint.wgsl", build_envelope("route2_paint", ShaderHookKind::Paint))
            .unwrap();
        table
            .register_shader_asset(20, "frame0_grid.wgsl", build_envelope("frame0_grid", ShaderHookKind::Surface))
            .unwrap();
        table
            .register_shader_asset(30, "mat3d.wgsl", build_envelope("mat3d", ShaderHookKind::Material3d))
            .unwrap();

        let s20 = table.alloc_shader(NodeIdx(20), NodeIdx::NONE, ShaderNodeRole::Surface);
        table.set_shader_property(s20, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(20));
        table.set_shader_property(s20, PROP_SHADER_DRAWABLE_DEPTH, BorrowedValue::Bool(true));
        table.set_shader_property(
            s20,
            PROP_SHADER_DRAWABLE_GEOMETRY_KIND,
            BorrowedValue::Unsigned(ShaderGeometryKind::Grid as u32),
        );

        let limit = Rc::new(Cell::new(1usize));
        let eviction_gen = Rc::new(Cell::new(0u64));
        let admitted = Rc::new(RefCell::new(Vec::new()));
        let sync_calls = Rc::new(Cell::new(0usize));
        let ore: OreContextHandle = Rc::new(RefCell::new(AsyncPrewarmOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            admit_limit: Rc::clone(&limit),
            eviction_gen: Rc::clone(&eviction_gen),
            admitted: Rc::clone(&admitted),
            sync_module_calls: Rc::clone(&sync_calls),
        }));
        let mut fac = OreFactory {
            inner: NullFactory,
            ore,
        };

        // Frame 0 with cap=1: ONLY mounted Frame-0 Grid+depth shader (20) is admitted;
        // 0 synchronous makeShaderModule calls occur.
        table.prewarm_registered_assets(&mut fac);
        assert_eq!(sync_calls.get(), 0, "async backend must not compile synchronously in prewarm");
        assert_eq!(
            *admitted.borrow(),
            vec![("// frame0_grid".to_owned(), 1, true, false)],
            "live mounted Frame-0 shader must enqueue ahead of deferred route shaders"
        );
        assert!(table.prewarmed_assets.contains(&ShaderTable::prewarm_key(20, 1, true)));
        assert!(!table.prewarmed_assets.contains(&ShaderTable::prewarm_key(1, 0, false)));

        // Frame 1 opens capacity: deferred route-2 Surface (0 VBs) and Paint (1 VB) enqueue;
        // Material3d (30) remains excluded.
        limit.set(usize::MAX);
        table.prewarm_registered_assets(&mut fac);
        assert_eq!(sync_calls.get(), 0);
        assert_eq!(
            *admitted.borrow(),
            vec![
                ("// frame0_grid".to_owned(), 1, true, false),
                ("// route2_surf".to_owned(), 0, false, false),
                ("// route2_paint".to_owned(), 1, false, false),
            ]
        );

        // Steady-state Frame 2 is a zero-work no-op.
        table.prewarm_registered_assets(&mut fac);
        assert_eq!(admitted.borrow().len(), 3);

        // Mounting deferred Quad asset 1 with BOTH Quad and Grid overrides prewarms the
        // new Grid variant (1 VB) instead of colliding on asset_id alone.
        let s1_quad = table.alloc_shader(NodeIdx(101), NodeIdx::NONE, ShaderNodeRole::Surface);
        table.set_shader_property(s1_quad, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(1));
        let s1_grid = table.alloc_shader(NodeIdx(102), NodeIdx::NONE, ShaderNodeRole::Surface);
        table.set_shader_property(s1_grid, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(1));
        table.set_shader_property(
            s1_grid,
            PROP_SHADER_DRAWABLE_GEOMETRY_KIND,
            BorrowedValue::Unsigned(ShaderGeometryKind::Grid as u32),
        );
        table.prewarm_registered_assets(&mut fac);
        assert_eq!(
            admitted.borrow().len(),
            4,
            "Grid geometry override on already-Quad-prewarmed asset must prewarm its Grid PSO"
        );
        assert_eq!(
            admitted.borrow().last().unwrap(),
            &("// route2_surf".to_owned(), 1, false, false)
        );
        assert!(table.prewarmed_assets.contains(&ShaderTable::prewarm_key(1, 0, false)));
        assert!(table.prewarmed_assets.contains(&ShaderTable::prewarm_key(1, 1, false)));

        // Advancing backend eviction generation clears prewarmed_assets and re-admits all
        // active (Quad+Grid for asset 1, Grid+depth for asset 20) + deferred (asset 2) variants!
        eviction_gen.set(1);
        table.prewarm_registered_assets(&mut fac);
        assert_eq!(
            admitted.borrow().len(),
            8,
            "eviction generation bump must re-admit both Quad & Grid variants of asset 1, asset 20, and deferred asset 2"
        );
        assert_eq!(
            &admitted.borrow()[4..],
            &[
                ("// route2_surf".to_owned(), 0, false, false),
                ("// route2_surf".to_owned(), 1, false, false),
                ("// frame0_grid".to_owned(), 1, true, false),
                ("// route2_paint".to_owned(), 1, false, false),
            ]
        );
        // Subsequent frame at same eviction_gen is a zero-work no-op.
        table.prewarm_registered_assets(&mut fac);
        assert_eq!(admitted.borrow().len(), 8);
    }

    #[test]
    fn scene_prewarm_schedule_prioritizes_mounted_2d_and_3d_ahead_of_deferred_2d() {
        use crate::scene::Scene;
        use nux_ore_metal::context::{
            Context, ContextApi, FrameDescriptor, ShaderPrewarmPipelineHint, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::AnyResourceHandle;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureViewDesc,
        };
        use nux_render_api::shader_asset::{
            APPLE_METAL_BINDING_MAP_TARGET, APPLE_METAL_SOURCE_TARGET, RSTB_VERSION,
            WGSL_BINDING_MAP_TARGET, WGSL_SOURCE_TARGET,
        };
        use nux_render_api::{
            ColorInt, FillRule, Material3dFlags, NUX_INTERFACE_SECTION, NullFactory, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderPath, RenderShader, ShaderReadFlags,
            encode_shader_interface,
        };
        use std::cell::RefCell;
        use std::ffi::c_void;

        struct OrderSpyOre {
            base: Context,
            target: ShaderTarget,
            events: Rc<RefCell<Vec<String>>>,
        }
        #[allow(non_snake_case)]
        impl ContextApi for OrderSpyOre {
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
            fn supportsShaderPrewarm(&self) -> bool {
                true
            }
            fn hasShaderPrewarmCapacity(&self) -> bool {
                true
            }
            fn prewarmShaderSource(
                &mut self,
                code: &[u8],
                hint: Option<&ShaderPrewarmPipelineHint>,
            ) -> bool {
                let label = hint
                    .and_then(|h| h.label.as_deref())
                    .unwrap_or("unknown");
                if label == "nuxie.shader.hook" {
                    let tag = std::str::from_utf8(code)
                        .unwrap_or("")
                        .lines()
                        .next()
                        .unwrap_or("hook")
                        .to_owned();
                    self.events.borrow_mut().push(tag);
                } else {
                    self.events.borrow_mut().push(label.to_owned());
                }
                true
            }
        }

        struct OreFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for OreFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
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
            fn make_render_path(
                &mut self,
                p: nux_render_api::RawPath,
                fr: FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn nux_render_api::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }

        let target_profile = if cfg!(target_os = "ios")
            && !cfg!(any(
                feature = "builtin-shaders-all",
                feature = "builtin-shaders-wgsl"
            ))
        {
            ShaderTarget::msl
        } else if cfg!(target_os = "android")
            && !cfg!(any(
                feature = "builtin-shaders-all",
                feature = "builtin-shaders-wgsl"
            ))
        {
            // Android-only sliced builds retain SPIR-V built-ins without WGSL/MSL.
            return;
        } else {
            ShaderTarget::wgsl
        };

        let build_hook = |tag: &str| -> (Vec<u8>, Option<nux_render_api::GpuCanvasShaderProvenance>) {
            let iface = ShaderInterface {
                hook_kind: ShaderHookKind::Surface,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags::default(),
            };
            let nxif = encode_shader_interface(&iface).unwrap();
            let src = format!("// {tag}\n@vertex fn vs_main() {{}} @fragment fn fs_main() {{}}");
            let mut container = Vec::new();
            container.push(2u8);
            for (stage, name) in [(0u8, b"vs_main" as &[u8]), (1u8, b"fs_main" as &[u8])] {
                container.push(stage);
                container.extend_from_slice(&(name.len() as u16).to_le_bytes());
                container.extend_from_slice(name);
                container.extend_from_slice(&(name.len() as u16).to_le_bytes());
                container.extend_from_slice(name);
            }
            container.extend_from_slice(&(src.len() as u32).to_le_bytes());
            container.extend_from_slice(src.as_bytes());
            let binding_map: [u8; 12] = [3, 2, 18, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let variants: &[(u8, &[u8])] = &[
                (WGSL_SOURCE_TARGET, container.as_slice()),
                (WGSL_BINDING_MAP_TARGET, binding_map.as_slice()),
                (APPLE_METAL_SOURCE_TARGET, container.as_slice()),
                (APPLE_METAL_BINDING_MAP_TARGET, binding_map.as_slice()),
            ];
            let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, nxif.as_slice())];
            let mut out = vec![0u8];
            out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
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
            #[allow(unsafe_code)]
            let prov = unsafe {
                nux_render_api::GpuCanvasShaderProvenance::for_verified_artifact_bytes_unchecked(
                    &out,
                )
            };
            (out, prov)
        };

        let mut scene = Scene::new();
        // Deferred 2D asset has lower ID (1) than mounted 2D asset (10).
        let (def_bytes, def_prov) = build_hook("deferred_2d");
        let (mnt_bytes, mnt_prov) = build_hook("mounted_2d");
        scene
            .shaders
            .register_shader_asset_with_provenance(1, "deferred_2d.wgsl", def_bytes, def_prov)
            .unwrap();
        scene
            .shaders
            .register_shader_asset_with_provenance(10, "mounted_2d.wgsl", mnt_bytes, mnt_prov)
            .unwrap();
        let s10 = scene
            .shaders
            .alloc_shader(NodeIdx(10), NodeIdx::NONE, ShaderNodeRole::Surface);
        scene.shaders.set_shader_property(
            s10,
            PROP_SHADER_DRAWABLE_ASSET_ID,
            BorrowedValue::Unsigned(10),
        );

        let pbr_rstb = nux_model3d::scene3d_pbr_shader_rstb();
        #[allow(unsafe_code)]
        let prov = unsafe {
            nux_render_api::GpuCanvasShaderProvenance::for_verified_artifact_bytes_unchecked(
                pbr_rstb,
            )
        };
        scene.scene3d.sync_shader_asset(RegisteredShaderAsset {
            asset_id: 50,
            name: "mat3d.wgsl".to_owned(),
            artifact_bytes: std::sync::Arc::from(pbr_rstb),
            provenance: prov,
            interface: ShaderInterface {
                hook_kind: ShaderHookKind::Material3d,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags::default(),
            },
        });

        let events = Rc::new(RefCell::new(Vec::new()));
        let ore: OreContextHandle = Rc::new(RefCell::new(OrderSpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            target: target_profile,
            events: Rc::clone(&events),
        }));
        let mut fac = OreFactory {
            inner: NullFactory,
            ore,
        };

        let _ = scene.prepare_interleaved_draw_ops(&[], &mut fac);
        let log = events.borrow();
        let idx_mounted_2d = log
            .iter()
            .position(|e| e == "// mounted_2d")
            .expect("mounted 2D must enqueue");
        let idx_builtin_3d = log
            .iter()
            .position(|e| e == "nuxie.scene3d.pbr")
            .expect("built-in 3D PBR must enqueue");
        let idx_mat3d = log
            .iter()
            .position(|e| e == "nuxie.scene3d.material")
            .expect("Material3d must enqueue");
        let idx_filter = log
            .iter()
            .position(|e| e == "nux.css_filter.down")
            .expect("css_filter must enqueue");
        let idx_deferred_2d = log
            .iter()
            .position(|e| e == "// deferred_2d")
            .expect("deferred 2D must enqueue");
        assert!(
            idx_mounted_2d < idx_builtin_3d
                && idx_builtin_3d < idx_mat3d
                && idx_mat3d < idx_filter
                && idx_filter < idx_deferred_2d,
            "expected mounted 2D < built-in 3D < Material3d < filters < deferred 2D, got: {:?}",
            *log
        );
    }

    #[cfg(target_vendor = "apple")]
    #[test]
    fn live_metal_filter_runner_and_multi_route_shader_hooks_incur_zero_warm_sync_pso_compiles() {
        use nux_ore_metal::metal::context::ContextMetal;
        use nux_render_api::{
            ColorInt, FillRule, FilterGpuCache, GpuCanvasShaderProvenance, Material3dFlags,
            NullFactory, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderPath,
            RenderShader, ShaderReadFlags, builtin_css_filter_rstb,
        };
        use std::cell::RefCell;

        let Some(metal_ctx) = ContextMetal::make_system_default() else {
            return;
        };
        let metal_rc: Rc<RefCell<ContextMetal>> = Rc::new(RefCell::new(*metal_ctx));
        let ore_handle: OreContextHandle = metal_rc.clone();

        struct LiveMetalFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for LiveMetalFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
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
            fn make_render_path(
                &mut self,
                p: nux_render_api::RawPath,
                fr: FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn nux_render_api::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }

        let mut fac = LiveMetalFactory {
            inner: NullFactory,
            ore: Rc::clone(&ore_handle),
        };

        // 1. FilterRunner off-thread prewarm compiles all 4 css_filter.rstb PSOs off-thread.
        let mut filter_cache_route1 = FilterGpuCache::new();
        assert!(filter_cache_route1.prewarm_pipelines(&mut fac));
        metal_rc.borrow().wait_for_shader_prewarm_idle();
        let compiles_after_filter_prewarm = metal_rc.borrow().pso_compile_count();
        assert_eq!(
            compiles_after_filter_prewarm, 4,
            "FilterRunner prewarm must compile all 4 css_filter.rstb Metal PSOs off-thread"
        );

        // First warm blur/filter frame on Route 1 compiles ORE wrappers against the
        // prewarmed Metal library + 4 PSOs -> strictly ZERO synchronous Metal PSO compiles!
        assert!(
            filter_cache_route1
                .ensure_pipelines_ready(&mut fac)
                .expect("route 1 filter pipelines")
        );
        assert_eq!(
            metal_rc.borrow().pso_compile_count(),
            compiles_after_filter_prewarm,
            "first warm FilterRunner frame after prewarm must incur 0 synchronous Metal PSO compiles"
        );

        // Route 2 brand-new FilterGpuCache on the same OreContext hits SharedFilterPipelineCache
        // directly -> 0 ORE pipeline creations AND 0 Metal PSO compiles!
        let mut filter_cache_route2 = FilterGpuCache::new();
        assert!(filter_cache_route2.prewarm_pipelines(&mut fac));
        assert!(
            filter_cache_route2
                .ensure_pipelines_ready(&mut fac)
                .expect("route 2 filter pipelines")
        );
        assert_eq!(
            filter_cache_route2.pipeline_generation(),
            0,
            "Route 2 FilterGpuCache must hit SharedFilterPipelineCache without compiling new ORE pipelines"
        );
        assert_eq!(
            metal_rc.borrow().pso_compile_count(),
            compiles_after_filter_prewarm,
            "Route 2 FilterRunner switch must incur 0 synchronous Metal PSO compiles"
        );

        // 2. Multi-route / deferred-visibility ShaderHook off-thread prewarm on live ContextMetal:
        //    Reuse the real embedded 4-backend `css_filter.rstb` MSL bytes wrapped with
        //    verified provenance as a Surface shader hook (`vs_main` + `fs_downsample` fallback),
        //    prewarm via `ShaderHookGpuCache::prewarm_asset_async`, then compile synchronously on
        //    Route 1 AND Route 2 -> strictly 0 warm synchronous Metal PSO compiles!
        let hook_bytes = builtin_css_filter_rstb();
        #[allow(unsafe_code)]
        let prov = unsafe { GpuCanvasShaderProvenance::for_verified_artifact_bytes_unchecked(hook_bytes) }
            .expect("provenance");
        let hook_iface = ShaderInterface {
            hook_kind: ShaderHookKind::Surface,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: Material3dFlags::default(),
        };
        assert!(ShaderHookGpuCache::prewarm_asset_async(
            &ore_handle,
            10,
            hook_bytes,
            Some(prov.clone()),
            &hook_iface,
            None,
            false,
            false,
        ));
        metal_rc.borrow().wait_for_shader_prewarm_idle();
        let compiles_after_hook_prewarm = metal_rc.borrow().pso_compile_count();
        assert_eq!(
            compiles_after_hook_prewarm,
            compiles_after_filter_prewarm + 1,
            "async hook prewarm must compile the premultiplied Surface PSO off-thread"
        );

        // Route 1 first draw compiles ORE wrapper against warm Metal PSO cache -> 0 Metal PSO compiles!
        let mut hook_route1 = ShaderHookGpuCache::new();
        hook_route1.prewarm_asset(&mut fac, 10, hook_bytes, Some(prov.clone()), &hook_iface, false);
        assert_eq!(
            metal_rc.borrow().pso_compile_count(),
            compiles_after_hook_prewarm,
            "first warm draw after async prewarm must incur 0 synchronous Metal PSO compiles"
        );

        // Route 2 brand-new ShaderHookGpuCache with a different asset_id hits SharedShaderHookCache
        // on OreContext directly -> 0 Metal PSO compiles and shared_cache_len == 1!
        let mut hook_route2 = ShaderHookGpuCache::new();
        hook_route2.prewarm_asset(&mut fac, 99, hook_bytes, Some(prov), &hook_iface, false);
        assert_eq!(
            metal_rc.borrow().pso_compile_count(),
            compiles_after_hook_prewarm,
            "Route 2 switch must incur 0 synchronous Metal PSO compiles"
        );
        assert_eq!(ShaderHookGpuCache::shared_cache_len(&ore_handle), 1);
    }

    #[test]
    fn prewarm_handles_first_child_pass_depth_mid_batch_eviction_and_deferred_working_set_cap() {
        use nux_ore_metal::context::{
            Context, ContextApi, FrameDescriptor, ShaderPrewarmPipelineHint, ShaderTarget,
        };
        use nux_ore_metal::gpu_resource::AnyResourceHandle;
        use nux_ore_metal::render_pass::RenderPassApi;
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, PipelineDesc,
            RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureFormat,
            TextureViewDesc,
        };
        use nux_render_api::shader_asset::{
            RSTB_VERSION, WGSL_BINDING_MAP_TARGET, WGSL_SOURCE_TARGET,
        };
        use nux_render_api::{
            ColorInt, FillRule, Material3dFlags, NUX_INTERFACE_SECTION, NullFactory, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderPath, RenderShader, ShaderReadFlags,
            encode_shader_interface,
        };
        use std::cell::{Cell, RefCell};
        use std::ffi::c_void;

        struct SpyOre {
            base: Context,
            eviction_gen: Rc<Cell<u64>>,
            evict_on_tag: Rc<RefCell<Option<String>>>,
            admitted: Rc<RefCell<Vec<(String, usize, bool)>>>,
        }
        #[allow(non_snake_case)]
        impl ContextApi for SpyOre {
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
            fn supportsShaderPrewarm(&self) -> bool {
                true
            }
            fn hasShaderPrewarmCapacity(&self) -> bool {
                true
            }
            fn shaderPrewarmEvictionGeneration(&self) -> u64 {
                self.eviction_gen.get()
            }
            fn prewarmShaderSource(
                &mut self,
                code: &[u8],
                hint: Option<&ShaderPrewarmPipelineHint>,
            ) -> bool {
                let tag = std::str::from_utf8(code)
                    .unwrap_or("")
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_owned();
                if self.evict_on_tag.borrow().as_deref() == Some(tag.as_str()) {
                    self.eviction_gen.set(self.eviction_gen.get() + 1);
                    *self.evict_on_tag.borrow_mut() = None;
                }
                let (vbs, has_depth) = hint.map_or((0, false), |h| {
                    (
                        h.vertex_buffers.len(),
                        h.depth_format == TextureFormat::depth32float,
                    )
                });
                self.admitted.borrow_mut().push((tag, vbs, has_depth));
                true
            }
        }

        struct OreFactory {
            inner: NullFactory,
            ore: OreContextHandle,
        }
        impl Factory for OreFactory {
            fn ore(&mut self) -> Option<OreContextHandle> {
                Some(Rc::clone(&self.ore))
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
            fn make_render_path(
                &mut self,
                p: nux_render_api::RawPath,
                fr: FillRule,
            ) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn nux_render_api::RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }

        let build_envelope = |tag: &str| -> Vec<u8> {
            let iface = ShaderInterface {
                hook_kind: ShaderHookKind::Surface,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags::default(),
            };
            let nxif = encode_shader_interface(&iface).unwrap();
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
            let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, nxif.as_slice())];
            let mut out = vec![0u8];
            out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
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

        // 1. First ordered child pass of a depth=true Surface must warm WITH depth=true
        //    and its interface geometry (Quad, 0 VBs) even when the parent shares the same
        //    asset with a Grid override (1 VB); second ordered pass must warm depth=false.
        let mut table = ShaderTable::new();
        table
            .register_shader_asset(1, "shared.wgsl", build_envelope("shared"))
            .unwrap();
        table
            .register_shader_asset(2, "post.wgsl", build_envelope("post"))
            .unwrap();
        let owner = table.alloc_shader(NodeIdx(10), NodeIdx::NONE, ShaderNodeRole::Surface);
        table.set_shader_property(owner, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(1));
        table.set_shader_property(owner, PROP_SHADER_DRAWABLE_DEPTH, BorrowedValue::Bool(true));
        table.set_shader_property(
            owner,
            PROP_SHADER_DRAWABLE_GEOMETRY_KIND,
            BorrowedValue::Unsigned(ShaderGeometryKind::Grid as u32),
        );
        // Allocate higher pass_order FIRST to verify ordering by `(pass_order, pass_idx)`.
        let p_second = table.alloc_pass(NodeIdx(11), owner);
        table.set_pass_property(p_second, PROP_SHADER_PASS_ASSET_ID, BorrowedValue::Unsigned(2));
        table.set_pass_property(p_second, PROP_SHADER_PASS_ORDER, BorrowedValue::Unsigned(20));
        let p_first = table.alloc_pass(NodeIdx(12), owner);
        table.set_pass_property(p_first, PROP_SHADER_PASS_ASSET_ID, BorrowedValue::Unsigned(1));
        table.set_pass_property(p_first, PROP_SHADER_PASS_ORDER, BorrowedValue::Unsigned(5));

        let ev_gen = Rc::new(Cell::new(0u64));
        let evict_on = Rc::new(RefCell::new(None));
        let admitted = Rc::new(RefCell::new(Vec::new()));
        let ore: OreContextHandle = Rc::new(RefCell::new(SpyOre {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            eviction_gen: Rc::clone(&ev_gen),
            evict_on_tag: Rc::clone(&evict_on),
            admitted: Rc::clone(&admitted),
        }));
        let mut fac = OreFactory {
            inner: NullFactory,
            ore,
        };

        table.prewarm_mounted_assets(&mut fac);
        assert_eq!(
            *admitted.borrow(),
            vec![
                ("// shared".to_owned(), 0, true), // first ordered child pass: Quad + depth=true
                ("// shared".to_owned(), 1, true), // parent Surface: Grid + depth=true
                ("// post".to_owned(), 0, false),  // second ordered child pass: Quad + depth=false
            ],
            "first ordered child pass must warm with depth=true and interface Quad geometry alongside parent Grid+depth"
        );

        // 2. Mid-batch eviction must NOT retain items admitted earlier in the SAME batch!
        let mut ev_table = ShaderTable::new();
        ev_table
            .register_shader_asset(1, "a.wgsl", build_envelope("a"))
            .unwrap();
        ev_table
            .register_shader_asset(2, "b.wgsl", build_envelope("b"))
            .unwrap();
        let sa = ev_table.alloc_shader(NodeIdx(1), NodeIdx::NONE, ShaderNodeRole::Surface);
        ev_table.set_shader_property(sa, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(1));
        let sb = ev_table.alloc_shader(NodeIdx(2), NodeIdx::NONE, ShaderNodeRole::Surface);
        ev_table.set_shader_property(sb, PROP_SHADER_DRAWABLE_ASSET_ID, BorrowedValue::Unsigned(2));

        admitted.borrow_mut().clear();
        *evict_on.borrow_mut() = Some("// b".to_owned());
        ev_table.prewarm_mounted_assets(&mut fac);
        assert!(
            !ev_table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(1, 0, false)),
            "earlier batch item A must not stay marked warm when later item B triggered an eviction"
        );
        assert!(
            ev_table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(2, 0, false)),
            "just-admitted MRU item B must stay marked warm at the new eviction generation"
        );
        // Next frame re-validates A cleanly without re-submitting B!
        admitted.borrow_mut().clear();
        ev_table.prewarm_mounted_assets(&mut fac);
        assert_eq!(*admitted.borrow(), vec![("// a".to_owned(), 0, false)]);

        // 3. Oversized deferred shader roster is capped at MAX_DEFERRED_SHADER_PREWARM_WORKING_SET
        //    so deferred routes cannot wrap Metal's 128-library LRU and evict mounted shaders.
        let mut big_table = ShaderTable::new();
        for id in 1u32..=90u32 {
            big_table
                .register_shader_asset(id, format!("s{id}.wgsl"), build_envelope(&format!("s{id}")))
                .unwrap();
        }
        for mounted_id in [89u32, 90u32] {
            let sid = big_table.alloc_shader(
                NodeIdx(mounted_id),
                NodeIdx::NONE,
                ShaderNodeRole::Surface,
            );
            big_table.set_shader_property(
                sid,
                PROP_SHADER_DRAWABLE_ASSET_ID,
                BorrowedValue::Unsigned(mounted_id),
            );
        }
        admitted.borrow_mut().clear();
        big_table.prewarm_registered_assets(&mut fac);
        assert_eq!(
            admitted.borrow().len(),
            MAX_DEFERRED_SHADER_PREWARM_WORKING_SET,
            "mounted + deferred prewarms must be capped at MAX_DEFERRED_SHADER_PREWARM_WORKING_SET"
        );
        assert!(
            big_table
                .prewarmed_assets
                .contains(&ShaderTable::prewarm_key(89, 0, false))
                && big_table
                    .prewarmed_assets
                    .contains(&ShaderTable::prewarm_key(90, 0, false)),
            "all mounted shaders must be admitted ahead of capped deferred shaders"
        );
        assert!(big_table.deferred_prewarm_done);
        // Next frame is O(1) zero-work no-op (zero thrash!).
        big_table.prewarm_registered_assets(&mut fac);
        assert_eq!(admitted.borrow().len(), MAX_DEFERRED_SHADER_PREWARM_WORKING_SET);

        // 4. Multi-pass `@pass` deferred shaders are ALSO bounded by total PSO count
        //    (`MAX_DEFERRED_SHADER_PREWARM_PSOS = 192`), so 40 eight-pass deferred shaders
        //    (320 potential PSOs) stop cleanly at 24 * 8 = 192 PSOs instead of overflowing Metal's
        //    384-PSO cap and thrashing!
        let build_eight_pass_envelope = |tag: &str| -> Vec<u8> {
            use nux_render_api::ShaderPassSpec;
            let mut passes = Vec::new();
            let mut wgsl_container = Vec::new();
            wgsl_container.push(9u8); // vs_main + 8 fragment passes
            wgsl_container.push(0u8);
            let vs_b = b"vs_main";
            wgsl_container.extend_from_slice(&(vs_b.len() as u16).to_le_bytes());
            wgsl_container.extend_from_slice(vs_b);
            wgsl_container.extend_from_slice(&(vs_b.len() as u16).to_le_bytes());
            wgsl_container.extend_from_slice(vs_b);
            let mut src = format!("// {tag}\n@vertex fn vs_main() {{}}\n");
            for i in 0..8usize {
                let name = format!("p{i}");
                let entry = format!("fs_p{i}");
                let reads = if i == 0 {
                    Vec::new()
                } else {
                    vec![format!("p{}", i - 1)]
                };
                passes.push(ShaderPassSpec {
                    name,
                    entry_point: entry.clone(),
                    scale: 1.0,
                    reads,
                });
                src.push_str(&format!("@fragment fn {entry}() {{}}\n"));
                wgsl_container.push(1u8);
                wgsl_container.extend_from_slice(&(entry.len() as u16).to_le_bytes());
                wgsl_container.extend_from_slice(entry.as_bytes());
                wgsl_container.extend_from_slice(&(entry.len() as u16).to_le_bytes());
                wgsl_container.extend_from_slice(entry.as_bytes());
            }
            wgsl_container.extend_from_slice(&(src.len() as u32).to_le_bytes());
            wgsl_container.extend_from_slice(src.as_bytes());
            let iface = ShaderInterface {
                hook_kind: ShaderHookKind::Surface,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes,
                material_flags: Material3dFlags::default(),
            };
            let nxif = encode_shader_interface(&iface).unwrap();
            let binding_map: [u8; 12] = [3, 2, 18, 0, 0, 0, 0, 0, 0, 0, 0, 0];
            let variants: &[(u8, &[u8])] = &[
                (WGSL_SOURCE_TARGET, wgsl_container.as_slice()),
                (WGSL_BINDING_MAP_TARGET, binding_map.as_slice()),
            ];
            let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, nxif.as_slice())];
            let mut out = vec![0u8];
            out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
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
        let mut multipass_table = ShaderTable::new();
        for id in 1u32..=40u32 {
            multipass_table
                .register_shader_asset(
                    id,
                    format!("mp{id}.wgsl"),
                    build_eight_pass_envelope(&format!("mp{id}")),
                )
                .unwrap();
        }
        admitted.borrow_mut().clear();
        multipass_table.prewarm_registered_assets(&mut fac);
        assert_eq!(
            admitted.borrow().len(),
            MAX_DEFERRED_SHADER_PREWARM_PSOS,
            "40 eight-pass deferred shaders must cap at MAX_DEFERRED_SHADER_PREWARM_PSOS (192 PSOs = 24 shaders)"
        );
        assert!(multipass_table.deferred_prewarm_done);
        multipass_table.prewarm_registered_assets(&mut fac);
        assert_eq!(admitted.borrow().len(), MAX_DEFERRED_SHADER_PREWARM_PSOS);
    }
}
