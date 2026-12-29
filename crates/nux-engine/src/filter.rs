//! Flat Data-Oriented Design table for CSS `filter:` and `backdrop-filter:` (`BoxFilter` `61006`).
//!
//! Stores authored filter parameters per `BoxFilter` node (at most one per parent
//! `LayoutComponent` or `Artboard`) and drives [`FilterGpuCache`] for GPU execution.
//! Zero per-frame cost when no box in the scene carries an active filter.

use std::rc::{Rc, Weak};
use std::sync::Arc;

use crate::compact_map::CompactU64U32Map;

use nux_render_api::{
    BackdropFilterSpec, BlendMode, ColorInt, ColorMatrix5x4, CssFilterSpec,
    DeferredFrameCommitToken, DropShadowSpec, Factory, FilterGpuCache, FilterPassOutput,
    FilterSurfaceState, ImageSampler, MAX_FILTER_BLUR_RADIUS_PT, MAX_SHADER_AGGREGATE_TARGET_BYTES,
    OreContextHandle, RenderCanvasHandle, RenderCanvasPool, RenderImage, WeakOreContextHandle,
    weak_ore_matches,
};

use crate::flight::FlightTable;
use crate::id::{FilterId, NodeIdx};
use crate::nxcb::BorrowedValue;
use crate::tree::{NodeFlags, NodeKind, TreeTable};

/// Maximum aggregate GPU target bytes retained across `FilterTable`'s cached
/// static leaf-image filter outputs (`64 MiB`, unified with `FilterRunner` and
/// `OffscreenTargetPool`).
pub const MAX_STATIC_IMAGE_FILTER_CACHE_BYTES: u64 = MAX_SHADER_AGGREGATE_TARGET_BYTES;

/// Number of unused frames before an idle cached static leaf-image filter output
/// is evicted (matching `OffscreenTargetPool::IDLE_EVICT_FRAMES`).
pub const STATIC_IMAGE_FILTER_IDLE_EVICT_FRAMES: u64 = 300;

/// Consecutive cache hits before releasing intermediate blur/shadow scratch
/// textures on a settled static leaf-image filter entry.
const STATIC_IMAGE_SCRATCH_RELEASE_HITS: u16 = 2;

#[inline]
pub(crate) fn norm_f32_bits(v: f32) -> u32 {
    if v == 0.0 {
        0.0f32.to_bits()
    } else {
        v.to_bits()
    }
}

/// Exact bit-level key for one `PushClipBox` inside a static filtered leaf `<image>`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CachedClipBoxKey {
    pub clip_x: bool,
    pub clip_y: bool,
    pub rect_bits: [u32; 4],
    pub radii_bits: [u32; 8],
    pub rel_xform_bits: [u32; 6],
}

/// Exact bit-level key for a resolved device-pixel [`CssFilterSpec`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CachedCssFilterSpecKey {
    pub blur_px_bits: u32,
    pub min_decimation_k: u32,
    pub color_matrix_bits: [u32; 20],
    pub drop_shadow: Option<[u32; 4]>,
}

impl CachedCssFilterSpecKey {
    pub(crate) fn from_spec(spec: &CssFilterSpec) -> Self {
        let cm = &spec.color_matrix;
        let color_matrix_bits = [
            norm_f32_bits(cm.r[0]),
            norm_f32_bits(cm.r[1]),
            norm_f32_bits(cm.r[2]),
            norm_f32_bits(cm.r[3]),
            norm_f32_bits(cm.g[0]),
            norm_f32_bits(cm.g[1]),
            norm_f32_bits(cm.g[2]),
            norm_f32_bits(cm.g[3]),
            norm_f32_bits(cm.b[0]),
            norm_f32_bits(cm.b[1]),
            norm_f32_bits(cm.b[2]),
            norm_f32_bits(cm.b[3]),
            norm_f32_bits(cm.a[0]),
            norm_f32_bits(cm.a[1]),
            norm_f32_bits(cm.a[2]),
            norm_f32_bits(cm.a[3]),
            norm_f32_bits(cm.offset[0]),
            norm_f32_bits(cm.offset[1]),
            norm_f32_bits(cm.offset[2]),
            norm_f32_bits(cm.offset[3]),
        ];
        let drop_shadow = spec.drop_shadow.filter(|s| s.is_active()).map(|s| {
            [
                norm_f32_bits(s.offset_x_px),
                norm_f32_bits(s.offset_y_px),
                norm_f32_bits(s.blur_px),
                s.color,
            ]
        });
        Self {
            blur_px_bits: norm_f32_bits(spec.blur_px),
            min_decimation_k: spec.min_decimation_k,
            color_matrix_bits,
            drop_shadow,
        }
    }
}

/// Complete invalidation key capturing every local-space visual input that
/// affects the ORE-filtered output of a pure static leaf `<image filter="...">`.
#[derive(Clone)]
pub(crate) struct StaticLeafImageFilterKey {
    pub ore_context: WeakOreContextHandle,
    pub asset_id: u32,
    pub asset_revision: u64,
    pub image_identity: usize,
    pub image_dims: (u32, u32),
    pub image_weak: Weak<dyn RenderImage>,
    pub img_local_xform_bits: [u32; 6],
    pub sampler: ImageSampler,
    pub blend_mode: BlendMode,
    pub img_capture_opacity_bits: u32,
    pub capture_bounds_bits: [u32; 4],
    pub exact_px: (u32, u32),
    pub clip_boxes: [Option<CachedClipBoxKey>; 2],
    pub filter_spec: CachedCssFilterSpecKey,
}

impl StaticLeafImageFilterKey {
    pub(crate) fn matches(
        &self,
        ore: &OreContextHandle,
        current_image: &Rc<dyn RenderImage>,
        other: &Self,
    ) -> bool {
        weak_ore_matches(&self.ore_context, ore)
            && self
                .image_weak
                .upgrade()
                .is_some_and(|prev| Rc::ptr_eq(&prev, current_image))
            && self.asset_id == other.asset_id
            && self.asset_revision == other.asset_revision
            && self.image_identity == other.image_identity
            && self.image_dims == other.image_dims
            && self.img_local_xform_bits == other.img_local_xform_bits
            && self.sampler == other.sampler
            && self.blend_mode == other.blend_mode
            && self.img_capture_opacity_bits == other.img_capture_opacity_bits
            && self.capture_bounds_bits == other.capture_bounds_bits
            && self.exact_px == other.exact_px
            && self.clip_boxes == other.clip_boxes
            && self.filter_spec == other.filter_spec
    }
}

/// Complete invalidation key capturing every local-space visual input that
/// affects the ORE-filtered output of a pure static leaf `<box filter="...">`
/// (solid fills and solid/dashed/dotted borders with no child draw ops).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CachedBoxPaintLayerKey {
    pub color: ColorInt,
    pub blend_mode: BlendMode,
    pub fill_rule: u8,
    pub is_border: bool,
    pub border_sides: u8,
    pub border_style: u8,
}

/// Complete invalidation key capturing every local-space visual input that
/// affects the ORE-filtered output of a pure static leaf `<box filter="...">`.
#[derive(Clone)]
pub(crate) struct StaticLeafBoxFilterKey {
    pub ore_context: WeakOreContextHandle,
    pub rect_bits: [u32; 2],
    pub border_bits: [u32; 4],
    pub radii_bits: [u32; 8],
    pub box_capture_opacity_bits: u32,
    pub paints: Vec<CachedBoxPaintLayerKey>,
    pub capture_bounds_bits: [u32; 4],
    pub exact_px: (u32, u32),
    pub filter_spec: CachedCssFilterSpecKey,
}

impl StaticLeafBoxFilterKey {
    pub(crate) fn matches(&self, ore: &OreContextHandle, other: &Self) -> bool {
        weak_ore_matches(&self.ore_context, ore)
            && self.rect_bits == other.rect_bits
            && self.border_bits == other.border_bits
            && self.radii_bits == other.radii_bits
            && self.box_capture_opacity_bits == other.box_capture_opacity_bits
            && self.paints == other.paints
            && self.capture_bounds_bits == other.capture_bounds_bits
            && self.exact_px == other.exact_px
            && self.filter_spec == other.filter_spec
    }
}

enum StaticFilterCacheKey {
    LeafImage(StaticLeafImageFilterKey),
    LeafBox(StaticLeafBoxFilterKey),
}

