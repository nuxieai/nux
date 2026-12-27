//! Flat Data-Oriented Design table for CSS `filter:` and `backdrop-filter:` (`BoxFilter` `61006`).
//!
//! Stores authored filter parameters per `BoxFilter` node (at most one per parent
//! `LayoutComponent` or `Artboard`) and drives [`FilterGpuCache`] for GPU execution.
//! Zero per-frame cost when no box in the scene carries an active filter.

use crate::compact_map::CompactU64U32Map;

use nux_render_api::{
    BackdropFilterSpec, ColorInt, ColorMatrix5x4, CssFilterSpec, DropShadowSpec, Factory,
    FilterGpuCache, FilterPassOutput, FilterSurfaceState, MAX_FILTER_BLUR_RADIUS_PT,
    RenderCanvasHandle,
};

use crate::flight::FlightTable;
use crate::id::{FilterId, NodeIdx};
use crate::nxcb::BorrowedValue;
use crate::tree::{NodeFlags, NodeKind, TreeTable};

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
            for entry in &mut self.entries {
                if entry.alive {
                    entry.backdrop_surface.clear();
                }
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
        if let Some(entry) = self.entries.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            entry.element_surface.clear();
            entry.backdrop_surface.clear();
            if self.owner_to_filter.get(&entry.owner_node) == Some(id) {
                self.owner_to_filter.remove(&entry.owner_node);
            }
            self.free_ids.push(id);
        }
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
        match (property, value) {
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
        }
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
        let entry = self.entries.get_mut(id.as_usize()).filter(|e| e.alive)?;
        let spec = entry.build_element_spec(sx, sy, flight_blur_override)?;
        self.gpu_cache
            .execute_element_filter(
                factory,
                &mut entry.element_surface,
                source_canvas,
                source_active_size,
                &spec,
            )
            .unwrap_or_default()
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
        let entry = self.entries.get_mut(id.as_usize()).filter(|e| e.alive)?;
        let spec =
            entry.build_backdrop_spec(scale, roi_uv, effective_min_k, flight_blur_override)?;
        self.gpu_cache
            .execute_backdrop_filter(
                factory,
                &mut entry.backdrop_surface,
                scene_canvas,
                out_w,
                out_h,
                &spec,
            )
            .unwrap_or_default()
    }

    /// Releases retained GPU filter surfaces for sleeping or collapsed `BoxFilter` nodes
    /// (including nodes asleep via any ancestor).
    pub fn release_asleep_targets(&mut self, tree: &TreeTable) {
        for entry in &mut self.entries {
            if !entry.alive {
                continue;
            }
            if !tree.node_is_awake_in_tree(entry.node)
                || (entry.owner_node.is_some() && !tree.node_is_awake_in_tree(entry.owner_node))
            {
                entry.element_surface.clear();
                entry.backdrop_surface.clear();
            }
        }
    }

    /// Clears all retained filter GPU surfaces and compiled pipelines.
    pub fn clear_gpu_cache(&mut self) {
        for entry in &mut self.entries {
            entry.element_surface.clear();
            entry.backdrop_surface.clear();
        }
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