struct CachedLeafImageFilter {
    key: StaticFilterCacheKey,
    active_width: u32,
    active_height: u32,
    hit_streak: u16,
    commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

/// Schema type key for `BoxFilter`.
pub const TYPE_BOX_FILTER: u16 = 61006;

/// Element `filter:` property keys (`61120..=61131`).
pub const PROP_FILTER_BLUR: u16 = 61120;
pub const PROP_FILTER_BRIGHTNESS: u16 = 61121;
pub const PROP_FILTER_CONTRAST: u16 = 61122;
pub const PROP_FILTER_SATURATE: u16 = 61123;
pub const PROP_FILTER_GRAYSCALE: u16 = 61124;
pub const PROP_FILTER_HUE_ROTATE: u16 = 61125;
pub const PROP_FILTER_SEPIA: u16 = 61126;
pub const PROP_FILTER_INVERT: u16 = 61127;
pub const PROP_FILTER_DROP_SHADOW_OFFSET_X: u16 = 61128;
pub const PROP_FILTER_DROP_SHADOW_OFFSET_Y: u16 = 61129;
pub const PROP_FILTER_DROP_SHADOW_BLUR: u16 = 61130;
pub const PROP_FILTER_DROP_SHADOW_COLOR: u16 = 61131;

/// `backdrop-filter:` property keys (`61132..=61135`).
pub const PROP_BACKDROP_BLUR: u16 = 61132;
pub const PROP_BACKDROP_BRIGHTNESS: u16 = 61133;
pub const PROP_BACKDROP_CONTRAST: u16 = 61134;
pub const PROP_BACKDROP_SATURATE: u16 = 61135;

/// Per-node CSS `BoxFilter` record.
pub struct BoxFilterEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_node: NodeIdx,
    // Element `filter:` fields
    pub filter_blur: f32,
    pub filter_brightness: f32,
    pub filter_contrast: f32,
    pub filter_saturate: f32,
    pub filter_grayscale: f32,
    pub filter_hue_rotate: f32,
    pub filter_sepia: f32,
    pub filter_invert: f32,
    pub drop_shadow_offset_x: f32,
    pub drop_shadow_offset_y: f32,
    pub drop_shadow_blur: f32,
    pub drop_shadow_color: ColorInt,
    // `backdrop-filter:` fields
    pub backdrop_blur: f32,
    pub backdrop_brightness: f32,
    pub backdrop_contrast: f32,
    pub backdrop_saturate: f32,
    // Retained GPU output & scratch targets
    pub element_surface: FilterSurfaceState,
    pub backdrop_surface: FilterSurfaceState,
    static_image_cache: Option<CachedLeafImageFilter>,
    /// Deferred frame completion token for the most recent ORE pass that
    /// retained a surface target on `element_surface` / `backdrop_surface`
    /// (`retained_bytes() > 0`), tracked independently of `static_image_cache`
    /// so uncommitted GPU views/outputs are never reused after an abandoned
    /// frame even if filter params or DPR change. Transient pooled outputs
    /// (`retained_bytes() == 0`) clear this field to `None`.
    element_surface_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    backdrop_surface_commit_token: Option<Arc<DeferredFrameCommitToken>>,
    /// Independent LRU & idle-TTL tracking for `element_surface` so surfaces
    /// invalidated without an immediate redraw remain eligible for eviction.
    element_surface_last_used_frame: u64,
    element_surface_last_used_seq: u64,
    element_surface_stale: bool,
    accounted_element_bytes: u64,
    accounted_backdrop_bytes: u64,
    accounted_cached: bool,
    accounted_stale_element: bool,
    accounted_has_element_surface: bool,
}

impl BoxFilterEntry {
    fn new(node: NodeIdx, owner_node: NodeIdx) -> Self {
        Self {
            alive: true,
            node,
            owner_node,
            filter_blur: 0.0,
            filter_brightness: 1.0,
            filter_contrast: 1.0,
            filter_saturate: 1.0,
            filter_grayscale: 0.0,
            filter_hue_rotate: 0.0,
            filter_sepia: 0.0,
            filter_invert: 0.0,
            drop_shadow_offset_x: 0.0,
            drop_shadow_offset_y: 0.0,
            drop_shadow_blur: 0.0,
            drop_shadow_color: 0,
            backdrop_blur: 0.0,
            backdrop_brightness: 1.0,
            backdrop_contrast: 1.0,
            backdrop_saturate: 1.0,
            element_surface: FilterSurfaceState::default(),
            backdrop_surface: FilterSurfaceState::default(),
            static_image_cache: None,
            element_surface_commit_token: None,
            backdrop_surface_commit_token: None,
            element_surface_last_used_frame: 0,
            element_surface_last_used_seq: 0,
            element_surface_stale: false,
            accounted_element_bytes: 0,
            accounted_backdrop_bytes: 0,
            accounted_cached: false,
            accounted_stale_element: false,
            accounted_has_element_surface: false,
        }
    }

    /// Composes all active element color-matrix operations into one `5x4` matrix.
    pub fn element_color_matrix(&self) -> ColorMatrix5x4 {
        let mut m = ColorMatrix5x4::IDENTITY;
        if (self.filter_brightness - 1.0).abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::brightness(self.filter_brightness));
        }
        if (self.filter_contrast - 1.0).abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::contrast(self.filter_contrast));
        }
        if (self.filter_saturate - 1.0).abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::saturate(self.filter_saturate));
        }
        if self.filter_grayscale.abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::grayscale(self.filter_grayscale));
        }
        if self.filter_hue_rotate.abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::hue_rotate(self.filter_hue_rotate));
        }
        if self.filter_sepia.abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::sepia(self.filter_sepia));
        }
        if self.filter_invert.abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::invert(self.filter_invert));
        }
        m
    }

    /// Composes active `backdrop-filter:` color adjustments into one `5x4` matrix.
    pub fn backdrop_color_matrix(&self) -> ColorMatrix5x4 {
        let mut m = ColorMatrix5x4::IDENTITY;
        if (self.backdrop_brightness - 1.0).abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::brightness(self.backdrop_brightness));
        }
        if (self.backdrop_contrast - 1.0).abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::contrast(self.backdrop_contrast));
        }
        if (self.backdrop_saturate - 1.0).abs() > 1e-4 {
            m = ColorMatrix5x4::then(m, ColorMatrix5x4::saturate(self.backdrop_saturate));
        }
        m
    }

    /// Returns `true` when any element `filter:` property produces a visible effect.
    pub fn has_active_element_filter(&self) -> bool {
        let blur = clamp_blur_pt(self.filter_blur);
        let has_shadow = ((self.drop_shadow_color >> 24) & 0xFF) != 0;
        blur > 0.01 || has_shadow || !self.element_color_matrix().is_identity()
    }

    /// Returns `true` when any `backdrop-filter:` property produces a visible effect.
    pub fn has_active_backdrop_filter(&self) -> bool {
        let blur = clamp_blur_pt(self.backdrop_blur);
        blur > 0.01 || !self.backdrop_color_matrix().is_identity()
    }

    /// Builds the device-pixel [`CssFilterSpec`] for this entry, applying per-axis
    /// capture scales `(scale_x, scale_y)` and an optional `LiveFlight` `filterBlur` override.
    pub fn build_element_spec(
        &self,
        scale_x: f32,
        scale_y: f32,
        flight_blur_override: Option<f32>,
    ) -> Option<CssFilterSpec> {
        let sx = if scale_x.is_finite() && scale_x > 0.0 {
            scale_x.max(0.01)
        } else {
            1.0
        };
        let sy = if scale_y.is_finite() && scale_y > 0.0 {
            scale_y.max(0.01)
        } else {
            sx
        };
        let blur_scale = (sx + sy) * 0.5;
        let blur_pt = clamp_blur_pt(flight_blur_override.unwrap_or(self.filter_blur));
        let drop_shadow = if ((self.drop_shadow_color >> 24) & 0xFF) != 0 {
            let ds_blur_pt = clamp_blur_pt(self.drop_shadow_blur);
            Some(DropShadowSpec {
                offset_x_px: finite_or_zero(self.drop_shadow_offset_x) * sx,
                offset_y_px: finite_or_zero(self.drop_shadow_offset_y) * sy,
                blur_px: ds_blur_pt * blur_scale,
                color: self.drop_shadow_color,
            })
        } else {
            None
        };
        let spec = CssFilterSpec {
            blur_px: blur_pt * blur_scale,
            color_matrix: self.element_color_matrix(),
            drop_shadow,
            min_decimation_k: 0,
        };
        spec.is_active().then_some(spec)
    }

    /// Computes conservative `(left, top, right, bottom)` halo padding in CSS points
    /// so blur and drop-shadow outsets are never clipped by the offscreen capture box.
    pub fn element_halo_outset_pt(
        &self,
        flight_blur_override: Option<f32>,
    ) -> (f32, f32, f32, f32) {
        let blur_pt = clamp_blur_pt(flight_blur_override.unwrap_or(self.filter_blur));
        let blur_pad = (blur_pt * 3.0).ceil();
        let (mut l, mut t, mut r, mut b) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
        if ((self.drop_shadow_color >> 24) & 0xFF) != 0 {
            let dx = finite_or_zero(self.drop_shadow_offset_x);
            let dy = finite_or_zero(self.drop_shadow_offset_y);
            let ds_pad = (clamp_blur_pt(self.drop_shadow_blur) * 3.0).ceil();
            // Reserve `ds_pad` on all four sides because the shadow pass blurs
            // the unshifted alpha mask before translating by `(dx, dy)`.
            l = l.max(ds_pad).max((-dx + ds_pad).max(0.0));
            r = r.max(ds_pad).max((dx + ds_pad).max(0.0));
            t = t.max(ds_pad).max((-dy + ds_pad).max(0.0));
            b = b.max(ds_pad).max((dy + ds_pad).max(0.0));
        }
        (l + blur_pad, t + blur_pad, r + blur_pad, b + blur_pad)
    }

    /// Builds the device-pixel [`BackdropFilterSpec`] for this entry.
    pub fn build_backdrop_spec(
        &self,
        capture_scale: f32,
        roi_uv: [f32; 4],
        min_decimation_k: u32,
        flight_blur_override: Option<f32>,
    ) -> Option<BackdropFilterSpec> {
        let scale = if capture_scale.is_finite() {
            capture_scale.max(0.01)
        } else {
            1.0
        };
        let blur_pt = clamp_blur_pt(flight_blur_override.unwrap_or(self.backdrop_blur));
        let spec = BackdropFilterSpec {
            blur_px: blur_pt * scale,
            color_matrix: self.backdrop_color_matrix(),
            roi_uv,
            min_decimation_k,
        };
        spec.is_active().then_some(spec)
    }
}

/// Flat table of all `BoxFilter` (61006) records and the shared ORE [`FilterGpuCache`].
pub struct FilterTable {
    entries: Vec<BoxFilterEntry>,
    free_ids: Vec<FilterId>,
    owner_to_filter: CompactU64U32Map<NodeIdx, FilterId>,
    gpu_cache: FilterGpuCache,
    pixel_ratio: f32,
    reduce_transparency: bool,
    frame_counter: u64,
    cache_use_seq: u64,
    max_cache_bytes: u64,
    total_retained_bytes: u64,
    cached_static_image_count: usize,
    cached_static_image_bytes: u64,
    stale_element_surface_count: usize,
    element_surface_count: usize,
    /// Deferred frame completion token for the frame that recorded `gpu_cache`'s
    /// pipeline/layout/sampler creation commands. If that cold frame is
    /// abandoned or fails ORE replay, clearing `gpu_cache` on the next frame
    /// ensures self-contained pipeline recreation.
    pipelines_commit_token: Option<Arc<DeferredFrameCommitToken>>,
}

impl Default for FilterTable {
    fn default() -> Self {
        Self::new()
    }
}

impl FilterTable {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            free_ids: Vec::new(),
            owner_to_filter: CompactU64U32Map::new(),
            gpu_cache: FilterGpuCache::new(),
            pixel_ratio: 1.0,
            reduce_transparency: false,
            frame_counter: 0,
            cache_use_seq: 0,
            max_cache_bytes: MAX_STATIC_IMAGE_FILTER_CACHE_BYTES,
            total_retained_bytes: 0,
            cached_static_image_count: 0,
            cached_static_image_bytes: 0,
            stale_element_surface_count: 0,
            element_surface_count: 0,
            pipelines_commit_token: None,
        }
    }

    /// Prewarms the built-in 4-pass `css_filter.rstb` shader library and PSOs
    /// asynchronously off-thread once per `(OreContext, TextureFormat)` on
    /// backends that support background prewarming (e.g. Apple Metal),
    /// eliminating the warm 4 PSO / 1 Lib compile stall when the first CSS
    /// blur/filter or route-2 filter activates.
    pub fn prewarm_pipelines(&mut self, factory: &mut dyn Factory) {
        let _ = self.gpu_cache.prewarm_pipelines(factory);
    }

    /// Reconciles deferred `FilterGpuCache` pipelines against `current_token`:
    /// if the cold deferred frame that recorded pipeline/layout/sampler creation
    /// commands was abandoned or failed replay (token is from an earlier frame
    /// and still `false`), clears `gpu_cache` and retained surfaces so the retry
    /// emits self-contained ORE creation commands.
    fn reconcile_deferred_pipelines(
        &mut self,
        current_token: Option<&Arc<DeferredFrameCommitToken>>,
        factory: &mut dyn Factory,
    ) {
        let abandoned = self.pipelines_commit_token.as_ref().is_some_and(|prev| {
            let same_frame = current_token.is_some_and(|cur| Arc::ptr_eq(prev, cur));
            !same_frame && !prev.is_committed()
        });
        if abandoned {
            self.clear_gpu_cache();
            if let Some(ore) = factory.ore() {
                ore.borrow().clearInternedBindGroupLayouts();
            }
        }
    }

    #[inline]
    fn sync_entry_accounting(&mut self, idx: usize) {
        let Some(entry) = self.entries.get_mut(idx) else {
            return;
        };
        let new_eb = if entry.alive {
            entry.element_surface.retained_bytes()
        } else {
            0
        };
        let new_bb = if entry.alive {
            entry.backdrop_surface.retained_bytes()
        } else {
            0
        };
        if new_eb == 0 {
            entry.element_surface_stale = false;
        }
        let new_cached = entry.alive && entry.static_image_cache.is_some();
        let new_stale = entry.alive && !new_cached && entry.element_surface_stale && new_eb > 0;
        let new_has_elem = entry.alive && new_eb > 0;

        let old_total = entry
            .accounted_element_bytes
            .saturating_add(entry.accounted_backdrop_bytes);
        let new_total = new_eb.saturating_add(new_bb);
        self.total_retained_bytes = self
            .total_retained_bytes
            .saturating_sub(old_total)
            .saturating_add(new_total);

        if entry.accounted_cached {
            self.cached_static_image_count = self.cached_static_image_count.saturating_sub(1);
            self.cached_static_image_bytes = self
                .cached_static_image_bytes
                .saturating_sub(entry.accounted_element_bytes);
        }
        if new_cached {
            self.cached_static_image_count = self.cached_static_image_count.saturating_add(1);
            self.cached_static_image_bytes = self.cached_static_image_bytes.saturating_add(new_eb);
        }
        if entry.accounted_stale_element {
            self.stale_element_surface_count = self.stale_element_surface_count.saturating_sub(1);
        }
        if new_stale {
            self.stale_element_surface_count = self.stale_element_surface_count.saturating_add(1);
        }
        if entry.accounted_has_element_surface {
            self.element_surface_count = self.element_surface_count.saturating_sub(1);
        }
        if new_has_elem {
            self.element_surface_count = self.element_surface_count.saturating_add(1);
        }

        entry.accounted_element_bytes = new_eb;
        entry.accounted_backdrop_bytes = new_bb;
        entry.accounted_cached = new_cached;
        entry.accounted_stale_element = new_stale;
        entry.accounted_has_element_surface = new_has_elem;
    }

    #[inline]
    fn clear_element_surface_at(&mut self, idx: usize) {
        self.clear_element_surface_at_with_pool(idx, None);
    }

    #[inline]
    fn clear_element_surface_at_with_pool<'p>(
        &mut self,
        idx: usize,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) {
        if let Some(entry) = self.entries.get_mut(idx) {
            entry.static_image_cache = None;
            if let Some(p) = pool {
                entry.element_surface.clear_into_pool(p);
            } else {
                entry.element_surface.clear();
            }
            entry.element_surface_commit_token = None;
            entry.element_surface_stale = false;
        }
        self.sync_entry_accounting(idx);
    }

    #[inline]
    fn invalidate_static_cache_and_mark_stale_at(&mut self, idx: usize) {
        self.invalidate_static_cache_and_mark_stale_at_with_pool(idx, None);
    }

    #[inline]
    fn invalidate_static_cache_and_mark_stale_at_with_pool<'p>(
        &mut self,
        idx: usize,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) {
        let uncommitted = self.entries.get(idx).is_some_and(|entry| {
            entry.alive
                && entry
                    .element_surface_commit_token
                    .as_ref()
                    .is_some_and(|tok| !tok.is_committed())
        });
        if uncommitted {
            self.clear_element_surface_at_with_pool(idx, pool);
            return;
        }
        if let Some(entry) = self.entries.get_mut(idx)
            && entry.alive
        {
            let had_cache = entry.static_image_cache.take().is_some();
            if (had_cache || entry.element_surface_stale)
                && entry.element_surface.retained_bytes() > 0
            {
                entry.element_surface_stale = true;
            }
        }
        self.sync_entry_accounting(idx);
    }

    /// Sweeps dead-canvas BindGroup and wrapped-view caches registered on the
    /// active ORE context only if a pooled canvas was evicted since the last
    /// sweep (O(1) no-op on steady-state frames and across sibling scenes).
    pub fn sweep_dead_canvas_caches_if_evicted(&self) {
        self.gpu_cache.sweep_dead_canvas_caches_if_evicted();
    }

    /// Advances the filter cache frame clock and evicts retained element filter
    /// surfaces (cached or stale/idle) unused for at least
    /// [`STATIC_IMAGE_FILTER_IDLE_EVICT_FRAMES`].
    pub fn begin_frame(&mut self) {
        self.begin_frame_with_pool(None);
    }

    /// Advances the filter cache and shared scratch pool frame clock, recycling
    /// idle-evicted retained outputs into `pool` when provided.
    pub fn begin_frame_with_pool<'p>(&mut self, mut pool: Option<&mut (dyn RenderCanvasPool + 'p)>) {
        self.frame_counter = self.frame_counter.saturating_add(1);
        self.gpu_cache.begin_frame();
        self.gpu_cache.sweep_dead_canvas_caches_if_evicted();
        if self.element_surface_count == 0 {
            return;
        }
        let now = self.frame_counter;
        for idx in 0..self.entries.len() {
            let should_evict = self.entries.get(idx).is_some_and(|entry| {
                entry.alive
                    && entry.accounted_has_element_surface
                    && now.saturating_sub(entry.element_surface_last_used_frame)
                        >= STATIC_IMAGE_FILTER_IDLE_EVICT_FRAMES
            });
            if should_evict {
                self.clear_element_surface_at_with_pool(idx, pool.as_deref_mut());
            }
        }
    }

    /// Releases shared intermediate blur/drop-shadow scratch textures held by
    /// `FilterGpuCache`.
    pub fn release_scratch(&mut self) {
        self.gpu_cache.release_scratch();
    }

    /// Configures the aggregate GPU byte cap enforced across cached static
    /// leaf-image filter outputs (defaults to [`MAX_STATIC_IMAGE_FILTER_CACHE_BYTES`]),
    /// immediately evicting stale and LRU entries if the new cap is lower.
    pub fn set_max_cache_bytes(&mut self, max_bytes: u64) {
        self.max_cache_bytes = max_bytes;
        self.enforce_cache_budget(None, None);
    }

    #[inline]
    pub fn max_cache_bytes(&self) -> u64 {
        self.max_cache_bytes
    }

    /// Number of currently cached static leaf-image filter entries.
    #[inline]
    pub fn cached_static_image_count(&self) -> usize {
        self.cached_static_image_count
    }

    /// Total GPU backing bytes currently retained by cached static leaf-image
    /// filter entries.
    #[inline]
    pub fn cached_static_image_bytes(&self) -> u64 {
        self.cached_static_image_bytes
    }

    /// Total GPU backing bytes currently retained across all alive `BoxFilter`
    /// element and backdrop surfaces plus the shared intermediate scratch pool.
    #[inline]
    pub fn total_retained_gpu_bytes(&self) -> u64 {
        self.total_retained_bytes
            .saturating_add(self.gpu_cache.scratch_retained_bytes())
    }

    /// Drops the static leaf-image cache metadata for `id`, marking any
    /// retained `element_surface` stale so it remains eligible for idle and
    /// budget eviction if the node stops running element filter passes.
    pub fn invalidate_static_image_cache(&mut self, id: FilterId) {
        self.invalidate_static_cache_and_mark_stale_at(id.as_usize());
    }

    /// Immediately invalidates and frees GPU textures for every cached static
    /// leaf-image filter referencing `asset_id` (called on image swap/unload).
    pub fn invalidate_asset(&mut self, asset_id: u32) {
        if self.cached_static_image_count == 0 {
            return;
        }
        for idx in 0..self.entries.len() {
            let matches = self.entries.get(idx).is_some_and(|entry| {
                entry.alive
                    && entry.static_image_cache.as_ref().is_some_and(|c| {
                        matches!(&c.key, StaticFilterCacheKey::LeafImage(k) if k.asset_id == asset_id)
                    })
            });
            if matches {
                self.clear_element_surface_at(idx);
            }
        }
    }

    /// Looks up a previously rendered static leaf-image filter output for `id`.
    /// Returns `Some(FilterPassOutput)` on exact cache hit (ensuring canvas
    /// backing and advancing LRU/scratch-release state), or `None` on miss,
    /// uncommitted deferred frame, or when a post-resize oversized backing has
    /// settled and should shrink once.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn try_hit_static_image_filter<'p>(
        &mut self,
        id: FilterId,
        ore: &OreContextHandle,
        current_image: &Rc<dyn RenderImage>,
        candidate: &StaticLeafImageFilterKey,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> Option<FilterPassOutput> {
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        self.reconcile_deferred_pipelines(current_token.as_ref(), factory);
        let idx = id.as_usize();
        let uncommitted = self.entries.get(idx).is_some_and(|entry| {
            entry.alive
                && (entry
                    .element_surface_commit_token
                    .as_ref()
                    .is_some_and(|tok| !tok.is_committed())
                    || entry.static_image_cache.as_ref().is_some_and(|cached| {
                        cached
                            .commit_token
                            .as_ref()
                            .is_some_and(|tok| !tok.is_committed())
                    }))
        });
        if uncommitted {
            self.clear_element_surface_at_with_pool(idx, pool);
            return None;
        }
        let (active_width, active_height, hit_streak) = {
            let entry = self.entries.get_mut(idx).filter(|e| e.alive)?;
            let cached = entry.static_image_cache.as_mut()?;
            let key_matches = match &cached.key {
                StaticFilterCacheKey::LeafImage(k) => k.matches(ore, current_image, candidate),
                StaticFilterCacheKey::LeafBox(_) => false,
            };
            if !key_matches
                || !entry.element_surface.matches_ore_context(ore)
                || cached.active_width != candidate.exact_px.0
                || cached.active_height != candidate.exact_px.1
                || entry.element_surface.output_active_dimensions()
                    != Some((cached.active_width, cached.active_height))
            {
                return None;
            }
            cached.hit_streak = cached.hit_streak.saturating_add(1);
            (cached.active_width, cached.active_height, cached.hit_streak)
        };
        let should_shrink = self
            .entries
            .get(idx)
            .is_some_and(|e| e.element_surface.should_shrink_settled_output(hit_streak));
        if should_shrink {
            self.clear_element_surface_at_with_pool(idx, pool);
            return None;
        }
        let canvas = {
            let entry = self.entries.get_mut(idx).filter(|e| e.alive)?;
            if hit_streak >= STATIC_IMAGE_SCRATCH_RELEASE_HITS {
                entry.element_surface.release_scratch();
            }
            entry
                .element_surface
                .record_deferred_use(current_token.as_ref());
            let canvas = entry.element_surface.output_canvas()?.clone();
            self.cache_use_seq = self.cache_use_seq.saturating_add(1);
            entry.element_surface_last_used_frame = self.frame_counter;
            entry.element_surface_last_used_seq = self.cache_use_seq;
            entry.element_surface_stale = false;
            canvas
        };
        self.sync_entry_accounting(idx);
        factory.ensure_canvas_backing(&canvas);
        Some(FilterPassOutput {
            canvas,
            active_width,
            active_height,
        })
    }

    /// Associates a freshly rendered static leaf-image filter output in
    /// `entry.element_surface` with `key` and enforces `self.max_cache_bytes`
    /// via LRU eviction.
    pub(crate) fn store_static_image_filter<'p>(
        &mut self,
        id: FilterId,
        key: StaticLeafImageFilterKey,
        active_width: u32,
        active_height: u32,
        commit_token: Option<Arc<DeferredFrameCommitToken>>,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) {
        let idx = id.as_usize();
        {
            let Some(entry) = self.entries.get_mut(idx).filter(|e| e.alive) else {
                return;
            };
            if entry.element_surface.output_canvas().is_none()
                || entry.element_surface.output_active_dimensions()
                    != Some((active_width, active_height))
            {
                entry.static_image_cache = None;
                self.sync_entry_accounting(idx);
                return;
            }
            self.cache_use_seq = self.cache_use_seq.saturating_add(1);
            entry.element_surface_last_used_frame = self.frame_counter;
            entry.element_surface_last_used_seq = self.cache_use_seq;
            entry.element_surface_stale = false;
            entry.static_image_cache = Some(CachedLeafImageFilter {
                key: StaticFilterCacheKey::LeafImage(key),
                active_width,
                active_height,
                hit_streak: 0,
                commit_token,
            });
        }
        self.sync_entry_accounting(idx);
        self.enforce_cache_budget(Some(id), pool);
    }

    /// Attempts to reuse a cached ORE element-filter output for a pure static
    /// leaf `<box filter="...">` whose local geometry, paints, and filter spec
    /// are unchanged since its previous committed render.
    pub(crate) fn try_hit_static_box_filter<'p>(
        &mut self,
        id: FilterId,
        ore: &OreContextHandle,
        candidate: &StaticLeafBoxFilterKey,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> Option<FilterPassOutput> {
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        self.reconcile_deferred_pipelines(current_token.as_ref(), factory);
        let idx = id.as_usize();
        let uncommitted = self.entries.get(idx).is_some_and(|entry| {
            entry.alive
                && (entry
                    .element_surface_commit_token
                    .as_ref()
                    .is_some_and(|tok| !tok.is_committed())
                    || entry.static_image_cache.as_ref().is_some_and(|cached| {
                        cached
                            .commit_token
                            .as_ref()
                            .is_some_and(|tok| !tok.is_committed())
                    }))
        });
        if uncommitted {
            self.clear_element_surface_at_with_pool(idx, pool);
            return None;
        }
        let (active_width, active_height, hit_streak) = {
            let entry = self.entries.get_mut(idx).filter(|e| e.alive)?;
            let cached = entry.static_image_cache.as_mut()?;
            let key_matches = match &cached.key {
                StaticFilterCacheKey::LeafBox(k) => k.matches(ore, candidate),
                StaticFilterCacheKey::LeafImage(_) => false,
            };
            if !key_matches
                || !entry.element_surface.matches_ore_context(ore)
                || cached.active_width != candidate.exact_px.0
                || cached.active_height != candidate.exact_px.1
                || entry.element_surface.output_active_dimensions()
                    != Some((cached.active_width, cached.active_height))
            {
                return None;
            }
            cached.hit_streak = cached.hit_streak.saturating_add(1);
            (cached.active_width, cached.active_height, cached.hit_streak)
        };
        let should_shrink = self
            .entries
            .get(idx)
            .is_some_and(|e| e.element_surface.should_shrink_settled_output(hit_streak));
        if should_shrink {
            self.clear_element_surface_at_with_pool(idx, pool);
            return None;
        }
        let canvas = {
            let entry = self.entries.get_mut(idx).filter(|e| e.alive)?;
            if hit_streak >= STATIC_IMAGE_SCRATCH_RELEASE_HITS {
                entry.element_surface.release_scratch();
            }
            entry
                .element_surface
                .record_deferred_use(current_token.as_ref());
            let canvas = entry.element_surface.output_canvas()?.clone();
            self.cache_use_seq = self.cache_use_seq.saturating_add(1);
            entry.element_surface_last_used_frame = self.frame_counter;
            entry.element_surface_last_used_seq = self.cache_use_seq;
            entry.element_surface_stale = false;
            canvas
        };
        self.sync_entry_accounting(idx);
        factory.ensure_canvas_backing(&canvas);
        Some(FilterPassOutput {
            canvas,
            active_width,
            active_height,
        })
    }

    /// Records the retained ORE output of a pure static leaf `<box filter="...">`
    /// in the unified static element-filter cache and enforces the byte budget.
    pub(crate) fn store_static_box_filter<'p>(
        &mut self,
        id: FilterId,
        key: StaticLeafBoxFilterKey,
        active_width: u32,
        active_height: u32,
        commit_token: Option<Arc<DeferredFrameCommitToken>>,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) {
        let idx = id.as_usize();
        {
            let Some(entry) = self.entries.get_mut(idx).filter(|e| e.alive) else {
                return;
            };
            if entry.element_surface.output_canvas().is_none()
                || entry.element_surface.output_active_dimensions()
                    != Some((active_width, active_height))
            {
                entry.static_image_cache = None;
                self.sync_entry_accounting(idx);
                return;
            }
            self.cache_use_seq = self.cache_use_seq.saturating_add(1);
            entry.element_surface_last_used_frame = self.frame_counter;
            entry.element_surface_last_used_seq = self.cache_use_seq;
            entry.element_surface_stale = false;
            entry.static_image_cache = Some(CachedLeafImageFilter {
                key: StaticFilterCacheKey::LeafBox(key),
                active_width,
                active_height,
                hit_streak: 0,
                commit_token,
            });
        }
        self.sync_entry_accounting(idx);
        self.enforce_cache_budget(Some(id), pool);
    }

    #[inline]
    fn within_cache_budget(&self) -> bool {
        self.total_retained_gpu_bytes() <= self.max_cache_bytes
            && self.cached_static_image_bytes <= self.max_cache_bytes
    }

    fn enforce_cache_budget<'p>(
        &mut self,
        protected: Option<FilterId>,
        mut pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) {
        // O(1) fast path: skip scanning when within budget or nothing evictable exists.
        if self.within_cache_budget()
            || (self.cached_static_image_count == 0
                && self.stale_element_surface_count == 0
                && !self.gpu_cache.has_scratch())
        {
            return;
        }

        // Single O(N) collection + O(K log K) sort:
        // 1. Evict stale invalidated surfaces first.
        // 2. Release shared intermediate blur/shadow scratch before evicting any
        //    live cached static output.
        // 3. Evict prior-frame cached outputs in LRU order (recycling canvases
        //    into `pool`).
        // 4. Never evict another current-frame cached output to admit
        //    `protected`; instead decline caching `protected`.
        let now = self.frame_counter;
        let mut stale_victims: Vec<(usize, u64, u64)> = Vec::new();
        let mut prior_cached_victims: Vec<(usize, u64, u64)> = Vec::new();
        let mut current_cached_victims: Vec<(usize, u64, u64)> = Vec::new();
        for (idx, entry) in self.entries.iter().enumerate() {
            if !entry.alive || protected.is_some_and(|p| p.as_usize() == idx) {
                continue;
            }
            if entry.accounted_stale_element {
                stale_victims.push((
                    idx,
                    entry.element_surface_last_used_frame,
                    entry.element_surface_last_used_seq,
                ));
            } else if entry.accounted_cached {
                let rec = (
                    idx,
                    entry.element_surface_last_used_frame,
                    entry.element_surface_last_used_seq,
                );
                if entry.element_surface_last_used_frame < now {
                    prior_cached_victims.push(rec);
                } else {
                    current_cached_victims.push(rec);
                }
            }
        }

        stale_victims.sort_unstable_by_key(|&(_, f, seq)| (f, seq));
        for (idx, _, _) in stale_victims {
            self.clear_element_surface_at_with_pool(idx, pool.as_deref_mut());
            if self.within_cache_budget() {
                return;
            }
        }

        if self.gpu_cache.has_scratch() {
            self.gpu_cache.release_scratch();
            if self.within_cache_budget() {
                return;
            }
        }

        prior_cached_victims.sort_unstable_by_key(|&(_, f, seq)| (f, seq));
        current_cached_victims.sort_unstable_by_key(|&(_, f, seq)| (f, seq));

        for (idx, _, _) in prior_cached_victims {
            self.clear_element_surface_at_with_pool(idx, pool.as_deref_mut());
            if self.within_cache_budget() {
                return;
            }
        }

        if let Some(pid) = protected {
            let idx = pid.as_usize();
            let evictable = self
                .entries
                .get(idx)
                .is_some_and(|e| e.alive && (e.accounted_cached || e.accounted_stale_element));
            if evictable {
                self.clear_element_surface_at_with_pool(idx, pool.as_deref_mut());
            }
        } else {
            for (idx, _, _) in current_cached_victims {
                self.clear_element_surface_at_with_pool(idx, pool.as_deref_mut());
                if self.within_cache_budget() {
                    return;
                }
            }
        }
    }

    /// Toggles `prefers-reduced-transparency`. When enabled, all `backdrop-filter:`
    /// passes are bypassed (zero `SceneTex` promotion and zero split overhead).
    pub fn set_reduce_transparency(&mut self, on: bool) -> bool {
        if self.reduce_transparency == on {
            return false;
        }
        self.reduce_transparency = on;
        if on {
            for idx in 0..self.entries.len() {
                if let Some(entry) = self.entries.get_mut(idx)
                    && entry.alive
                {
                    entry.backdrop_surface.clear();
                    entry.backdrop_surface_commit_token = None;
                }
                self.sync_entry_accounting(idx);
            }
        }
        true
    }

    #[inline]
    pub fn reduce_transparency(&self) -> bool {
        self.reduce_transparency
    }

    /// Updates the device pixel ratio used to scale filter blur radii and offsets.
    pub fn set_pixel_ratio(&mut self, dpi: f32) -> bool {
        let clamped = if dpi.is_finite() && dpi > 0.0 {
            dpi.clamp(0.5, 8.0)
        } else {
            1.0
        };
        if self.pixel_ratio.to_bits() == clamped.to_bits() {
            return false;
        }
        self.pixel_ratio = clamped;
        if self.cached_static_image_count > 0 {
            for idx in 0..self.entries.len() {
                if self
                    .entries
                    .get(idx)
                    .is_some_and(|e| e.alive && e.accounted_cached)
                {
                    self.invalidate_static_cache_and_mark_stale_at(idx);
                }
            }
        }
        true
    }

    #[inline]
    pub fn pixel_ratio(&self) -> f32 {
        self.pixel_ratio
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.owner_to_filter.is_empty()
    }

    pub fn alloc_filter(&mut self, node: NodeIdx, owner_node: NodeIdx) -> FilterId {
        let entry = BoxFilterEntry::new(node, owner_node);
        let id = if let Some(reused) = self.free_ids.pop() {
            if let Some(slot) = self.entries.get_mut(reused.as_usize()) {
                *slot = entry;
            }
            reused
        } else {
            let id = FilterId(self.entries.len() as u32);
            self.entries.push(entry);
            id
        };
        if owner_node.is_some() {
            self.owner_to_filter.insert(owner_node, id);
        }
        id
    }

    pub fn retire_filter(&mut self, id: FilterId) {
        self.retire_filter_into_pool(id, None);
    }

    pub fn retire_filter_into_pool<'p>(
        &mut self,
        id: FilterId,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) {
        let idx = id.as_usize();
        let owner_node = {
            let Some(entry) = self.entries.get_mut(idx) else {
                return;
            };
            if !entry.alive {
                return;
            }
            entry.alive = false;
            if let Some(p) = pool {
                entry.element_surface.clear_into_pool(p);
                entry.backdrop_surface.clear_into_pool(p);
            } else {
                entry.element_surface.clear();
                entry.backdrop_surface.clear();
            }
            entry.static_image_cache = None;
            entry.element_surface_commit_token = None;
            entry.backdrop_surface_commit_token = None;
            entry.element_surface_stale = false;
            entry.owner_node
        };
        self.sync_entry_accounting(idx);
        if self.owner_to_filter.get(&owner_node) == Some(id) {
            self.owner_to_filter.remove(&owner_node);
        }
        self.free_ids.push(id);
        if self.owner_to_filter.is_empty() {
            self.gpu_cache.release_scratch();
        }
    }

    /// Returns `true` if any alive `BoxFilter` node (and its owner) is currently
    /// awake in `tree`.
    pub fn has_any_awake_filter(&self, tree: &TreeTable) -> bool {
        if self.owner_to_filter.is_empty() {
            return false;
        }
        self.entries.iter().any(|entry| {
            entry.alive
                && tree.node_is_awake_in_tree(entry.node)
                && (entry.owner_node.is_none() || tree.node_is_awake_in_tree(entry.owner_node))
        })
    }

    #[inline]
    pub fn entry(&self, id: FilterId) -> Option<&BoxFilterEntry> {
        self.entries.get(id.as_usize()).filter(|e| e.alive)
    }

    #[inline]
    pub fn owner_filter(&self, owner_node: NodeIdx) -> Option<FilterId> {
        if self.owner_to_filter.is_empty() {
            return None;
        }
        self.owner_to_filter.get(&owner_node)
    }

    /// Returns the awake, non-collapsed `FilterId` for `owner_node` when it has
    /// an active element `filter:` (or when a `LiveFlight` overrides `filterBlur`).
    pub fn active_element_filter_for(
        &self,
        owner_node: NodeIdx,
        tree: &TreeTable,
        flight_blur_override: Option<f32>,
    ) -> Option<FilterId> {
        let id = self.owner_filter(owner_node)?;
        let entry = self.entry(id)?;
        let flags = tree.flags(entry.node);
        if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0)) {
            return None;
        }
        let active = if let Some(fb) = flight_blur_override {
            clamp_blur_pt(fb) > 0.01
                || ((entry.drop_shadow_color >> 24) & 0xFF) != 0
                || !entry.element_color_matrix().is_identity()
        } else {
            entry.has_active_element_filter()
        };
        active.then_some(id)
    }

    /// Returns `true` if `owner_node` has an awake, active element `filter:` or `backdrop-filter:`.
    pub fn owner_has_any_active_filter(&self, owner_node: NodeIdx, tree: &TreeTable) -> bool {
        let Some(id) = self.owner_filter(owner_node) else {
            return false;
        };
        let Some(entry) = self.entry(id) else {
            return false;
        };
        let flags = tree.flags(entry.node);
        if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0)) {
            return false;
        }
        entry.has_active_element_filter() || entry.has_active_backdrop_filter()
    }

    /// Returns the awake, non-collapsed `FilterId` for `owner_node` when it has
    /// an active `backdrop-filter:` (or when a `LiveFlight` overrides `backdropBlur`),
    /// returning `None` immediately when `prefers-reduced-transparency` is enabled.
    pub fn active_backdrop_filter_for(
        &self,
        owner_node: NodeIdx,
        tree: &TreeTable,
        flight_blur_override: Option<f32>,
    ) -> Option<FilterId> {
        if self.reduce_transparency {
            return None;
        }
        let id = self.owner_filter(owner_node)?;
        let entry = self.entry(id)?;
        let flags = tree.flags(entry.node);
        if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0)) {
            return None;
        }
        let active = if let Some(bb) = flight_blur_override {
            clamp_blur_pt(bb) > 0.01 || !entry.backdrop_color_matrix().is_identity()
        } else {
            entry.has_active_backdrop_filter()
        };
        active.then_some(id)
    }

    /// Returns `true` if any awake `BoxFilter` in the scene (or active `LiveFlight`
    /// override) requires a `backdrop-filter:` pass this frame. Always `false`
    /// when `prefers-reduced-transparency` is enabled or no `BoxFilter` exists.
    pub fn has_any_active_backdrop_filter(&self, tree: &TreeTable, flights: &FlightTable) -> bool {
        if self.reduce_transparency || self.owner_to_filter.is_empty() {
            return false;
        }
        for entry in &self.entries {
            if !entry.alive {
                continue;
            }
            if !tree.node_is_awake_in_tree(entry.node)
                || (entry.owner_node.is_some() && !tree.node_is_awake_in_tree(entry.owner_node))
            {
                continue;
            }
            let flight_bb = flights
                .render_override(entry.owner_node)
                .and_then(|o| o.backdrop_blur);
            if let Some(bb) = flight_bb {
                if clamp_blur_pt(bb) > 0.01 || !entry.backdrop_color_matrix().is_identity() {
                    return true;
                }
            } else if entry.has_active_backdrop_filter() {
                return true;
            }
        }
        false
    }

    /// Returns the awake, non-collapsed `FilterId` attached to `owner_node` (even
    /// if its static values are currently identity, e.g. while animated by a flight).
    pub fn awake_filter_for_owner(
        &self,
        owner_node: NodeIdx,
        tree: &TreeTable,
    ) -> Option<FilterId> {
        let id = self.owner_filter(owner_node)?;
        let entry = self.entry(id)?;
        let flags = tree.flags(entry.node);
        if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0)) {
            return None;
        }
        Some(id)
    }

    /// Returns `true` if any awake, visible descendant strictly under `owner` has
    /// an active `backdrop-filter:`. Used to establish a CSS Backdrop Root capture
    /// only when a `backdrop-filter` box actually contains nested glass descendants.
    pub fn subtree_has_active_backdrop_filter(
        &self,
        owner: NodeIdx,
        tree: &TreeTable,
        flights: &FlightTable,
    ) -> bool {
        if self.reduce_transparency || self.owner_to_filter.is_empty() {
            return false;
        }
        let mut stack = Vec::new();
        let mut ch = tree.first_child(owner);
        while ch.is_some() {
            stack.push(ch);
            ch = tree.next_sibling(ch);
        }
        while let Some(node) = stack.pop() {
            let flags = tree.flags(node);
            if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0)) {
                continue;
            }
            if tree.kind(node) == NodeKind::Box
                && tree.node_is_css_visible(node)
                && self
                    .active_backdrop_filter_for(
                        node,
                        tree,
                        flights.render_override(node).and_then(|o| o.backdrop_blur),
                    )
                    .is_some()
            {
                return true;
            }
            let mut child = tree.first_child(node);
            while child.is_some() {
                stack.push(child);
                child = tree.next_sibling(child);
            }
        }
        false
    }

    /// Returns `true` if `owner_node` has an awake, active `backdrop-filter:`.
    pub fn owner_has_active_backdrop_filter(&self, owner_node: NodeIdx, tree: &TreeTable) -> bool {
        let Some(id) = self.owner_filter(owner_node) else {
            return false;
        };
        let Some(entry) = self.entry(id) else {
            return false;
        };
        let flags = tree.flags(entry.node);
        if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0)) {
            return false;
        }
        entry.has_active_backdrop_filter()
    }

    /// Updates a `BoxFilter` property, returning `true` when the value changed.
    pub fn set_property(&mut self, id: FilterId, property: u16, value: BorrowedValue<'_>) -> bool {
        self.set_property_with_pool(id, property, value, None)
    }

    /// Updates a `BoxFilter` property, recycling any deactivated retained output
    /// canvas back into `pool` when provided.
    pub fn set_property_with_pool<'p>(
        &mut self,
        id: FilterId,
        property: u16,
        value: BorrowedValue<'_>,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) -> bool {
        let Some(entry) = self.entries.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        let set_f32 = |slot: &mut f32, v: f32| -> bool {
            if !v.is_finite() || slot.to_bits() == v.to_bits() {
                return false;
            }
            *slot = v;
            true
        };
        let changed = match (property, value) {
            (PROP_FILTER_BLUR, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.filter_blur, clamp_blur_pt(v))
            }
            (PROP_FILTER_BRIGHTNESS, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.filter_brightness, v.max(0.0))
            }
            (PROP_FILTER_CONTRAST, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.filter_contrast, v.max(0.0))
            }
            (PROP_FILTER_SATURATE, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.filter_saturate, v.max(0.0))
            }
            (PROP_FILTER_GRAYSCALE, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.filter_grayscale, v.clamp(0.0, 1.0))
            }
            (PROP_FILTER_HUE_ROTATE, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.filter_hue_rotate, v)
            }
            (PROP_FILTER_SEPIA, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.filter_sepia, v.clamp(0.0, 1.0))
            }
            (PROP_FILTER_INVERT, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.filter_invert, v.clamp(0.0, 1.0))
            }
            (PROP_FILTER_DROP_SHADOW_OFFSET_X, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.drop_shadow_offset_x, v)
            }
            (PROP_FILTER_DROP_SHADOW_OFFSET_Y, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.drop_shadow_offset_y, v)
            }
            (PROP_FILTER_DROP_SHADOW_BLUR, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.drop_shadow_blur, clamp_blur_pt(v))
            }
            (PROP_FILTER_DROP_SHADOW_COLOR, BorrowedValue::Color(c)) => {
                if entry.drop_shadow_color == c {
                    return false;
                }
                entry.drop_shadow_color = c;
                true
            }
            (PROP_FILTER_DROP_SHADOW_COLOR, BorrowedValue::Unsigned(u)) => {
                if entry.drop_shadow_color == u {
                    return false;
                }
                entry.drop_shadow_color = u;
                true
            }
            (PROP_BACKDROP_BLUR, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.backdrop_blur, clamp_blur_pt(v))
            }
            (PROP_BACKDROP_BRIGHTNESS, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.backdrop_brightness, v.max(0.0))
            }
            (PROP_BACKDROP_CONTRAST, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.backdrop_contrast, v.max(0.0))
            }
            (PROP_BACKDROP_SATURATE, BorrowedValue::Number(v)) => {
                set_f32(&mut entry.backdrop_saturate, v.max(0.0))
            }
            _ => false,
        };
        if changed && (PROP_FILTER_BLUR..=PROP_FILTER_DROP_SHADOW_COLOR).contains(&property) {
            let idx = id.as_usize();
            let now_inactive = self
                .entries
                .get(idx)
                .is_some_and(|e| !e.has_active_element_filter());
            if now_inactive {
                self.clear_element_surface_at_with_pool(idx, pool);
            } else {
                self.invalidate_static_cache_and_mark_stale_at_with_pool(idx, pool);
            }
        } else if changed
            && (PROP_BACKDROP_BLUR..=PROP_BACKDROP_SATURATE).contains(&property)
        {
            let idx = id.as_usize();
            if let Some(entry) = self.entries.get_mut(idx)
                && !entry.has_active_backdrop_filter()
            {
                if let Some(p) = pool {
                    entry.backdrop_surface.clear_into_pool(p);
                } else {
                    entry.backdrop_surface.clear();
                }
                entry.backdrop_surface_commit_token = None;
            }
            self.sync_entry_accounting(idx);
        }
        changed
    }

    pub fn read_number(&self, id: FilterId, property: u16) -> Option<f32> {
        let e = self.entry(id)?;
        match property {
            PROP_FILTER_BLUR => Some(e.filter_blur),
            PROP_FILTER_BRIGHTNESS => Some(e.filter_brightness),
            PROP_FILTER_CONTRAST => Some(e.filter_contrast),
            PROP_FILTER_SATURATE => Some(e.filter_saturate),
            PROP_FILTER_GRAYSCALE => Some(e.filter_grayscale),
            PROP_FILTER_HUE_ROTATE => Some(e.filter_hue_rotate),
            PROP_FILTER_SEPIA => Some(e.filter_sepia),
            PROP_FILTER_INVERT => Some(e.filter_invert),
            PROP_FILTER_DROP_SHADOW_OFFSET_X => Some(e.drop_shadow_offset_x),
            PROP_FILTER_DROP_SHADOW_OFFSET_Y => Some(e.drop_shadow_offset_y),
            PROP_FILTER_DROP_SHADOW_BLUR => Some(e.drop_shadow_blur),
            PROP_BACKDROP_BLUR => Some(e.backdrop_blur),
            PROP_BACKDROP_BRIGHTNESS => Some(e.backdrop_brightness),
            PROP_BACKDROP_CONTRAST => Some(e.backdrop_contrast),
            PROP_BACKDROP_SATURATE => Some(e.backdrop_saturate),
            _ => None,
        }
    }

    pub fn read_color(&self, id: FilterId, property: u16) -> Option<ColorInt> {
        let e = self.entry(id)?;
        match property {
            PROP_FILTER_DROP_SHADOW_COLOR => Some(e.drop_shadow_color),
            _ => None,
        }
    }

    /// Estimates exact unpadded RGBA8 GPU target bytes retained by `FilterRunner`
    /// for element filter `id` at capture dimensions `(src_w, src_h)` (excluding
    /// the caller's source capture canvas).
    pub fn estimate_element_retained_bytes(
        &self,
        id: FilterId,
        src_w: u32,
        src_h: u32,
        capture_scale_x: f32,
        capture_scale_y: f32,
        flight_blur_override: Option<f32>,
    ) -> u64 {
        let sx = if capture_scale_x.is_finite() && capture_scale_x > 0.0 {
            capture_scale_x
        } else {
            self.pixel_ratio
        };
        let sy = if capture_scale_y.is_finite() && capture_scale_y > 0.0 {
            capture_scale_y
        } else {
            sx
        };
        let Some(entry) = self.entry(id) else {
            return 0;
        };
        let Some(spec) = entry.build_element_spec(sx, sy, flight_blur_override) else {
            return 0;
        };
        nux_render_api::estimate_element_filter_retained_bytes(src_w, src_h, &spec)
    }

    /// Executes the ORE element `filter:` pass for `id` reading from `source_canvas`
    /// (restricted to `source_active_size` when `source_canvas` is backed by a larger
    /// pooled capacity canvas). Returns `Some(FilterPassOutput)` when ORE executed
    /// cleanly, or `None` on headless/recording factories or graceful failure fallback.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_element_filter(
        &mut self,
        id: FilterId,
        source_canvas: &RenderCanvasHandle,
        source_active_size: Option<(u32, u32)>,
        capture_scale_x: f32,
        capture_scale_y: f32,
        flight_blur_override: Option<f32>,
        factory: &mut dyn Factory,
    ) -> Option<FilterPassOutput> {
        self.execute_element_filter_inner(
            id,
            source_canvas,
            source_active_size,
            capture_scale_x,
            capture_scale_y,
            flight_blur_override,
            None,
            false,
            factory,
            true,
        )
    }

    /// Pooled transient element `filter:` pass called by `DrawOrder::PopFilter`:
    /// leases its output canvas from `pool` (reused on next frame) and shares
    /// intermediate blur/shadow scratch textures on `FilterGpuCache`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn execute_element_filter_with_pool(
        &mut self,
        id: FilterId,
        source_canvas: &RenderCanvasHandle,
        source_active_size: Option<(u32, u32)>,
        capture_scale_x: f32,
        capture_scale_y: f32,
        flight_blur_override: Option<f32>,
        pool: &mut dyn RenderCanvasPool,
        factory: &mut dyn Factory,
    ) -> Option<FilterPassOutput> {
        self.execute_element_filter_inner(
            id,
            source_canvas,
            source_active_size,
            capture_scale_x,
            capture_scale_y,
            flight_blur_override,
            Some(pool),
            false,
            factory,
            true,
        )
    }

    /// Internal variant for static leaf-image cache misses that retains the
    /// output canvas in `entry.element_surface` (adopting/recycling via `pool`)
    /// and defers the single budget check to [`Self::store_static_image_filter`].
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn execute_element_filter_for_static_cache<'p>(
        &mut self,
        id: FilterId,
        source_canvas: &RenderCanvasHandle,
        source_active_size: Option<(u32, u32)>,
        capture_scale_x: f32,
        capture_scale_y: f32,
        flight_blur_override: Option<f32>,
        mut pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> Option<FilterPassOutput> {
        let out = self.execute_element_filter_inner(
            id,
            source_canvas,
            source_active_size,
            capture_scale_x,
            capture_scale_y,
            flight_blur_override,
            pool.as_deref_mut(),
            true,
            factory,
            false,
        );
        if out.is_none() {
            self.enforce_cache_budget(None, pool);
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_element_filter_inner<'p>(
        &mut self,
        id: FilterId,
        source_canvas: &RenderCanvasHandle,
        source_active_size: Option<(u32, u32)>,
        capture_scale_x: f32,
        capture_scale_y: f32,
        flight_blur_override: Option<f32>,
        mut pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        retain_output: bool,
        factory: &mut dyn Factory,
        enforce_budget: bool,
    ) -> Option<FilterPassOutput> {
        let sx = if capture_scale_x.is_finite() && capture_scale_x > 0.0 {
            capture_scale_x
        } else {
            self.pixel_ratio
        };
        let sy = if capture_scale_y.is_finite() && capture_scale_y > 0.0 {
            capture_scale_y
        } else {
            sx
        };
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        self.reconcile_deferred_pipelines(current_token.as_ref(), factory);
        let idx = id.as_usize();
        let surface_abandoned = self.entries.get(idx).is_some_and(|entry| {
            entry.alive
                && entry
                    .element_surface_commit_token
                    .as_ref()
                    .is_some_and(|prev| {
                        let same_frame =
                            current_token.as_ref().is_some_and(|cur| Arc::ptr_eq(prev, cur));
                        !same_frame && !prev.is_committed()
                    })
        });
        if surface_abandoned {
            self.clear_element_surface_at_with_pool(idx, pool.as_deref_mut());
        }
        let prev_pipeline_gen = self.gpu_cache.pipeline_generation();
        let out = {
            let entry = self.entries.get_mut(idx).filter(|e| e.alive)?;
            entry.static_image_cache = None;
            let Some(spec) = entry.build_element_spec(sx, sy, flight_blur_override) else {
                if let Some(p) = pool.as_deref_mut() {
                    entry.element_surface.clear_into_pool(p);
                } else {
                    entry.element_surface.clear();
                }
                entry.element_surface_commit_token = None;
                entry.element_surface_stale = false;
                self.sync_entry_accounting(idx);
                return None;
            };
            self.cache_use_seq = self.cache_use_seq.saturating_add(1);
            entry.element_surface_last_used_frame = self.frame_counter;
            entry.element_surface_last_used_seq = self.cache_use_seq;
            entry.element_surface_stale = false;
            let retain = retain_output || pool.is_none();
            let res = self
                .gpu_cache
                .execute_element_filter_with_pool(
                    factory,
                    &mut entry.element_surface,
                    source_canvas,
                    source_active_size,
                    &spec,
                    pool.as_deref_mut(),
                    retain,
                )
                .unwrap_or_default();
            if entry.element_surface.retained_bytes() > 0 {
                entry.element_surface_commit_token = current_token.clone();
            } else {
                entry.element_surface_commit_token = None;
            }
            res
        };
        if self.gpu_cache.pipeline_generation() != prev_pipeline_gen
            || self.pipelines_commit_token.is_none()
        {
            self.pipelines_commit_token = self.gpu_cache.pipelines_commit_token();
        }
        self.sync_entry_accounting(idx);
        if enforce_budget {
            self.enforce_cache_budget(Some(id), pool);
        }
        out
    }

    /// Executes the ORE `backdrop-filter:` pass for `id` reading `roi_uv` from `scene_canvas`.
    /// Enforces `min_decimation_k >= 2` (`1/4`-res ROI) on Android Vulkan SPIR-V targets.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_backdrop_filter(
        &mut self,
        id: FilterId,
        scene_canvas: &RenderCanvasHandle,
        out_w: u32,
        out_h: u32,
        roi_uv: [f32; 4],
        capture_scale: f32,
        min_decimation_k: u32,
        flight_blur_override: Option<f32>,
        factory: &mut dyn Factory,
    ) -> Option<FilterPassOutput> {
        self.execute_backdrop_filter_with_pool(
            id,
            scene_canvas,
            out_w,
            out_h,
            roi_uv,
            capture_scale,
            min_decimation_k,
            flight_blur_override,
            None,
            factory,
        )
    }

    /// Pooled variant of [`Self::execute_backdrop_filter`] leasing transient
    /// output canvases from `pool` and sharing intermediate scratch textures on
    /// `FilterGpuCache`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn execute_backdrop_filter_with_pool<'p>(
        &mut self,
        id: FilterId,
        scene_canvas: &RenderCanvasHandle,
        out_w: u32,
        out_h: u32,
        roi_uv: [f32; 4],
        capture_scale: f32,
        min_decimation_k: u32,
        flight_blur_override: Option<f32>,
        mut pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        factory: &mut dyn Factory,
    ) -> Option<FilterPassOutput> {
        if self.reduce_transparency {
            return None;
        }
        let scale = if capture_scale.is_finite() && capture_scale > 0.0 {
            capture_scale
        } else {
            self.pixel_ratio
        };
        let is_vulkan = factory.gpu_canvas_shader_profile()
            == nux_render_api::GpuCanvasShaderProfile::TrustedVulkanSpirV;
        let effective_min_k = if is_vulkan {
            min_decimation_k.max(2)
        } else {
            min_decimation_k
        };
        let current_token = factory
            .canvas_content_host()
            .and_then(|h| h.borrow().deferred_frame_commit_token());
        self.reconcile_deferred_pipelines(current_token.as_ref(), factory);
        let idx = id.as_usize();
        let backdrop_abandoned = self.entries.get(idx).is_some_and(|entry| {
            entry.alive
                && entry
                    .backdrop_surface_commit_token
                    .as_ref()
                    .is_some_and(|prev| {
                        let same_frame =
                            current_token.as_ref().is_some_and(|cur| Arc::ptr_eq(prev, cur));
                        !same_frame && !prev.is_committed()
                    })
        });
        if backdrop_abandoned {
            if let Some(entry) = self.entries.get_mut(idx) {
                if let Some(p) = pool.as_deref_mut() {
                    entry.backdrop_surface.clear_into_pool(p);
                } else {
                    entry.backdrop_surface.clear();
                }
                entry.backdrop_surface_commit_token = None;
            }
            self.sync_entry_accounting(idx);
        }
        let prev_pipeline_gen = self.gpu_cache.pipeline_generation();
        let out = {
            let entry = self.entries.get_mut(idx).filter(|e| e.alive)?;
            let spec =
                entry.build_backdrop_spec(scale, roi_uv, effective_min_k, flight_blur_override)?;
            let res = self
                .gpu_cache
                .execute_backdrop_filter_with_pool(
                    factory,
                    &mut entry.backdrop_surface,
                    scene_canvas,
                    out_w,
                    out_h,
                    &spec,
                    pool.as_deref_mut(),
                )
                .unwrap_or_default();
            if entry.backdrop_surface.retained_bytes() > 0 {
                entry.backdrop_surface_commit_token = current_token.clone();
            } else {
                entry.backdrop_surface_commit_token = None;
            }
            res
        };
        if self.gpu_cache.pipeline_generation() != prev_pipeline_gen
            || self.pipelines_commit_token.is_none()
        {
            self.pipelines_commit_token = self.gpu_cache.pipelines_commit_token();
        }
        self.sync_entry_accounting(idx);
        self.enforce_cache_budget(Some(id), pool);
        out
    }

    /// Releases retained GPU filter surfaces for sleeping or collapsed `BoxFilter` nodes
    /// (including nodes asleep via any ancestor).
    pub fn release_asleep_targets(&mut self, tree: &TreeTable) {
        self.release_asleep_targets_into_pool_with_mode(tree, None, true);
    }

    /// Releases retained GPU filter surfaces for sleeping or collapsed `BoxFilter`
    /// nodes, recycling any retained output canvases back into `pool` so waking
    /// or sibling filters reuse them with zero reallocations.
    pub fn release_asleep_targets_into_pool<'p>(
        &mut self,
        tree: &TreeTable,
        pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
    ) {
        self.release_asleep_targets_into_pool_with_mode(tree, pool, false);
    }

    /// Releases GPU filter surfaces for sleeping or collapsed `BoxFilter` nodes.
    ///
    /// - When `clear_transient_surfaces == false` (partial sleep, e.g. conditional
    ///   `<if>` branch switch), only surfaces owning a retained output canvas are
    ///   cleared and recycled into `pool`; transient pooled surfaces keep their
    ///   UBOs and weak-canvas BindGroups warm regardless of whether any unrelated
    ///   static cached filter exists in the scene.
    /// - When `clear_transient_surfaces == true` (full sleep — last offscreen
    ///   consumer asleep), every sleeping surface with any GPU resources (UBOs,
    ///   BindGroups, or retained output) is cleared completely.
    pub fn release_asleep_targets_into_pool_with_mode<'p>(
        &mut self,
        tree: &TreeTable,
        mut pool: Option<&mut (dyn RenderCanvasPool + 'p)>,
        clear_transient_surfaces: bool,
    ) {
        if self.entries.is_empty() {
            return;
        }
        for idx in 0..self.entries.len() {
            let asleep = self.entries.get(idx).is_some_and(|entry| {
                entry.alive
                    && (!tree.node_is_awake_in_tree(entry.node)
                        || (entry.owner_node.is_some()
                            && !tree.node_is_awake_in_tree(entry.owner_node)))
            });
            if asleep {
                let mut touched = false;
                if let Some(entry) = self.entries.get_mut(idx) {
                    let clear_elem = entry.element_surface.retained_bytes() > 0
                        || entry.static_image_cache.is_some()
                        || (clear_transient_surfaces && entry.element_surface.has_gpu_resources());
                    let clear_backdrop = entry.backdrop_surface.retained_bytes() > 0
                        || (clear_transient_surfaces && entry.backdrop_surface.has_gpu_resources());
                    if clear_elem {
                        if let Some(p) = pool.as_deref_mut() {
                            entry.element_surface.clear_into_pool(p);
                        } else {
                            entry.element_surface.clear();
                        }
                        entry.static_image_cache = None;
                        entry.element_surface_commit_token = None;
                        entry.element_surface_stale = false;
                        touched = true;
                    }
                    if clear_backdrop {
                        if let Some(p) = pool.as_deref_mut() {
                            entry.backdrop_surface.clear_into_pool(p);
                        } else {
                            entry.backdrop_surface.clear();
                        }
                        entry.backdrop_surface_commit_token = None;
                        touched = true;
                    }
                }
                if touched {
                    self.sync_entry_accounting(idx);
                }
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn entry_has_gpu_resources(&self, id: FilterId) -> bool {
        self.entries.get(id.as_usize()).is_some_and(|e| {
            e.alive
                && (e.element_surface.has_gpu_resources()
                    || e.backdrop_surface.has_gpu_resources())
        })
    }

    #[cfg(test)]
    pub(crate) fn entry_has_surface_commit_token(&self, id: FilterId) -> bool {
        self.entries.get(id.as_usize()).is_some_and(|e| {
            e.alive
                && (e.element_surface_commit_token.is_some()
                    || e.backdrop_surface_commit_token.is_some())
        })
    }

    /// Clears all retained filter GPU surfaces and compiled pipelines.
    pub fn clear_gpu_cache(&mut self) {
        for entry in &mut self.entries {
            entry.element_surface.clear();
            entry.backdrop_surface.clear();
            entry.static_image_cache = None;
            entry.element_surface_commit_token = None;
            entry.backdrop_surface_commit_token = None;
            entry.element_surface_stale = false;
            entry.accounted_element_bytes = 0;
            entry.accounted_backdrop_bytes = 0;
            entry.accounted_cached = false;
            entry.accounted_stale_element = false;
            entry.accounted_has_element_surface = false;
        }
        self.total_retained_bytes = 0;
        self.cached_static_image_count = 0;
        self.cached_static_image_bytes = 0;
        self.stale_element_surface_count = 0;
        self.element_surface_count = 0;
        self.pipelines_commit_token = None;
        self.gpu_cache.clear();
    }
}

#[inline]
pub fn clamp_blur_pt(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, MAX_FILTER_BLUR_RADIUS_PT)
    } else {
        0.0
    }
}

#[inline]
fn finite_or_zero(v: f32) -> f32 {
    if v.is_finite() { v } else { 0.0 }
}
