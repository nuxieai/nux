//! 1:1 persistent `TaffyTree` layout table with inline CSS style storage
//! (`LayoutTable`).
//!
//! Every `Artboard` / `LayoutComponent` owns one dense [`BoxId`] with a stable
//! `taffy::NodeId` and inline CSS slot range in a single flat `f32` slab —
//! zero per-box heap allocations, zero child scans (`find_in`), zero
//! `CoreHandle` or `Rc<DirtyQueue>`.

use crate::compact_map::CompactU64HashMap;

use nux_kernels::css_layout::{
    keys,
    paint::{Radii, add_rounded_rect, border_radii, padding_box},
    style::{self as css_style, CssRole, CssValues},
};
use nux_kernels::math::{aabb::Aabb, raw_path::RawPath};
use nux_render_api::{Factory, FillRule, RenderPath};
use taffy::prelude::{AvailableSpace, Dimension, Size, Style, TaffyTree};
use taffy::tree::LayoutOutput;

use crate::id::{
    BoxId, ImageId, NodeIdx, PaintId, ScriptId, TextId, TextInputId, TextStyleId, VideoId,
};
use crate::input::InputTable;
use crate::media::MediaTable;
use crate::nxcb::BorrowedValue;
use crate::script::ScriptTable;
use crate::text::TextTable;
use crate::transform::TransformTable;
use crate::tree::{DirtyBits, NodeFlags, NodeKind, TreeTable};
use crate::video::VideoTable;

/// Reserved trusted host escape hatch name on `LayoutCssStyle`.
pub const PROP_APP_HATCH_NAME: u16 = 64010;
/// Reserved web-overlay `popover` mode keyword on `LayoutCssStyle`.
pub const PROP_APP_POPOVER_MODE: u16 = 64011;
/// Reserved web-overlay `popovertarget` target id on `LayoutCssStyle`.
pub const PROP_APP_POPOVER_TARGET: u16 = 64012;
/// Reserved web-overlay `commandfor` target id on `LayoutCssStyle`.
pub const PROP_APP_COMMAND_FOR: u16 = 64013;
/// Reserved web-overlay `command` keyword on `LayoutCssStyle`.
pub const PROP_APP_COMMAND_NAME: u16 = 64014;
/// Reserved extended CSS `cursor` keyword property on `LayoutCssStyle`.
pub const PROP_APP_CURSOR_STYLE: u16 = 64020;
/// Reserved extended CSS `backdrop-blur` points property on `LayoutCssStyle`.
pub const PROP_APP_BACKDROP_BLUR: u16 = 64021;
/// Reserved extended CSS `font-variant-numeric` keyword on `LayoutCssStyle`.
pub const PROP_APP_FONT_VARIANT_NUMERIC: u16 = 64022;
/// Reserved `inset` flag on `BoxShadow`.
pub const PROP_APP_BOX_SHADOW_INSET: u16 = 64023;
/// Reserved extended CSS `flex-wrap` keyword on `LayoutCssStyle`.
pub const PROP_APP_FLEX_WRAP: u16 = 64024;
/// Reserved extended CSS `align-content` keyword on `LayoutCssStyle`.
pub const PROP_APP_ALIGN_CONTENT: u16 = 64025;
/// Reserved extended `:hover` `background-color` (ARGB) on `LayoutCssStyle`.
pub const PROP_APP_HOVER_BACKGROUND_COLOR: u16 = 64030;
/// Reserved extended `:hover` `opacity` (`0.0..=1.0`, `< 0` clears) on `LayoutCssStyle`.
pub const PROP_APP_HOVER_OPACITY: u16 = 64031;
/// Reserved extended `:hover` text `color` (ARGB) on `LayoutCssStyle`.
pub const PROP_APP_HOVER_COLOR: u16 = 64032;
/// Reserved extended `:hover` `border-color` (ARGB) on `LayoutCssStyle`.
pub const PROP_APP_HOVER_BORDER_COLOR: u16 = 64033;
/// Reserved extended `:focus-visible` ring color (ARGB) on `LayoutCssStyle`.
pub const PROP_APP_FOCUS_RING_COLOR: u16 = 64035;

/// Pointer cursor keyword matching Primer's `cursor` property vocabulary.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum CursorStyle {
    #[default]
    Default = 0,
    Pointer = 1,
    Text = 2,
    Grab = 3,
    Grabbing = 4,
    Move = 5,
    Crosshair = 6,
    NotAllowed = 7,
    EwResize = 8,
    NsResize = 9,
    NwseResize = 10,
    NeswResize = 11,
    ColResize = 12,
    RowResize = 13,
}

impl CursorStyle {
    /// Parse a CSS `cursor` keyword into [`CursorStyle`].
    pub fn from_css_keyword(keyword: &str) -> Option<Self> {
        match keyword {
            "default" => Some(Self::Default),
            "pointer" => Some(Self::Pointer),
            "text" => Some(Self::Text),
            "grab" => Some(Self::Grab),
            "grabbing" => Some(Self::Grabbing),
            "move" => Some(Self::Move),
            "crosshair" => Some(Self::Crosshair),
            "not-allowed" => Some(Self::NotAllowed),
            "ew-resize" => Some(Self::EwResize),
            "ns-resize" => Some(Self::NsResize),
            "nwse-resize" => Some(Self::NwseResize),
            "nesw-resize" => Some(Self::NeswResize),
            "col-resize" => Some(Self::ColResize),
            "row-resize" => Some(Self::RowResize),
            _ => None,
        }
    }

    /// Return the CSS `cursor` keyword string for this style.
    pub const fn as_css_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Pointer => "pointer",
            Self::Text => "text",
            Self::Grab => "grab",
            Self::Grabbing => "grabbing",
            Self::Move => "move",
            Self::Crosshair => "crosshair",
            Self::NotAllowed => "not-allowed",
            Self::EwResize => "ew-resize",
            Self::NsResize => "ns-resize",
            Self::NwseResize => "nwse-resize",
            Self::NeswResize => "nesw-resize",
            Self::ColResize => "col-resize",
            Self::RowResize => "row-resize",
        }
    }
}

/// Solved layout rectangle in parent coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Frozen layout state captured when a box enters `NodeFlags::LEAVING` via
/// `Drop { element, exit }` so its parent can reflow remaining siblings cleanly
/// while the leaving box stays anchored in place and animates out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LeavingLayoutState {
    pub node: NodeIdx,
    pub box_id: BoxId,
    /// Frozen `(left, top)` origin in the box's parent.
    pub origin: (f32, f32),
    /// Last solved border-box `(width, height)`.
    pub frozen_size: (f32, f32),
    /// Parent content-box available `(width, height)` when it left layout.
    pub parent_content: (f32, f32),
    /// Whether the exit animation keys the leaving root's width axis.
    pub width_keyed: bool,
    /// Whether the exit animation keys the leaving root's height axis.
    pub height_keyed: bool,
}

const PRESS_LOOK_DURATION_SECONDS: f32 = 0.12;

#[derive(Clone, Copy, Debug, Default)]
struct PressLookState {
    held: bool,
    easing: bool,
    amount: f32,
    from: f32,
    to: f32,
    elapsed: f32,
}

impl PressLookState {
    fn set_held(&mut self, held: bool) -> bool {
        if self.held == held {
            return false;
        }
        self.held = held;
        let target = if held { 1.0 } else { 0.0 };
        if (self.amount - target).abs() <= f32::EPSILON {
            self.amount = target;
            self.from = target;
            self.to = target;
            self.elapsed = PRESS_LOOK_DURATION_SECONDS;
            self.easing = false;
        } else {
            self.from = self.amount;
            self.to = target;
            self.elapsed = 0.0;
            self.easing = true;
        }
        true
    }

    fn advance(&mut self, dt: f32) -> bool {
        if !self.easing || !dt.is_finite() || dt <= 0.0 {
            return false;
        }
        self.elapsed += dt;
        if self.elapsed >= PRESS_LOOK_DURATION_SECONDS {
            self.elapsed = PRESS_LOOK_DURATION_SECONDS;
            self.amount = self.to;
            self.from = self.to;
            self.easing = false;
        } else {
            let progress = (self.elapsed / PRESS_LOOK_DURATION_SECONDS).clamp(0.0, 1.0);
            let eased = crate::motion::cubic_bezier_ease(0.16, 1.0, 0.3, 1.0, progress);
            self.amount = (self.from + (self.to - self.from) * eased).clamp(0.0, 1.0);
        }
        true
    }
}

/// Statistics returned by [`LayoutTable::solve`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LayoutSolveStats {
    pub styles_synced: usize,
    pub children_synced: usize,
    pub taffy_ran: bool,
    pub rects_changed: usize,
}

/// Persistent 1:1 Taffy layout table indexed by [`BoxId`].
pub struct LayoutTable {
    taffy: TaffyTree<NodeIdx>,
    css_first_key: u16,
    css_stride: usize,
    css_defaults: Vec<f32>,

    alive: Vec<bool>,
    node: Vec<NodeIdx>,
    taffy_node: Vec<taffy::NodeId>,
    role: Vec<CssRole>,
    css_slot_idx: Vec<u32>,
    flight_key: Vec<u32>,
    haptic_prepare: Vec<bool>,
    press_bg_color: Vec<Option<u32>>,
    press_look: Vec<PressLookState>,
    cursor_style: Vec<Option<CursorStyle>>,
    hover_bg_color: Vec<Option<u32>>,
    hover_opacity: Vec<Option<f32>>,
    hover_color: Vec<Option<u32>>,
    hover_border_color: Vec<Option<u32>>,
    focus_ring_color: Vec<Option<u32>>,
    hovered: Vec<bool>,
    hovered_boxes: Vec<BoxId>,
    hovered_scratch: Vec<BoxId>,
    solved_rect: Vec<LayoutRect>,
    solved_content_rect: Vec<LayoutRect>,
    clip_content_box: Vec<bool>,
    style_queued: Vec<bool>,
    children_queued: Vec<bool>,
    /// Paints (`Fill`/`Stroke`) attached directly to a CSS box.
    box_paints: Vec<Vec<PaintId>>,
    /// Corner radii in pixels `[tl, tr, br, bl]` for CSS box paint/clip.
    box_corner_radii_px: Vec<[f32; 4]>,
    /// Whether `LayoutComponentStyle::linkCornerRadius` mirrors `tl` to all 4 corners (default true).
    box_link_corner_radius: Vec<bool>,
    /// Reused GPU border-box path per box (populated lazily only if painted/clipped).
    box_render_path: Vec<Option<Box<dyn RenderPath>>>,
    box_path_dirty: Vec<bool>,
    box_path_scratch: RawPath,
    /// Persistent 1:1 Taffy leaf nodes for `Text` and `Image` nodes, indexed by `NodeIdx`.
    leaf_taffy: Vec<Option<taffy::NodeId>>,
    /// Last solved rect for leaf nodes (`Text`/`Image`), indexed by `NodeIdx`.
    leaf_solved_rect: Vec<LayoutRect>,

    /// Contiguous flat slab of `f32` CSS property slots (`css_stride` floats per entry).
    css_slab: Vec<f32>,
    css_free_list: Vec<u32>,

    dirty_styles: Vec<BoxId>,
    dirty_children: Vec<BoxId>,
    dirty_layout_nodes: Vec<NodeIdx>,
    free_list: Vec<BoxId>,
    children_scratch: Vec<taffy::NodeId>,
    walk_scratch: Vec<NodeIdx>,
    /// Outermost leaving boxes solved standalone while animating out (zero cost when empty).
    leaving_boxes: Vec<LeavingLayoutState>,
    /// Sparse layout-mode size overrides for active `LiveFlight`s (zero cost when empty).
    flight_size_overrides: Vec<(BoxId, f32, f32)>,
    /// Sparse corner-radius overrides for active `LiveFlight`s (zero cost when empty).
    flight_corner_overrides: Vec<(BoxId, [f32; 4])>,
    /// Host-reported intrinsic natural sizes `(width, height)` for island boxes.
    natural_sizes: CompactU64HashMap<BoxId, (f32, f32)>,

    last_root_size: (f32, f32),
    layout_dirty: bool,
    force_full_rect_sync: bool,
    has_press_looks: bool,
    has_hover_looks: bool,
}

impl LayoutTable {
    /// Create a layout table with [`BoxId::ROOT`] bound to [`NodeIdx::ROOT`].
    pub fn new() -> Self {
        let mut taffy = TaffyTree::new();
        taffy.disable_rounding();

        let (css_first_key, css_stride) =
            keys::range(keys::LAYOUT_CSS_STYLE).unwrap_or((keys::FIRST_KEY, 0));
        let css_defaults: Vec<f32> = (0..css_stride)
            .map(|offset| keys::default_value(css_first_key.saturating_add(offset as u16)))
            .collect();

        let root_taffy = taffy
            .new_leaf(Style::default())
            .unwrap_or_else(|_| taffy::NodeId::from(0u64));

        Self {
            taffy,
            css_first_key,
            css_stride,
            css_defaults,
            alive: vec![true],
            node: vec![NodeIdx::ROOT],
            taffy_node: vec![root_taffy],
            role: vec![CssRole::Artboard],
            css_slot_idx: vec![u32::MAX],
            flight_key: vec![0],
            haptic_prepare: vec![false],
            press_bg_color: vec![None],
            press_look: vec![PressLookState::default()],
            cursor_style: vec![None],
            hover_bg_color: vec![None],
            hover_opacity: vec![None],
            hover_color: vec![None],
            hover_border_color: vec![None],
            focus_ring_color: vec![None],
            hovered: vec![false],
            hovered_boxes: Vec::new(),
            hovered_scratch: Vec::new(),
            solved_rect: vec![LayoutRect::default()],
            solved_content_rect: vec![LayoutRect::default()],
            clip_content_box: vec![false],
            style_queued: vec![true],
            children_queued: vec![false],
            box_paints: vec![Vec::new()],
            box_corner_radii_px: vec![[0.0; 4]],
            box_link_corner_radius: vec![true],
            box_render_path: vec![None],
            box_path_dirty: vec![true],
            box_path_scratch: RawPath::default(),
            leaf_taffy: Vec::new(),
            leaf_solved_rect: Vec::new(),
            css_slab: Vec::new(),
            css_free_list: Vec::new(),
            dirty_styles: vec![BoxId::ROOT],
            dirty_children: Vec::new(),
            dirty_layout_nodes: Vec::new(),
            free_list: Vec::new(),
            children_scratch: Vec::new(),
            walk_scratch: Vec::new(),
            leaving_boxes: Vec::new(),
            flight_size_overrides: Vec::new(),
            flight_corner_overrides: Vec::new(),
            natural_sizes: CompactU64HashMap::new(),
            last_root_size: (f32::NAN, f32::NAN),
            layout_dirty: true,
            force_full_rect_sync: true,
            has_press_looks: false,
            has_hover_looks: false,
        }
    }

    /// Pre-reserve box SoA arrays, Taffy arena, leaf tables, and CSS slab space.
    pub fn reserve_boxes(&mut self, additional_boxes: usize, total_new_nodes: usize) {
        if self.taffy.total_node_count() <= 1 && additional_boxes > 16 {
            let cap = additional_boxes.saturating_mul(2).saturating_add(16);
            let mut taffy = TaffyTree::with_capacity(cap);
            taffy.disable_rounding();
            if let Ok(root_taffy) = taffy.new_leaf(Style::default()) {
                self.taffy = taffy;
                if let Some(slot) = self.taffy_node.get_mut(BoxId::ROOT.as_usize()) {
                    *slot = root_taffy;
                }
                self.mark_style_dirty(BoxId::ROOT);
            }
        }
        let needed = additional_boxes.saturating_sub(self.free_list.len());
        if needed > 0 {
            self.alive.reserve(needed);
            self.node.reserve(needed);
            self.taffy_node.reserve(needed);
            self.role.reserve(needed);
            self.css_slot_idx.reserve(needed);
            self.flight_key.reserve(needed);
            self.haptic_prepare.reserve(needed);
            self.press_bg_color.reserve(needed);
            self.press_look.reserve(needed);
            self.cursor_style.reserve(needed);
            self.hover_bg_color.reserve(needed);
            self.hover_opacity.reserve(needed);
            self.hover_color.reserve(needed);
            self.hover_border_color.reserve(needed);
            self.focus_ring_color.reserve(needed);
            self.hovered.reserve(needed);
            self.solved_rect.reserve(needed);
            self.solved_content_rect.reserve(needed);
            self.clip_content_box.reserve(needed);
            self.style_queued.reserve(needed);
            self.children_queued.reserve(needed);
            self.box_paints.reserve(needed);
            self.box_corner_radii_px.reserve(needed);
            self.box_link_corner_radius.reserve(needed);
            self.box_render_path.reserve(needed);
            self.box_path_dirty.reserve(needed);
        }
        let css_needed = additional_boxes.saturating_sub(self.css_free_list.len());
        if css_needed > 0 && self.css_stride > 0 {
            self.css_slab
                .reserve(css_needed.saturating_mul(self.css_stride));
        }
        if total_new_nodes > 0 {
            self.leaf_taffy.reserve(total_new_nodes);
            self.leaf_solved_rect.reserve(total_new_nodes);
        }
    }

    #[inline]
    pub fn is_alive(&self, id: BoxId) -> bool {
        id.is_some() && self.alive.get(id.as_usize()).copied().unwrap_or(false)
    }

    #[inline]
    pub fn has_css_style(&self, id: BoxId) -> bool {
        self.css_slot_idx
            .get(id.as_usize())
            .copied()
            .is_some_and(|slot| slot != u32::MAX)
    }

    #[inline]
    pub fn mark_layout_dirty(&mut self) {
        self.layout_dirty = true;
        self.force_full_rect_sync = true;
    }

    #[inline]
    pub fn solved_rect(&self, id: BoxId) -> LayoutRect {
        self.solved_rect
            .get(id.as_usize())
            .copied()
            .unwrap_or_default()
    }

    #[inline]
    pub fn solved_content_rect(&self, id: BoxId) -> LayoutRect {
        self.solved_content_rect
            .get(id.as_usize())
            .copied()
            .unwrap_or_default()
    }

    /// Whether overflow clipping on `id` should clip to its CSS content box
    /// (border + padding inset) rather than its padding box — used by responsive
    /// `<svg>` containers so `preserveAspectRatio="... slice"` never bleeds into padding.
    #[inline]
    pub fn clips_to_content_box(&self, id: BoxId) -> bool {
        self.clip_content_box
            .get(id.as_usize())
            .copied()
            .unwrap_or(false)
    }

    #[inline]
    pub fn set_clip_content_box(&mut self, id: BoxId, clip: bool) {
        if let Some(slot) = self.clip_content_box.get_mut(id.as_usize()) {
            *slot = clip;
        }
    }

    /// CSS content box (`border_box` inset by `solved_border` + `solved_padding`) in box-local coordinates.
    #[inline]
    pub fn box_content_box(&self, id: BoxId) -> Aabb {
        let c = self.solved_content_rect(id);
        Aabb::new(c.x, c.y, c.x + c.width, c.y + c.height)
    }

    /// Taffy-solved border widths `[top, right, bottom, left]` for `id`.
    pub fn solved_border(&self, id: BoxId) -> [f32; 4] {
        if !self.is_alive(id) {
            return [0.0; 4];
        }
        let Some(&tn) = self.taffy_node.get(id.as_usize()) else {
            return [0.0; 4];
        };
        self.taffy
            .layout(tn)
            .map(|l| [l.border.top, l.border.right, l.border.bottom, l.border.left])
            .unwrap_or([0.0; 4])
    }

    /// Taffy-solved scrollable overflow range `(scroll_width, scroll_height)` for `id`.
    pub fn solved_scroll_range(&self, id: BoxId) -> (f32, f32) {
        if !self.is_alive(id) {
            return (0.0, 0.0);
        }
        let Some(&tn) = self.taffy_node.get(id.as_usize()) else {
            return (0.0, 0.0);
        };
        self.taffy
            .layout(tn)
            .map(|l| (l.scroll_width(), l.scroll_height()))
            .unwrap_or((0.0, 0.0))
    }

    /// Taffy-solved padding `[top, right, bottom, left]` for `id`.
    pub fn solved_padding(&self, id: BoxId) -> [f32; 4] {
        if !self.is_alive(id) {
            return [0.0; 4];
        }
        let Some(&tn) = self.taffy_node.get(id.as_usize()) else {
            return [0.0; 4];
        };
        self.taffy
            .layout(tn)
            .map(|l| {
                [
                    l.padding.top,
                    l.padding.right,
                    l.padding.bottom,
                    l.padding.left,
                ]
            })
            .unwrap_or([0.0; 4])
    }

    /// Exact margin `(left, top)` in points when the box's Taffy style specifies
    /// an exact point length or `auto` (`0.0`), or `None` for percent / calc sides.
    pub fn exact_margin_left_top(&self, id: BoxId) -> (Option<f32>, Option<f32>) {
        use taffy::style::ExpandedLengthPercentageAuto as Margin;
        if !self.is_alive(id) {
            return (Some(0.0), Some(0.0));
        }
        let Some(&tn) = self.taffy_node.get(id.as_usize()) else {
            return (Some(0.0), Some(0.0));
        };
        let Ok(style) = self.taffy.style(tn) else {
            return (Some(0.0), Some(0.0));
        };
        let exact = |m: taffy::style::LengthPercentageAuto| match m.expand() {
            Margin::Length(points) => Some(points),
            Margin::Auto => Some(0.0),
            _ => None,
        };
        (exact(style.margin.left), exact(style.margin.top))
    }

    #[inline]
    pub fn flight_key(&self, id: BoxId) -> u32 {
        self.flight_key.get(id.as_usize()).copied().unwrap_or(0)
    }

    #[inline]
    pub fn haptic_prepare(&self, id: BoxId) -> bool {
        self.haptic_prepare
            .get(id.as_usize())
            .copied()
            .unwrap_or(false)
    }

    #[inline]
    pub fn press_bg_color(&self, id: BoxId) -> Option<u32> {
        self.press_bg_color.get(id.as_usize()).copied().flatten()
    }

    #[inline]
    pub fn press_opacity(&self, id: BoxId) -> Option<f32> {
        let v = self.css_slot_value(id, keys::PRESS_OPACITY);
        (v >= 0.0).then_some(v.clamp(0.0, 1.0))
    }

    #[inline]
    pub fn press_scale(&self, id: BoxId) -> Option<f32> {
        let v = self.css_slot_value(id, keys::PRESS_SCALE);
        (v > 0.0).then_some(v)
    }

    #[inline]
    pub fn has_press_look(&self, id: BoxId) -> bool {
        self.press_bg_color(id).is_some()
            || self.press_opacity(id).is_some()
            || self.press_scale(id).is_some()
    }

    /// Current `:active` pressed-look ease progress in `0.0..=1.0`.
    #[inline]
    pub fn press_amount(&self, id: BoxId) -> f32 {
        self.press_look.get(id.as_usize()).map_or(0.0, |s| s.amount)
    }

    #[inline]
    pub fn cursor_style(&self, id: BoxId) -> Option<CursorStyle> {
        self.cursor_style.get(id.as_usize()).copied().flatten()
    }

    #[inline]
    pub fn hover_bg_color(&self, id: BoxId) -> Option<u32> {
        self.hover_bg_color.get(id.as_usize()).copied().flatten()
    }

    #[inline]
    pub fn hover_opacity(&self, id: BoxId) -> Option<f32> {
        self.hover_opacity.get(id.as_usize()).copied().flatten()
    }

    #[inline]
    pub fn hover_color(&self, id: BoxId) -> Option<u32> {
        self.hover_color.get(id.as_usize()).copied().flatten()
    }

    #[inline]
    pub fn hover_border_color(&self, id: BoxId) -> Option<u32> {
        self.hover_border_color
            .get(id.as_usize())
            .copied()
            .flatten()
    }

    #[inline]
    pub fn focus_ring_color(&self, id: BoxId) -> Option<u32> {
        self.focus_ring_color.get(id.as_usize()).copied().flatten()
    }

    #[inline]
    pub fn has_hover_look(&self, id: BoxId) -> bool {
        self.hover_bg_color(id).is_some()
            || self.hover_opacity(id).is_some()
            || self.hover_color(id).is_some()
            || self.hover_border_color(id).is_some()
    }

    /// Whether the box has any synthetic engine paint (`:active` bg, `:hover` bg, or `:focus-visible` ring).
    #[inline]
    pub fn has_synthetic_box_paint(&self, id: BoxId) -> bool {
        self.press_bg_color(id).is_some()
            || self.hover_bg_color(id).is_some()
            || self.focus_ring_color(id).is_some()
    }

    #[inline]
    pub fn is_hovered(&self, id: BoxId) -> bool {
        self.hovered.get(id.as_usize()).copied().unwrap_or(false)
    }

    /// Update hovered box chain from `hit` up to the root box.
    ///
    /// Returns `true` only when a box whose hovered bit changed actually has a
    /// `:hover` visual override (keeping unstyled hover motion zero-redraw).
    pub fn set_hovered_chain(&mut self, tree: &TreeTable, hit: Option<NodeIdx>) -> bool {
        self.hovered_scratch.clear();
        if let Some(mut cur) = hit {
            while cur.is_some() {
                if tree.is_idx_alive(cur) && tree.kind(cur).is_layout_box() {
                    let bid = BoxId(tree.payload(cur));
                    if self.is_alive(bid) {
                        self.hovered_scratch.push(bid);
                    }
                }
                cur = tree.parent(cur);
            }
        }
        let mut visual_changed = false;
        for i in (0..self.hovered_boxes.len()).rev() {
            let Some(&prev_id) = self.hovered_boxes.get(i) else {
                continue;
            };
            if !self.hovered_scratch.contains(&prev_id) {
                if let Some(slot) = self.hovered.get_mut(prev_id.as_usize())
                    && *slot
                {
                    *slot = false;
                    if self.has_hover_look(prev_id) {
                        visual_changed = true;
                    }
                }
                self.hovered_boxes.swap_remove(i);
            }
        }
        for i in 0..self.hovered_scratch.len() {
            let Some(&next_id) = self.hovered_scratch.get(i) else {
                continue;
            };
            if let Some(slot) = self.hovered.get_mut(next_id.as_usize())
                && !*slot
            {
                *slot = true;
                self.hovered_boxes.push(next_id);
                if self.has_hover_look(next_id) {
                    visual_changed = true;
                }
            }
        }
        visual_changed
    }

    /// Resolve effective desktop cursor for the pointer target `hit`.
    pub fn effective_cursor(&self, tree: &TreeTable, hit: Option<NodeIdx>) -> CursorStyle {
        let Some(mut cur) = hit else {
            return CursorStyle::Default;
        };
        let mut saw_pressable = false;
        let mut saw_text_input = false;
        while cur.is_some() {
            if !tree.is_idx_alive(cur) {
                break;
            }
            let kind = tree.kind(cur);
            if kind == NodeKind::TextInput {
                saw_text_input = true;
            }
            if kind.is_layout_box() {
                let bid = BoxId(tree.payload(cur));
                if let Some(explicit) = self.cursor_style(bid) {
                    return explicit;
                }
                if tree.flags(cur).contains(NodeFlags::PRESSABLE) {
                    saw_pressable = true;
                }
            }
            cur = tree.parent(cur);
        }
        if saw_text_input {
            CursorStyle::Text
        } else if saw_pressable {
            CursorStyle::Pointer
        } else {
            CursorStyle::Default
        }
    }

    /// Nearest hovered ancestor box's `:hover` text `color` override for `node`, if any.
    pub fn effective_hover_text_color(&self, tree: &TreeTable, node: NodeIdx) -> Option<u32> {
        if !self.has_hover_looks {
            return None;
        }
        let mut cur = tree.parent(node);
        while cur.is_some() {
            if !tree.is_idx_alive(cur) {
                break;
            }
            if tree.kind(cur).is_layout_box() {
                let bid = BoxId(tree.payload(cur));
                if self.is_hovered(bid)
                    && let Some(c) = self.hover_color(bid)
                {
                    return Some(c);
                }
            }
            cur = tree.parent(cur);
        }
        None
    }

    /// Cumulative `:hover` opacity multiplier along `node` and its hovered box ancestors
    /// (excluding boxes currently in an active press look).
    pub fn effective_hover_opacity(&self, tree: &TreeTable, node: NodeIdx) -> f32 {
        if !self.has_hover_looks {
            return 1.0;
        }
        let mut mul = 1.0f32;
        let mut cur = node;
        while cur.is_some() {
            if !tree.is_idx_alive(cur) {
                break;
            }
            if tree.kind(cur).is_layout_box() {
                let bid = BoxId(tree.payload(cur));
                if self.is_hovered(bid)
                    && self.press_amount(bid) == 0.0
                    && let Some(ho) = self.hover_opacity(bid)
                {
                    mul *= ho;
                }
            }
            cur = tree.parent(cur);
        }
        mul.clamp(0.0, 1.0)
    }

    /// CSS padding box (`border_box` inset by `solved_border`) in box-local coordinates.
    #[inline]
    pub fn box_padding_box(&self, id: BoxId) -> Aabb {
        let rect = self.solved_rect(id);
        padding_box(
            Aabb::new(0.0, 0.0, rect.width, rect.height),
            self.solved_border(id),
        )
    }

    /// Sync `:active` press hold state for all boxes with pressed looks and
    /// advance their 120ms ease curves. Returns `true` while any box is still easing.
    pub fn advance_press_looks(
        &mut self,
        dt: f32,
        tree: &TreeTable,
        input: &InputTable,
        semantics: &crate::semantics::SemanticsTable,
    ) -> bool {
        if !self.has_press_looks {
            return false;
        }
        let pressed_node = input.pressed_node();
        let mut owes_time = false;
        let len = self.alive.len();
        for bi in 0..len {
            if !self.alive[bi] {
                continue;
            }
            let box_id = BoxId(bi as u32);
            if !self.has_press_look(box_id) {
                continue;
            }
            let owner = self.node[bi];
            let held = pressed_node == Some(owner)
                && tree.is_idx_alive(owner)
                && !tree.flags(owner).intersects(NodeFlags(
                    NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
                ))
                && !semantics.nearest_disabled(tree, owner);
            if let Some(state) = self.press_look.get_mut(bi) {
                state.set_held(held);
                state.advance(dt);
                if state.easing {
                    owes_time = true;
                }
            }
        }
        owes_time
    }

    #[inline]
    pub fn is_pressable(&self, id: BoxId) -> bool {
        self.css_slot_value(id, keys::PRESSABLE) > 0.5
    }

    /// Raw pressable mode from CSS `pressable`: `0` = none, `1` = tap, `2` = slider track.
    #[inline]
    pub fn pressable_mode(&self, id: BoxId) -> u8 {
        self.css_slot_value(id, keys::PRESSABLE).round().max(0.0) as u8
    }

    #[inline]
    pub fn is_slider(&self, id: BoxId) -> bool {
        self.pressable_mode(id) == 2
    }

    /// Host-reported intrinsic natural `(width, height)` for an island box, if set.
    #[inline]
    pub fn natural_size(&self, id: BoxId) -> Option<(f32, f32)> {
        self.natural_sizes.get(&id).copied()
    }

    /// Set or clear a host-reported intrinsic natural `(width, height)` for an
    /// island `LayoutBox`. Marks the Taffy node dirty and returns `true` when
    /// the stored natural size changed.
    pub fn set_box_natural_size(&mut self, id: BoxId, size: Option<(f32, f32)>) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        let prev = self.natural_sizes.get(&id).copied();
        let changed = match (prev, size) {
            (None, None) => false,
            (Some((pw, ph)), Some((nw, nh))) => {
                pw.to_bits() != nw.to_bits() || ph.to_bits() != nh.to_bits()
            }
            _ => true,
        };
        if !changed {
            return false;
        }
        match size {
            Some(s) => {
                self.natural_sizes.insert(id, s);
            }
            None => {
                self.natural_sizes.remove(&id);
            }
        }
        self.mark_box_measure_dirty(id);
        true
    }

    #[inline]
    pub fn is_css_hidden(&self, id: BoxId) -> bool {
        self.css_slot_value(id, keys::VISIBILITY) > 0.5
    }

    /// Explicit CSS `z-index` when `zIndexKind != 0` (`None` means `auto`).
    #[inline]
    pub fn z_index(&self, id: BoxId) -> Option<i32> {
        let kind = self.css_slot_value(id, keys::Z_INDEX_KIND) as u8;
        if kind == 0 {
            None
        } else {
            Some(self.css_slot_value(id, keys::Z_INDEX).round() as i32)
        }
    }

    /// Decode a CSS enum choice property identically to `CssValues::choice`
    /// (rounding in-range finite values and falling back to `default` otherwise).
    #[inline]
    fn css_enum_choice(&self, id: BoxId, key: u16) -> u8 {
        let value = self.css_slot_value(id, key);
        match keys::field(key) {
            Some(nux_kernels::css_layout::keys::Field::Enum { max, default }) => {
                if value.is_finite() && value >= 0.0 && value <= f32::from(max) {
                    value.round() as u8
                } else {
                    default
                }
            }
            _ => 0,
        }
    }

    /// Whether this box is CSS-positioned (`position: relative` or `position: absolute`).
    #[inline]
    pub fn is_positioned(&self, id: BoxId) -> bool {
        matches!(self.css_enum_choice(id, keys::POSITION), 1 | 2)
    }

    /// Whether this box is a CSS viewport (`position: viewport`, `docs/CSS_LAYOUT.md §4.4`).
    #[inline]
    pub fn is_viewport(&self, id: BoxId) -> bool {
        self.css_enum_choice(id, keys::POSITION) == 3
    }

    /// CSS `fadeOutside` mode (`0=in-screen, 1=outside-faded, 2=outside-own, 3=above-list`).
    #[inline]
    pub fn fade_outside(&self, id: BoxId) -> u8 {
        self.css_slot_value(id, keys::FADE_OUTSIDE) as u8
    }

    /// CSS `aboveRank` tie-breaker for `fadeOutside == 3` elements.
    #[inline]
    pub fn above_rank(&self, id: BoxId) -> f32 {
        self.css_slot_value(id, keys::ABOVE_RANK)
    }

    /// Build a rounded border-box `RawPath` expanded outward by `spread` (for `BoxShadow`).
    pub fn build_box_path_with_spread(&self, id: BoxId, spread: f32, out: &mut RawPath) {
        let rect = self.solved_rect(id);
        let radii = self.box_radii(id);
        out.rewind();
        add_rounded_rect(
            out,
            Aabb::new(-spread, -spread, rect.width + spread, rect.height + spread),
            radii,
        );
    }

    /// Allocate a 1:1 Taffy node for `node` with `role`, reusing freed slots.
    pub fn alloc_box(&mut self, node: NodeIdx, role: CssRole) -> BoxId {
        let tid = self
            .taffy
            .new_leaf_with_context(Style::default(), node)
            .unwrap_or_else(|_| taffy::NodeId::from(0u64));

        let id = if let Some(reused) = self.free_list.pop() {
            let i = reused.as_usize();
            if let Some(v) = self.alive.get_mut(i) {
                *v = true;
            }
            if let Some(v) = self.node.get_mut(i) {
                *v = node;
            }
            if let Some(v) = self.taffy_node.get_mut(i) {
                *v = tid;
            }
            if let Some(v) = self.role.get_mut(i) {
                *v = role;
            }
            if let Some(v) = self.css_slot_idx.get_mut(i) {
                *v = u32::MAX;
            }
            if let Some(v) = self.flight_key.get_mut(i) {
                *v = 0;
            }
            if let Some(v) = self.haptic_prepare.get_mut(i) {
                *v = false;
            }
            if let Some(v) = self.press_bg_color.get_mut(i) {
                *v = None;
            }
            if let Some(v) = self.press_look.get_mut(i) {
                *v = PressLookState::default();
            }
            if let Some(v) = self.cursor_style.get_mut(i) {
                *v = None;
            }
            if let Some(v) = self.hover_bg_color.get_mut(i) {
                *v = None;
            }
            if let Some(v) = self.hover_opacity.get_mut(i) {
                *v = None;
            }
            if let Some(v) = self.hover_color.get_mut(i) {
                *v = None;
            }
            if let Some(v) = self.hover_border_color.get_mut(i) {
                *v = None;
            }
            if let Some(v) = self.focus_ring_color.get_mut(i) {
                *v = None;
            }
            if let Some(v) = self.hovered.get_mut(i) {
                *v = false;
            }
            if let Some(v) = self.solved_rect.get_mut(i) {
                *v = LayoutRect::default();
            }
            if let Some(v) = self.solved_content_rect.get_mut(i) {
                *v = LayoutRect::default();
            }
            if let Some(v) = self.clip_content_box.get_mut(i) {
                *v = false;
            }
            if let Some(v) = self.style_queued.get_mut(i) {
                *v = false;
            }
            if let Some(v) = self.children_queued.get_mut(i) {
                *v = false;
            }
            if let Some(v) = self.box_paints.get_mut(i) {
                v.clear();
            }
            if let Some(v) = self.box_corner_radii_px.get_mut(i) {
                *v = [0.0; 4];
            }
            if let Some(v) = self.box_link_corner_radius.get_mut(i) {
                *v = true;
            }
            if let Some(v) = self.box_path_dirty.get_mut(i) {
                *v = true;
            }
            reused
        } else {
            let id = BoxId(self.alive.len() as u32);
            self.alive.push(true);
            self.node.push(node);
            self.taffy_node.push(tid);
            self.role.push(role);
            self.css_slot_idx.push(u32::MAX);
            self.flight_key.push(0);
            self.haptic_prepare.push(false);
            self.press_bg_color.push(None);
            self.press_look.push(PressLookState::default());
            self.cursor_style.push(None);
            self.hover_bg_color.push(None);
            self.hover_opacity.push(None);
            self.hover_color.push(None);
            self.hover_border_color.push(None);
            self.focus_ring_color.push(None);
            self.hovered.push(false);
            self.solved_rect.push(LayoutRect::default());
            self.solved_content_rect.push(LayoutRect::default());
            self.clip_content_box.push(false);
            self.style_queued.push(false);
            self.children_queued.push(false);
            self.box_paints.push(Vec::new());
            self.box_corner_radii_px.push([0.0; 4]);
            self.box_link_corner_radius.push(true);
            self.box_render_path.push(None);
            self.box_path_dirty.push(true);
            id
        };

        self.mark_style_dirty(id);
        id
    }

    /// Allocate a 1:1 Taffy leaf node for a `Text` or `Image` node.
    pub fn alloc_leaf(&mut self, node: NodeIdx) {
        let ni = node.as_usize();
        if ni >= self.leaf_taffy.len() {
            self.leaf_taffy.resize(ni + 1, None);
            self.leaf_solved_rect.resize(ni + 1, LayoutRect::default());
        }
        if let Some(old) = self.leaf_taffy[ni].take() {
            let _ = self.taffy.remove(old);
        }
        if let Ok(tid) = self.taffy.new_leaf_with_context(Style::default(), node) {
            self.leaf_taffy[ni] = Some(tid);
        }
        self.leaf_solved_rect[ni] = LayoutRect::default();
        self.dirty_layout_nodes.push(node);
        self.layout_dirty = true;
    }

    /// Mark a `Text` or `Image` leaf dirty in Taffy so its intrinsic measure re-runs.
    pub fn mark_leaf_dirty(&mut self, node: NodeIdx) {
        if let Some(Some(tid)) = self.leaf_taffy.get(node.as_usize()).copied() {
            let _ = self.taffy.mark_dirty(tid);
            self.dirty_layout_nodes.push(node);
            self.layout_dirty = true;
        }
    }

    /// Mark a box's Taffy node dirty so its leaf measure (e.g. replaced picture host) re-runs.
    pub fn mark_box_measure_dirty(&mut self, box_id: BoxId) {
        if self.is_alive(box_id)
            && let Some(&tid) = self.taffy_node.get(box_id.as_usize())
        {
            let _ = self.taffy.mark_dirty(tid);
            if let Some(&owner) = self.node.get(box_id.as_usize()) {
                self.dirty_layout_nodes.push(owner);
            }
            self.layout_dirty = true;
        }
    }

    /// Retire a `Text`, `Image`, `Video`, or `ScriptedLayout` Taffy leaf node
    /// and clear its cached solved rect so a later recycled `NodeIdx` (e.g.
    /// `ScriptedDrawable`, `ShaderDrawable`, `Model3d`, `Scene3d`) never inherits
    /// stale leaf dimensions.
    pub fn retire_leaf(&mut self, node: NodeIdx) {
        let ni = node.as_usize();
        if let Some(slot) = self.leaf_taffy.get_mut(ni)
            && let Some(tid) = slot.take()
        {
            let _ = self.taffy.remove(tid);
            self.layout_dirty = true;
        }
        if let Some(rect) = self.leaf_solved_rect.get_mut(ni) {
            *rect = LayoutRect::default();
        }
    }

    /// Solved layout rectangle for a `Text` or `Image` leaf node.
    #[inline]
    pub fn leaf_solved_rect(&self, node: NodeIdx) -> LayoutRect {
        self.leaf_solved_rect
            .get(node.as_usize())
            .copied()
            .unwrap_or_default()
    }

    pub fn attach_box_paint(&mut self, id: BoxId, paint_id: PaintId) {
        if let Some(paints) = self.box_paints.get_mut(id.as_usize()) {
            paints.push(paint_id);
        }
        if let Some(dirty) = self.box_path_dirty.get_mut(id.as_usize()) {
            *dirty = true;
        }
    }

    pub fn detach_box_paint(&mut self, id: BoxId, paint_id: PaintId) {
        if let Some(paints) = self.box_paints.get_mut(id.as_usize()) {
            paints.retain(|&p| p != paint_id);
        }
    }

    #[inline]
    pub fn box_paints(&self, id: BoxId) -> &[PaintId] {
        self.box_paints
            .get(id.as_usize())
            .map_or(&[], Vec::as_slice)
    }

    /// Set pixel corner radii `[tl, tr, br, bl]` on a box and mark its border path dirty.
    pub fn set_box_corner_radii_px(&mut self, id: BoxId, radii: [f32; 4]) {
        let bi = id.as_usize();
        if let Some(slot) = self.box_corner_radii_px.get_mut(bi)
            && *slot != radii
        {
            *slot = radii;
            if let Some(dirty) = self.box_path_dirty.get_mut(bi) {
                *dirty = true;
            }
        }
    }

    /// Apply a `LayoutComponentStyle` (type 420) corner-radius property (`639..=643`).
    pub fn set_layout_style_property(
        &mut self,
        id: BoxId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let bi = id.as_usize();
        if !self.is_alive(id) {
            return false;
        }
        match (property, value) {
            (639, BorrowedValue::Bool(link)) => {
                if let Some(slot) = self.box_link_corner_radius.get_mut(bi)
                    && *slot != link
                {
                    *slot = link;
                    if let Some(dirty) = self.box_path_dirty.get_mut(bi) {
                        *dirty = true;
                    }
                    return true;
                }
                false
            }
            (640 | 641 | 642 | 643, BorrowedValue::Number(n)) => {
                let idx = match property {
                    640 => 0, // TL
                    641 => 1, // TR
                    643 => 2, // BR
                    _ => 3,   // BL (642)
                };
                let val = if n.is_finite() { n.max(0.0) } else { 0.0 };
                if let Some(slot) = self.box_corner_radii_px.get_mut(bi)
                    && slot[idx].to_bits() != val.to_bits()
                {
                    slot[idx] = val;
                    if let Some(dirty) = self.box_path_dirty.get_mut(bi) {
                        *dirty = true;
                    }
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    /// Read a `LayoutComponentStyle` corner-radius property (`640..=643`).
    pub fn read_layout_style_number(&self, id: BoxId, property: u16) -> Option<f32> {
        if !self.is_alive(id) {
            return None;
        }
        let radii = self.box_corner_radii_px.get(id.as_usize()).copied()?;
        let linked = self
            .box_link_corner_radius
            .get(id.as_usize())
            .copied()
            .unwrap_or(true);
        let idx = match property {
            640 => 0,
            641 => {
                if linked {
                    0
                } else {
                    1
                }
            }
            643 => {
                if linked {
                    0
                } else {
                    2
                }
            }
            642 => {
                if linked {
                    0
                } else {
                    3
                }
            }
            _ => return None,
        };
        Some(radii[idx])
    }

    /// Read a CSS numeric slot value for `id` (falling back to the key's default).
    #[inline]
    fn css_slot_value(&self, id: BoxId, key: u16) -> f32 {
        let bi = id.as_usize();
        let slot_idx = self.css_slot_idx.get(bi).copied().unwrap_or(u32::MAX);
        if slot_idx == u32::MAX {
            return keys::default_value(key);
        }
        let Some(offset) = key.checked_sub(self.css_first_key) else {
            return keys::default_value(key);
        };
        let flat = (slot_idx as usize)
            .saturating_mul(self.css_stride)
            .saturating_add(usize::from(offset));
        self.css_slab
            .get(flat)
            .copied()
            .unwrap_or_else(|| keys::default_value(key))
    }

    /// Read a CSS numeric property for `id` (used by `PropertyTransition` start sampling).
    pub fn read_css_number(&self, id: BoxId, key: u16) -> Option<f32> {
        if !self.is_alive(id) {
            return None;
        }
        let offset = key.checked_sub(self.css_first_key)?;
        if usize::from(offset) >= self.css_stride {
            return None;
        }
        Some(self.css_slot_value(id, key))
    }

    /// Snapshot and freeze a box into `LeavingLayoutState` before detaching it
    /// from its parent's Taffy flow so remaining siblings reflow while this box
    /// animates out in place.
    pub fn enter_leaving(
        &mut self,
        node: NodeIdx,
        box_id: BoxId,
        parent_box: Option<BoxId>,
        width_keyed: bool,
        height_keyed: bool,
    ) {
        if !self.is_alive(box_id) || self.leaving_boxes.iter().any(|l| l.box_id == box_id) {
            return;
        }
        let rect = self.solved_rect(box_id);
        let parent_content = parent_box
            .map(|pb| {
                let c = self.solved_content_rect(pb);
                (c.width, c.height)
            })
            .unwrap_or((f32::NAN, f32::NAN));
        self.leaving_boxes.push(LeavingLayoutState {
            node,
            box_id,
            origin: (rect.x, rect.y),
            frozen_size: (rect.width, rect.height),
            parent_content,
            width_keyed,
            height_keyed,
        });
        if let Some(pb) = parent_box {
            self.mark_children_dirty(pb);
        }
        self.mark_style_dirty(box_id);
    }

    /// Read the frozen `LeavingLayoutState` for `box_id`, if leaving.
    pub fn leaving_state(&self, box_id: BoxId) -> Option<LeavingLayoutState> {
        self.leaving_boxes
            .iter()
            .find(|l| l.box_id == box_id)
            .copied()
    }

    /// Hold a Layout-mode `LiveFlight` box at `(width, height)` during flight.
    pub fn set_flight_size_override(&mut self, id: BoxId, width: f32, height: f32) {
        if !self.is_alive(id) {
            return;
        }
        if let Some(existing) = self
            .flight_size_overrides
            .iter_mut()
            .find(|(bid, _, _)| *bid == id)
        {
            if existing.1.to_bits() != width.to_bits() || existing.2.to_bits() != height.to_bits() {
                existing.1 = width;
                existing.2 = height;
                self.mark_style_dirty(id);
            }
        } else {
            self.flight_size_overrides.push((id, width, height));
            self.mark_style_dirty(id);
        }
    }

    pub fn clear_flight_size_override(&mut self, id: BoxId) {
        let prev = self.flight_size_overrides.len();
        self.flight_size_overrides.retain(|(bid, _, _)| *bid != id);
        if self.flight_size_overrides.len() != prev {
            self.mark_style_dirty(id);
        }
    }

    #[inline]
    pub fn has_flight_size_override(&self, id: BoxId) -> bool {
        self.flight_size_overrides
            .iter()
            .any(|(bid, _, _)| *bid == id)
    }

    /// Override physical corner radii `[tl, tr, br, bl]` for a flying box.
    pub fn set_flight_corner_override(&mut self, id: BoxId, corners: [f32; 4]) {
        if !self.is_alive(id) {
            return;
        }
        let changed = if let Some(existing) = self
            .flight_corner_overrides
            .iter_mut()
            .find(|(bid, _)| *bid == id)
        {
            let diff = existing.1 != corners;
            existing.1 = corners;
            diff
        } else {
            self.flight_corner_overrides.push((id, corners));
            true
        };
        if changed && let Some(dirty) = self.box_path_dirty.get_mut(id.as_usize()) {
            *dirty = true;
        }
    }

    pub fn clear_flight_corner_override(&mut self, id: BoxId) {
        let prev = self.flight_corner_overrides.len();
        self.flight_corner_overrides.retain(|(bid, _)| *bid != id);
        if self.flight_corner_overrides.len() != prev
            && let Some(dirty) = self.box_path_dirty.get_mut(id.as_usize())
        {
            *dirty = true;
        }
    }

    pub fn clear_flight_overrides(&mut self, id: BoxId) {
        self.clear_flight_size_override(id);
        self.clear_flight_corner_override(id);
    }

    /// Compute the CSS elliptical border radii for `id` at its solved border box size.
    pub fn box_radii(&self, id: BoxId) -> Radii {
        let rect = self.solved_rect(id);
        if !self.flight_corner_overrides.is_empty()
            && let Some(&(_, corners)) = self
                .flight_corner_overrides
                .iter()
                .find(|(bid, _)| *bid == id)
        {
            return border_radii(rect.width, rect.height, corners, [0.0; 4]);
        }
        let raw_points = self
            .box_corner_radii_px
            .get(id.as_usize())
            .copied()
            .unwrap_or([0.0; 4]);
        let linked = self
            .box_link_corner_radius
            .get(id.as_usize())
            .copied()
            .unwrap_or(true);
        let points = if linked {
            [raw_points[0]; 4]
        } else {
            raw_points
        };
        let percents = [
            self.css_slot_value(id, keys::RADIUS_TOP_LEFT_PERCENT),
            self.css_slot_value(id, keys::RADIUS_TOP_LEFT_PERCENT + 1),
            self.css_slot_value(id, keys::RADIUS_TOP_LEFT_PERCENT + 2),
            self.css_slot_value(id, keys::RADIUS_TOP_LEFT_PERCENT + 3),
        ];
        border_radii(rect.width, rect.height, points, percents)
    }

    /// Whether `id`'s CSS `overflow-x` and `overflow-y` clip children `(clip_x, clip_y)`.
    #[inline]
    pub fn box_overflow_axes(&self, id: BoxId) -> (bool, bool) {
        let ox = self.css_slot_value(id, keys::OVERFLOW_X) as u8;
        let oy = self.css_slot_value(id, keys::OVERFLOW_Y) as u8;
        // 0 = visible; 1 = clip, 2 = hidden, 3 = scroll, 4 = auto.
        // CSS Overflow 3: `hidden`, `scroll`, or `auto` on either axis establishes a
        // scroll container and computes `visible` on the other axis to `auto` (clips),
        // while `clip` remains independent per axis.
        if matches!(ox, 2..=4) || matches!(oy, 2..=4) {
            (true, true)
        } else {
            (ox != 0, oy != 0)
        }
    }

    /// Whether `id`'s computed CSS `overflow-x` and `overflow-y` permit user
    /// scrolling `(scroll_x, scroll_y)` (`scroll` or `auto`, including `visible`
    /// promoted to `auto` when the opposite axis is `hidden`, `scroll`, or
    /// `auto` per CSS Overflow 3).
    #[inline]
    pub fn box_scroll_axes(&self, id: BoxId) -> (bool, bool) {
        let ox = self.css_slot_value(id, keys::OVERFLOW_X) as u8;
        let oy = self.css_slot_value(id, keys::OVERFLOW_Y) as u8;
        let x_container = matches!(ox, 2..=4);
        let y_container = matches!(oy, 2..=4);
        let sx = matches!(ox, 3 | 4) || (ox == 0 && y_container);
        let sy = matches!(oy, 3 | 4) || (oy == 0 && x_container);
        (sx, sy)
    }

    /// Whether `id`'s computed CSS `overflow-x` or `overflow-y` establishes a
    /// scroll container (`hidden`, `scroll`, or `auto` — not `visible` or `clip`).
    #[inline]
    pub fn box_is_scroll_container(&self, id: BoxId) -> bool {
        let ox = self.css_slot_value(id, keys::OVERFLOW_X) as u8;
        let oy = self.css_slot_value(id, keys::OVERFLOW_Y) as u8;
        matches!(ox, 2..=4) || matches!(oy, 2..=4)
    }

    /// Whether `id`'s CSS `overflow-x` or `overflow-y` clips its children.
    pub fn box_clips_overflow(&self, id: BoxId) -> bool {
        let (cx, cy) = self.box_overflow_axes(id);
        cx || cy
    }

    /// Ensure the cached border-box `RenderPath` for `id` is up to date (O(1) when clean).
    pub fn ensure_box_render_path(&mut self, id: BoxId, factory: &mut dyn Factory) {
        let bi = id.as_usize();
        if !self.is_alive(id) {
            return;
        }
        let dirty = self.box_path_dirty.get(bi).copied().unwrap_or(true);
        let needs_alloc = self.box_render_path.get(bi).is_some_and(Option::is_none);
        if dirty || needs_alloc {
            let rect = self.solved_rect(id);
            let radii = self.box_radii(id);
            self.box_path_scratch.rewind();
            add_rounded_rect(
                &mut self.box_path_scratch,
                Aabb::new(0.0, 0.0, rect.width, rect.height),
                radii,
            );
            let Some(slot) = self.box_render_path.get_mut(bi) else {
                return;
            };
            let rp = slot.get_or_insert_with(|| factory.make_empty_render_path());
            rp.rewind();
            rp.fill_rule(FillRule::NonZero);
            rp.add_raw_path(self.box_path_scratch.as_render_path_ref());
            if let Some(flag) = self.box_path_dirty.get_mut(bi) {
                *flag = false;
            }
        }
    }

    #[inline]
    pub fn box_render_path(&self, id: BoxId) -> Option<&dyn RenderPath> {
        self.box_render_path.get(id.as_usize())?.as_deref()
    }

    /// Attach an inline `LayoutCssStyle` slot block to `id` (idempotent).
    pub fn attach_css_style(&mut self, id: BoxId) {
        if !self.is_alive(id) || self.has_css_style(id) {
            return;
        }
        let slot_idx = if let Some(reused) = self.css_free_list.pop() {
            let start = (reused as usize).saturating_mul(self.css_stride);
            let end = start.saturating_add(self.css_stride);
            if let Some(slice) = self.css_slab.get_mut(start..end) {
                slice.copy_from_slice(&self.css_defaults);
            }
            reused
        } else {
            let idx = (self.css_slab.len() / self.css_stride.max(1)) as u32;
            self.css_slab.extend_from_slice(&self.css_defaults);
            idx
        };
        if let Some(slot) = self.css_slot_idx.get_mut(id.as_usize()) {
            *slot = slot_idx;
        }
        self.mark_style_dirty(id);
    }

    /// Write a `LayoutCssStyle` property directly into `id`'s inline CSS slab.
    ///
    /// Returns `true` if the stored value changed.
    pub fn set_css_property(&mut self, id: BoxId, key: u16, value: BorrowedValue<'_>) -> bool {
        if !self.is_alive(id) {
            return false;
        }
        if !self.has_css_style(id) {
            self.attach_css_style(id);
        }
        let bi = id.as_usize();
        if key == keys::FLIGHT_KEY {
            if let BorrowedValue::Unsigned(v) = value
                && let Some(slot) = self.flight_key.get_mut(bi)
                && *slot != v
            {
                *slot = v;
                return true;
            }
            return false;
        }
        if key == keys::HAPTIC_PREPARE {
            if let BorrowedValue::Bool(v) = value
                && let Some(slot) = self.haptic_prepare.get_mut(bi)
                && *slot != v
            {
                *slot = v;
                return true;
            }
            return false;
        }
        if key == keys::PRESS_BACKGROUND_COLOR {
            if let BorrowedValue::Color(v) = value
                && let Some(slot) = self.press_bg_color.get_mut(bi)
                && *slot != Some(v)
            {
                *slot = Some(v);
                self.has_press_looks = true;
                return true;
            }
            return false;
        }
        if key == PROP_APP_CURSOR_STYLE {
            if let BorrowedValue::Text(s) = value {
                let parsed = CursorStyle::from_css_keyword(s);
                if let Some(slot) = self.cursor_style.get_mut(bi)
                    && *slot != parsed
                {
                    *slot = parsed;
                    return true;
                }
            }
            return false;
        }
        if key == PROP_APP_HOVER_BACKGROUND_COLOR {
            if let BorrowedValue::Color(v) = value {
                let next = (v != 0).then_some(v);
                if let Some(slot) = self.hover_bg_color.get_mut(bi)
                    && *slot != next
                {
                    *slot = next;
                    if next.is_some() {
                        self.has_hover_looks = true;
                    }
                    return true;
                }
            }
            return false;
        }
        if key == PROP_APP_HOVER_OPACITY {
            if let BorrowedValue::Number(v) = value {
                let next = (v.is_finite() && v >= 0.0).then_some(v.clamp(0.0, 1.0));
                if let Some(slot) = self.hover_opacity.get_mut(bi)
                    && *slot != next
                {
                    *slot = next;
                    if next.is_some() {
                        self.has_hover_looks = true;
                    }
                    return true;
                }
            }
            return false;
        }
        if key == PROP_APP_HOVER_COLOR {
            if let BorrowedValue::Color(v) = value {
                let next = (v != 0).then_some(v);
                if let Some(slot) = self.hover_color.get_mut(bi)
                    && *slot != next
                {
                    *slot = next;
                    if next.is_some() {
                        self.has_hover_looks = true;
                    }
                    return true;
                }
            }
            return false;
        }
        if key == PROP_APP_HOVER_BORDER_COLOR {
            if let BorrowedValue::Color(v) = value {
                let next = (v != 0).then_some(v);
                if let Some(slot) = self.hover_border_color.get_mut(bi)
                    && *slot != next
                {
                    *slot = next;
                    if next.is_some() {
                        self.has_hover_looks = true;
                    }
                    return true;
                }
            }
            return false;
        }
        if key == PROP_APP_FOCUS_RING_COLOR {
            if let BorrowedValue::Color(v) = value {
                let next = (v != 0).then_some(v);
                if let Some(slot) = self.focus_ring_color.get_mut(bi)
                    && *slot != next
                {
                    *slot = next;
                    return true;
                }
            }
            return false;
        }
        if key == PROP_APP_FLEX_WRAP {
            if let BorrowedValue::Text(s) = value {
                let code = match s {
                    "wrap" => 1u32,
                    "wrap-reverse" => 2u32,
                    _ => 0u32,
                };
                return self.set_css_property(id, keys::FLEX_WRAP, BorrowedValue::Unsigned(code));
            }
            return false;
        }
        if key == PROP_APP_ALIGN_CONTENT {
            if let BorrowedValue::Text(s) = value {
                let code = match s {
                    "start" => 1u32,
                    "end" => 2u32,
                    "flex-start" => 3u32,
                    "flex-end" => 4u32,
                    "center" => 5u32,
                    "stretch" => 6u32,
                    "space-between" => 7u32,
                    "space-evenly" => 8u32,
                    "space-around" => 9u32,
                    _ => 0u32,
                };
                return self.set_css_property(id, keys::ALIGN_CONTENT, BorrowedValue::Unsigned(code));
            }
            return false;
        }
        if matches!(
            key,
            PROP_APP_HATCH_NAME
                | PROP_APP_POPOVER_MODE
                | PROP_APP_POPOVER_TARGET
                | PROP_APP_COMMAND_FOR
                | PROP_APP_COMMAND_NAME
                | PROP_APP_FONT_VARIANT_NUMERIC
                | PROP_APP_BACKDROP_BLUR
        ) {
            return false;
        }

        let Some(offset) = key.checked_sub(self.css_first_key) else {
            return false;
        };
        let offset = usize::from(offset);
        if offset >= self.css_stride
            || keys::owner(key).is_none_or(|(owner, _)| owner != keys::LAYOUT_CSS_STYLE)
            || keys::field(key).is_none()
        {
            return false;
        }

        let numeric = match value {
            BorrowedValue::Number(v) => v,
            BorrowedValue::Unsigned(v) => v as f32,
            BorrowedValue::Bool(v) => {
                if v {
                    1.0
                } else {
                    0.0
                }
            }
            _ => return false,
        };

        let slot_idx = self.css_slot_idx.get(bi).copied().unwrap_or(u32::MAX);
        if slot_idx == u32::MAX {
            return false;
        }
        let flat = (slot_idx as usize)
            .saturating_mul(self.css_stride)
            .saturating_add(offset);
        if let Some(cell) = self.css_slab.get_mut(flat)
            && cell.to_bits() != numeric.to_bits()
        {
            *cell = numeric;
            if matches!(key, keys::PRESS_OPACITY | keys::PRESS_SCALE) && numeric >= 0.0 {
                self.has_press_looks = true;
            }
            if (keys::RADIUS_TOP_LEFT_PERCENT..keys::RADIUS_TOP_LEFT_PERCENT + 4).contains(&key)
                && let Some(dirty) = self.box_path_dirty.get_mut(bi)
            {
                *dirty = true;
            }
            if keys::reaches_layout(key) {
                self.mark_style_dirty(id);
            }
            return true;
        }
        false
    }

    #[inline]
    pub fn mark_style_dirty(&mut self, id: BoxId) {
        if !self.is_alive(id) {
            return;
        }
        let i = id.as_usize();
        if let Some(queued) = self.style_queued.get_mut(i)
            && !*queued
        {
            *queued = true;
            self.dirty_styles.push(id);
        }
        self.layout_dirty = true;
    }

    #[inline]
    pub fn mark_children_dirty(&mut self, id: BoxId) {
        if !self.is_alive(id) {
            return;
        }
        let i = id.as_usize();
        if let Some(queued) = self.children_queued.get_mut(i)
            && !*queued
        {
            *queued = true;
            self.dirty_children.push(id);
        }
        self.layout_dirty = true;
    }

    /// Retire a box and its persistent Taffy node in O(1).
    pub fn retire_box(&mut self, id: BoxId) {
        if !self.is_alive(id) || id == BoxId::ROOT {
            return;
        }
        let i = id.as_usize();
        if let Some(v) = self.alive.get_mut(i) {
            *v = false;
        }
        if let Some(&tid) = self.taffy_node.get(i) {
            let _ = self.taffy.remove(tid);
        }
        if let Some(slot) = self.css_slot_idx.get_mut(i)
            && *slot != u32::MAX
        {
            self.css_free_list.push(*slot);
            *slot = u32::MAX;
        }
        if let Some(v) = self.style_queued.get_mut(i) {
            *v = false;
        }
        if let Some(v) = self.clip_content_box.get_mut(i) {
            *v = false;
        }
        if let Some(v) = self.children_queued.get_mut(i) {
            *v = false;
        }
        if let Some(v) = self.box_paints.get_mut(i) {
            v.clear();
        }
        if let Some(v) = self.box_path_dirty.get_mut(i) {
            *v = true;
        }
        if let Some(v) = self.hovered.get_mut(i) {
            *v = false;
        }
        self.hovered_boxes.retain(|&bid| bid != id);
        self.leaving_boxes.retain(|l| l.box_id != id);
        self.flight_size_overrides.retain(|(bid, _, _)| *bid != id);
        self.flight_corner_overrides.retain(|(bid, _)| *bid != id);
        self.natural_sizes.remove(&id);
        self.free_list.push(id);
        self.layout_dirty = true;
    }

    /// Incrementally sync dirty styles & children to Taffy, run Taffy layout with
    /// intrinsic `Text`/`Image` leaf measurement, and write changed `(x, y)`
    /// locations directly into [`TransformTable`].
    #[allow(clippy::too_many_arguments)]
    pub fn solve(
        &mut self,
        tree: &mut TreeTable,
        transforms: &mut TransformTable,
        texts: &mut TextTable,
        media: &mut MediaTable,
        videos: &mut VideoTable,
        scripts: &mut ScriptTable,
        input: &InputTable,
    ) -> LayoutSolveStats {
        let root_w = transforms
            .width
            .get(NodeIdx::ROOT.as_usize())
            .copied()
            .unwrap_or(0.0);
        let root_h = transforms
            .height
            .get(NodeIdx::ROOT.as_usize())
            .copied()
            .unwrap_or(0.0);

        let root_size_changed = self.last_root_size.0.to_bits() != root_w.to_bits()
            || self.last_root_size.1.to_bits() != root_h.to_bits();

        if root_size_changed {
            self.mark_style_dirty(BoxId::ROOT);
        }

        if !self.layout_dirty && !root_size_changed {
            return LayoutSolveStats::default();
        }

        let mut stats = LayoutSolveStats::default();
        let has_pictures = !media.is_empty() || !videos.is_empty();

        // 1. Push ONLY dirty styles to Taffy.
        let mut idx = 0usize;
        while idx < self.dirty_styles.len() {
            let Some(&box_id) = self.dirty_styles.get(idx) else {
                break;
            };
            idx = idx.saturating_add(1);
            let bi = box_id.as_usize();
            if let Some(q) = self.style_queued.get_mut(bi) {
                *q = false;
            }
            if !self.is_alive(box_id) {
                continue;
            }
            let Some(&tid) = self.taffy_node.get(bi) else {
                continue;
            };
            let Some(&owner_node) = self.node.get(bi) else {
                continue;
            };
            tree.mark_layout_subtree_dirty(owner_node);
            let mut style = self.build_taffy_style(tree, box_id, root_w, root_h);
            if has_pictures && single_picture_child(tree, owner_node).is_some() {
                style.item_is_replaced = true;
            }
            let _ = self.taffy.set_style(tid, style);
            stats.styles_synced = stats.styles_synced.saturating_add(1);
        }
        self.dirty_styles.clear();

        // 2. Push ONLY dirty containers' direct box children to Taffy.
        let mut cidx = 0usize;
        while cidx < self.dirty_children.len() {
            let Some(&box_id) = self.dirty_children.get(cidx) else {
                break;
            };
            cidx = cidx.saturating_add(1);
            let bi = box_id.as_usize();
            if let Some(q) = self.children_queued.get_mut(bi) {
                *q = false;
            }
            if !self.is_alive(box_id) {
                continue;
            }
            let Some(&tid) = self.taffy_node.get(bi) else {
                continue;
            };
            let Some(&owner_node) = self.node.get(bi) else {
                continue;
            };
            tree.mark_layout_subtree_dirty(owner_node);

            let is_pic_host = has_pictures && single_picture_child(tree, owner_node).is_some();
            if let Ok(existing) = self.taffy.style(tid)
                && existing.item_is_replaced != is_pic_host
            {
                let mut style = self.build_taffy_style(tree, box_id, root_w, root_h);
                style.item_is_replaced = is_pic_host;
                let _ = self.taffy.set_style(tid, style);
                stats.styles_synced = stats.styles_synced.saturating_add(1);
            }

            self.children_scratch.clear();
            if !is_pic_host {
                let mut child = tree.first_child(owner_node);
                while child.is_some() {
                    if !tree
                        .flags(child)
                        .intersects(NodeFlags(NodeFlags::LEAVING.0 | NodeFlags::ASLEEP.0))
                    {
                        match tree.kind(child) {
                            NodeKind::Box => {
                                let child_box = BoxId(tree.payload(child));
                                if self.is_alive(child_box)
                                    && let Some(&child_tid) =
                                        self.taffy_node.get(child_box.as_usize())
                                {
                                    self.children_scratch.push(child_tid);
                                }
                            }
                            NodeKind::Text
                            | NodeKind::TextInput
                            | NodeKind::Image
                            | NodeKind::Video
                            | NodeKind::ScriptedLayout => {
                                if let Some(Some(leaf_tid)) =
                                    self.leaf_taffy.get(child.as_usize()).copied()
                                {
                                    self.children_scratch.push(leaf_tid);
                                }
                            }
                            _ => {}
                        }
                    }
                    child = tree.next_sibling(child);
                }
            }
            let _ = self.taffy.set_children(tid, &self.children_scratch);
            stats.children_synced = stats.children_synced.saturating_add(1);
        }
        self.dirty_children.clear();
        for i in 0..self.dirty_layout_nodes.len() {
            let node = self.dirty_layout_nodes[i];
            if tree.is_idx_alive(node) {
                tree.mark_layout_subtree_dirty(node);
            }
        }
        self.dirty_layout_nodes.clear();

        // 3. Solve layout (Taffy's built-in cache skips clean sibling subtrees).
        let Some(&root_tid) = self.taffy_node.get(BoxId::ROOT.as_usize()) else {
            return stats;
        };
        let available = Size {
            width: if root_w.is_finite() && root_w > 0.0 {
                AvailableSpace::Definite(root_w)
            } else {
                AvailableSpace::MaxContent
            },
            height: if root_h.is_finite() && root_h > 0.0 {
                AvailableSpace::Definite(root_h)
            } else {
                AvailableSpace::MaxContent
            },
        };
        // Keep a single concrete closure type across root + leaving-box solves so
        // Taffy's layout engine and leaf solver are each monomorphized once.
        #[allow(clippy::too_many_arguments)]
        fn solve_taffy_subtree(
            taffy: &mut TaffyTree<NodeIdx>,
            natural_sizes: &CompactU64HashMap<BoxId, (f32, f32)>,
            tree: &TreeTable,
            texts: &mut TextTable,
            media: &MediaTable,
            videos: &VideoTable,
            input: &InputTable,
            scripts: &mut ScriptTable,
            tid: taffy::NodeId,
            available: Size<AvailableSpace>,
            check_pictures: bool,
            measure_interactive: bool,
        ) {
            enum LeafMeasure<'a> {
                Zero,
                Natural(f32, f32),
                Scripted(ScriptId, &'a mut ScriptTable),
                Text(TextId, &'a mut TextTable),
                TextInput(Option<TextStyleId>, String, &'a mut TextTable),
            }

            let _ = taffy.compute_layout_with_measure(
                tid,
                available,
                |inputs, _tid, node_ctx, style| {
                    let measure = match node_ctx {
                        None => LeafMeasure::Zero,
                        Some(&mut node) => match tree.kind(node) {
                            NodeKind::Box => {
                                if check_pictures
                                    && let Some(pic) = single_picture_child(tree, node)
                                {
                                    match tree.kind(pic) {
                                        NodeKind::Image => {
                                            return LayoutOutput::from_outer_size(
                                                media.measure_for_taffy(
                                                    ImageId(tree.payload(pic)),
                                                    style,
                                                    inputs,
                                                ),
                                            );
                                        }
                                        NodeKind::Video => {
                                            return LayoutOutput::from_outer_size(
                                                videos.measure_for_taffy(
                                                    VideoId(tree.payload(pic)),
                                                    style,
                                                    inputs,
                                                ),
                                            );
                                        }
                                        _ => LeafMeasure::Zero,
                                    }
                                } else if let Some(&(nw, nh)) =
                                    natural_sizes.get(&BoxId(tree.payload(node)))
                                {
                                    LeafMeasure::Natural(nw, nh)
                                } else {
                                    LeafMeasure::Zero
                                }
                            }
                            NodeKind::Image => {
                                return LayoutOutput::from_outer_size(media.measure_for_taffy(
                                    ImageId(tree.payload(node)),
                                    style,
                                    inputs,
                                ));
                            }
                            NodeKind::Video => {
                                return LayoutOutput::from_outer_size(videos.measure_for_taffy(
                                    VideoId(tree.payload(node)),
                                    style,
                                    inputs,
                                ));
                            }
                            NodeKind::ScriptedLayout if measure_interactive => {
                                LeafMeasure::Scripted(ScriptId(tree.payload(node)), scripts)
                            }
                            NodeKind::Text => LeafMeasure::Text(TextId(tree.payload(node)), texts),
                            NodeKind::TextInput if measure_interactive => {
                                let ti_id = TextInputId(tree.payload(node));
                                let style_id = tree.children(node).find_map(|c| {
                                    (tree.kind(c) == NodeKind::TextStyle)
                                        .then(|| TextStyleId(tree.payload(c)))
                                });
                                let display_text =
                                    input.text_input(ti_id).map_or_else(String::new, |ti| {
                                        if ti.obscured {
                                            "•".repeat(ti.text.chars().count())
                                        } else {
                                            ti.text.clone()
                                        }
                                    });
                                LeafMeasure::TextInput(style_id, display_text, texts)
                            }
                            _ => LeafMeasure::Zero,
                        },
                    };
                    taffy::compute_leaf_layout(
                        inputs,
                        style,
                        |_, _| 0.0,
                        |known, avail| match measure {
                            LeafMeasure::Zero => Size::ZERO,
                            LeafMeasure::Natural(nw, nh) => Size {
                                width: known.width.unwrap_or(nw),
                                height: known.height.unwrap_or(nh),
                            },
                            LeafMeasure::Scripted(sid, scripts) => {
                                let max_w = known.width.unwrap_or_else(|| match avail.width {
                                    AvailableSpace::Definite(v) => v,
                                    _ => f32::INFINITY,
                                });
                                let max_h = known.height.unwrap_or_else(|| match avail.height {
                                    AvailableSpace::Definite(v) => v,
                                    _ => f32::INFINITY,
                                });
                                let (w, h) = scripts
                                    .measure_layout(sid, max_w, max_h)
                                    .unwrap_or((0.0, 0.0));
                                Size {
                                    width: w,
                                    height: h,
                                }
                            }
                            LeafMeasure::Text(text_id, texts) => {
                                texts.measure_for_taffy(text_id, known, avail)
                            }
                            LeafMeasure::TextInput(style_id, display_text, texts) => {
                                texts.measure_text_input_for_taffy(style_id, &display_text, known)
                            }
                        },
                    )
                },
            );
        }

        solve_taffy_subtree(
            &mut self.taffy,
            &self.natural_sizes,
            tree,
            texts,
            media,
            videos,
            input,
            scripts,
            root_tid,
            available,
            has_pictures,
            true,
        );
        stats.taffy_ran = true;
        self.last_root_size = (root_w, root_h);
        self.layout_dirty = false;

        // 3b. Solve any outermost leaving boxes standalone (zero cost when empty).
        if !self.leaving_boxes.is_empty() {
            for li in 0..self.leaving_boxes.len() {
                let leaving = self.leaving_boxes[li];
                if !self.is_alive(leaving.box_id) || !tree.is_idx_alive(leaving.node) {
                    continue;
                }
                let Some(&tid) = self.taffy_node.get(leaving.box_id.as_usize()) else {
                    continue;
                };
                let avail = Size {
                    width: if leaving.parent_content.0.is_finite() && leaving.parent_content.0 > 0.0
                    {
                        AvailableSpace::Definite(leaving.parent_content.0)
                    } else {
                        AvailableSpace::MaxContent
                    },
                    height: if leaving.parent_content.1.is_finite()
                        && leaving.parent_content.1 > 0.0
                    {
                        AvailableSpace::Definite(leaving.parent_content.1)
                    } else {
                        AvailableSpace::MaxContent
                    },
                };
                solve_taffy_subtree(
                    &mut self.taffy,
                    &self.natural_sizes,
                    tree,
                    texts,
                    media,
                    videos,
                    input,
                    scripts,
                    tid,
                    avail,
                    true,
                    false,
                );
            }
        }

        // 4. Write back solved rects; only mark TransformTable dirty where (x, y) moved,
        // and prune subtrees whose box size did not change and had no dirty descendants.
        let full_sync = self.force_full_rect_sync || root_size_changed;
        self.force_full_rect_sync = false;
        self.walk_scratch.clear();
        self.walk_scratch.push(NodeIdx::ROOT);
        while let Some(node) = self.walk_scratch.pop() {
            let flags = tree.flags(node);
            if flags.intersects(NodeFlags::ASLEEP)
                || flags.intersects(NodeFlags::COLLAPSED)
                || flags.intersects(NodeFlags::LEAVING)
            {
                continue;
            }
            let had_layout_subtree = if let Some(slot) = tree.dirty.get_mut(node.as_usize()) {
                let had = slot.contains(DirtyBits::LAYOUT_SUBTREE);
                slot.remove(DirtyBits::LAYOUT_SUBTREE);
                had
            } else {
                false
            };
            let kind = tree.kind(node);
            if kind.is_layout_box() {
                let box_id = BoxId(tree.payload(node));
                let bi = box_id.as_usize();
                let mut size_changed = false;
                if self.is_alive(box_id)
                    && let Some(&tid) = self.taffy_node.get(bi)
                    && let Ok(layout) = self.taffy.layout(tid)
                {
                    let new_rect = LayoutRect {
                        x: layout.location.x,
                        y: layout.location.y,
                        width: layout.size.width,
                        height: layout.size.height,
                    };
                    let prev = self.solved_rect.get(bi).copied().unwrap_or_default();
                    if prev.x.to_bits() != new_rect.x.to_bits()
                        || prev.y.to_bits() != new_rect.y.to_bits()
                        || prev.width.to_bits() != new_rect.width.to_bits()
                        || prev.height.to_bits() != new_rect.height.to_bits()
                    {
                        if prev.width.to_bits() != new_rect.width.to_bits()
                            || prev.height.to_bits() != new_rect.height.to_bits()
                        {
                            size_changed = true;
                            if let Some(dirty) = self.box_path_dirty.get_mut(bi) {
                                *dirty = true;
                            }
                            let ni = node.as_usize();
                            if let Some(w_slot) = transforms.width.get_mut(ni) {
                                *w_slot = new_rect.width;
                            }
                            if let Some(h_slot) = transforms.height.get_mut(ni) {
                                *h_slot = new_rect.height;
                            }
                            let has_pivot = transforms.origin_x.get(ni).copied().unwrap_or(0.0)
                                != 0.0
                                || transforms.origin_y.get(ni).copied().unwrap_or(0.0) != 0.0;
                            let has_rs = transforms.rotation.get(ni).copied().unwrap_or(0.0) != 0.0
                                || transforms.scale_x.get(ni).copied().unwrap_or(1.0) != 1.0
                                || transforms.scale_y.get(ni).copied().unwrap_or(1.0) != 1.0;
                            if has_pivot && has_rs {
                                tree.mark_dirty(node, DirtyBits::LOCAL_TRANSFORM);
                            }
                        }
                        if let Some(slot) = self.solved_rect.get_mut(bi) {
                            *slot = new_rect;
                        }
                        stats.rects_changed = stats.rects_changed.saturating_add(1);

                        // Root artboard stays at origin (0, 0); child boxes apply solved (x, y).
                        if node != NodeIdx::ROOT
                            && (prev.x.to_bits() != new_rect.x.to_bits()
                                || prev.y.to_bits() != new_rect.y.to_bits())
                        {
                            let ni = node.as_usize();
                            if let Some(lx) = transforms.layout_x.get_mut(ni) {
                                *lx = new_rect.x;
                            }
                            if let Some(ly) = transforms.layout_y.get_mut(ni) {
                                *ly = new_rect.y;
                            }
                            tree.mark_dirty(node, DirtyBits::WORLD_TRANSFORM);
                        }
                    }
                    let new_content_rect = LayoutRect {
                        x: layout.padding.left + layout.border.left,
                        y: layout.padding.top + layout.border.top,
                        width: (layout.size.width
                            - layout.padding.left
                            - layout.padding.right
                            - layout.border.left
                            - layout.border.right)
                            .max(0.0),
                        height: (layout.size.height
                            - layout.padding.top
                            - layout.padding.bottom
                            - layout.border.top
                            - layout.border.bottom)
                            .max(0.0),
                    };
                    if let Some(slot) = self.solved_content_rect.get_mut(bi)
                        && (slot.x.to_bits() != new_content_rect.x.to_bits()
                            || slot.y.to_bits() != new_content_rect.y.to_bits()
                            || slot.width.to_bits() != new_content_rect.width.to_bits()
                            || slot.height.to_bits() != new_content_rect.height.to_bits())
                    {
                        *slot = new_content_rect;
                    }
                }

                let pic_child = if has_pictures {
                    single_picture_child(tree, node)
                } else {
                    None
                };
                if let Some(pic) = pic_child {
                    let c_rect = self.solved_content_rect(box_id);
                    let pi = pic.as_usize();
                    let prev_pic = self.leaf_solved_rect.get(pi).copied().unwrap_or_default();
                    if prev_pic.x.to_bits() != c_rect.x.to_bits()
                        || prev_pic.y.to_bits() != c_rect.y.to_bits()
                        || prev_pic.width.to_bits() != c_rect.width.to_bits()
                        || prev_pic.height.to_bits() != c_rect.height.to_bits()
                    {
                        if let Some(slot) = self.leaf_solved_rect.get_mut(pi) {
                            *slot = c_rect;
                        }
                        if let Some(lx) = transforms.layout_x.get_mut(pi) {
                            *lx = c_rect.x;
                        }
                        if let Some(ly) = transforms.layout_y.get_mut(pi) {
                            *ly = c_rect.y;
                        }
                        tree.mark_dirty(pic, DirtyBits::WORLD_TRANSFORM);
                        match tree.kind(pic) {
                            NodeKind::Image => {
                                media.set_solved_size(
                                    ImageId(tree.payload(pic)),
                                    c_rect.width,
                                    c_rect.height,
                                );
                            }
                            NodeKind::Video => {
                                videos.set_solved_size(
                                    VideoId(tree.payload(pic)),
                                    c_rect.width,
                                    c_rect.height,
                                );
                            }
                            _ => {}
                        }
                    }
                } else if full_sync || had_layout_subtree || size_changed {
                    let mut child = tree.last_child(node);
                    while child.is_some() {
                        if matches!(
                            tree.kind(child),
                            NodeKind::Box
                                | NodeKind::Text
                                | NodeKind::TextInput
                                | NodeKind::Image
                                | NodeKind::Video
                                | NodeKind::ScriptedLayout
                        ) {
                            self.walk_scratch.push(child);
                        }
                        child = tree.prev_sibling(child);
                    }
                }
            } else if matches!(
                kind,
                NodeKind::Text
                    | NodeKind::TextInput
                    | NodeKind::Image
                    | NodeKind::Video
                    | NodeKind::ScriptedLayout
            ) {
                let ni = node.as_usize();
                if let Some(Some(tid)) = self.leaf_taffy.get(ni).copied()
                    && let Ok(layout) = self.taffy.layout(tid)
                {
                    let new_rect = LayoutRect {
                        x: layout.location.x,
                        y: layout.location.y,
                        width: layout.size.width,
                        height: layout.size.height,
                    };
                    let prev = self.leaf_solved_rect.get(ni).copied().unwrap_or_default();
                    if prev.x.to_bits() != new_rect.x.to_bits()
                        || prev.y.to_bits() != new_rect.y.to_bits()
                        || prev.width.to_bits() != new_rect.width.to_bits()
                        || prev.height.to_bits() != new_rect.height.to_bits()
                    {
                        if let Some(slot) = self.leaf_solved_rect.get_mut(ni) {
                            *slot = new_rect;
                        }
                        if prev.x.to_bits() != new_rect.x.to_bits()
                            || prev.y.to_bits() != new_rect.y.to_bits()
                        {
                            if let Some(lx) = transforms.layout_x.get_mut(ni) {
                                *lx = new_rect.x;
                            }
                            if let Some(ly) = transforms.layout_y.get_mut(ni) {
                                *ly = new_rect.y;
                            }
                            tree.mark_dirty(node, DirtyBits::WORLD_TRANSFORM);
                        }
                        match kind {
                            NodeKind::Text => {
                                texts.set_solved_size(
                                    TextId(tree.payload(node)),
                                    new_rect.width,
                                    new_rect.height,
                                );
                            }
                            NodeKind::Image => {
                                media.set_solved_size(
                                    ImageId(tree.payload(node)),
                                    new_rect.width,
                                    new_rect.height,
                                );
                            }
                            NodeKind::Video => {
                                videos.set_solved_size(
                                    VideoId(tree.payload(node)),
                                    new_rect.width,
                                    new_rect.height,
                                );
                            }
                            NodeKind::ScriptedLayout => {
                                scripts.notify_resize(
                                    ScriptId(tree.payload(node)),
                                    new_rect.width,
                                    new_rect.height,
                                );
                            }
                            _ => {}
                        }
                        stats.rects_changed = stats.rects_changed.saturating_add(1);
                    }
                }
            }
        }

        // 4b. Write back solved rects for outermost leaving boxes (keeping frozen parent origin).
        if !self.leaving_boxes.is_empty() {
            for li in 0..self.leaving_boxes.len() {
                let leaving = self.leaving_boxes[li];
                if !self.is_alive(leaving.box_id) || !tree.is_idx_alive(leaving.node) {
                    continue;
                }
                self.walk_scratch.clear();
                self.walk_scratch.push(leaving.node);
                while let Some(node) = self.walk_scratch.pop() {
                    let flags = tree.flags(node);
                    if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED)
                    {
                        continue;
                    }
                    let is_leaving_root = node == leaving.node;
                    let kind = tree.kind(node);
                    if kind.is_layout_box() {
                        let box_id = BoxId(tree.payload(node));
                        let bi = box_id.as_usize();
                        if self.is_alive(box_id)
                            && let Some(&tid) = self.taffy_node.get(bi)
                            && let Ok(layout) = self.taffy.layout(tid)
                        {
                            let (x, y) = if is_leaving_root {
                                leaving.origin
                            } else {
                                (layout.location.x, layout.location.y)
                            };
                            let new_rect = LayoutRect {
                                x,
                                y,
                                width: layout.size.width,
                                height: layout.size.height,
                            };
                            let prev = self.solved_rect.get(bi).copied().unwrap_or_default();
                            if prev.x.to_bits() != new_rect.x.to_bits()
                                || prev.y.to_bits() != new_rect.y.to_bits()
                                || prev.width.to_bits() != new_rect.width.to_bits()
                                || prev.height.to_bits() != new_rect.height.to_bits()
                            {
                                if (prev.width.to_bits() != new_rect.width.to_bits()
                                    || prev.height.to_bits() != new_rect.height.to_bits())
                                    && let Some(dirty) = self.box_path_dirty.get_mut(bi)
                                {
                                    *dirty = true;
                                }
                                if let Some(slot) = self.solved_rect.get_mut(bi) {
                                    *slot = new_rect;
                                }
                                let ni = node.as_usize();
                                if let Some(lx) = transforms.layout_x.get_mut(ni) {
                                    *lx = new_rect.x;
                                }
                                if let Some(ly) = transforms.layout_y.get_mut(ni) {
                                    *ly = new_rect.y;
                                }
                                tree.mark_dirty(node, DirtyBits::WORLD_TRANSFORM);
                                stats.rects_changed = stats.rects_changed.saturating_add(1);
                            }
                        }
                        let mut child = tree.last_child(node);
                        while child.is_some() {
                            if matches!(
                                tree.kind(child),
                                NodeKind::Box | NodeKind::Text | NodeKind::Image
                            ) {
                                self.walk_scratch.push(child);
                            }
                            child = tree.prev_sibling(child);
                        }
                    } else if matches!(kind, NodeKind::Text | NodeKind::Image) {
                        let ni = node.as_usize();
                        if let Some(Some(tid)) = self.leaf_taffy.get(ni).copied()
                            && let Ok(layout) = self.taffy.layout(tid)
                        {
                            let new_rect = LayoutRect {
                                x: layout.location.x,
                                y: layout.location.y,
                                width: layout.size.width,
                                height: layout.size.height,
                            };
                            if let Some(slot) = self.leaf_solved_rect.get_mut(ni) {
                                *slot = new_rect;
                            }
                            if let Some(lx) = transforms.layout_x.get_mut(ni) {
                                *lx = new_rect.x;
                            }
                            if let Some(ly) = transforms.layout_y.get_mut(ni) {
                                *ly = new_rect.y;
                            }
                            tree.mark_dirty(node, DirtyBits::WORLD_TRANSFORM);
                            if kind == NodeKind::Text {
                                texts.set_solved_size(
                                    TextId(tree.payload(node)),
                                    new_rect.width,
                                    new_rect.height,
                                );
                            } else {
                                media.set_solved_size(
                                    ImageId(tree.payload(node)),
                                    new_rect.width,
                                    new_rect.height,
                                );
                            }
                        }
                    }
                }
            }
        }

        stats
    }

    fn build_taffy_style(&self, tree: &TreeTable, id: BoxId, root_w: f32, root_h: f32) -> Style {
        let mut style = Style::default();
        let bi = id.as_usize();
        let role = self.role.get(bi).copied().unwrap_or(CssRole::Box);

        if role == CssRole::Artboard {
            style.box_sizing = taffy::BoxSizing::BorderBox;
            style.display = taffy::Display::Block;
            if root_w.is_finite() && root_w > 0.0 {
                style.size.width = Dimension::length(root_w);
            }
            if root_h.is_finite() && root_h > 0.0 {
                style.size.height = Dimension::length(root_h);
            }
        }

        let slot_idx = self.css_slot_idx.get(bi).copied().unwrap_or(u32::MAX);
        if slot_idx != u32::MAX {
            let start = (slot_idx as usize).saturating_mul(self.css_stride);
            let end = start.saturating_add(self.css_stride);
            if let Some(values_slice) = self.css_slab.get(start..end) {
                let values = CssValues {
                    first: self.css_first_key,
                    values: values_slice,
                };
                css_style::apply(values, &mut style, role, true);
            }
            if let Some(&owner_node) = self.node.get(bi) {
                if tree.flags(owner_node).intersects(NodeFlags::HAS_SCROLL) {
                    style.scroll_content = true;
                }
                if style.overflow.x == taffy::Overflow::Scroll
                    || style.overflow.y == taffy::Overflow::Scroll
                {
                    for axis in [&mut style.overflow.x, &mut style.overflow.y] {
                        *axis = match *axis {
                            taffy::Overflow::Visible => taffy::Overflow::Scroll,
                            taffy::Overflow::Clip => taffy::Overflow::Hidden,
                            other => other,
                        };
                    }
                }
            }
        }
        // Hold frozen size on non-keyed axes for standalone leaving roots.
        if !self.leaving_boxes.is_empty()
            && let Some(leaving) = self.leaving_boxes.iter().find(|l| l.box_id == id)
        {
            if !leaving.width_keyed && leaving.frozen_size.0.is_finite() {
                style.size.width = Dimension::length(leaving.frozen_size.0);
            }
            if !leaving.height_keyed && leaving.frozen_size.1.is_finite() {
                style.size.height = Dimension::length(leaving.frozen_size.1);
            }
        }
        // Hold Layout-mode flight size override when flying in place.
        if !self.flight_size_overrides.is_empty()
            && let Some(&(_, fw, fh)) = self
                .flight_size_overrides
                .iter()
                .find(|(bid, _, _)| *bid == id)
        {
            style.size.width = Dimension::length(fw);
            style.size.height = Dimension::length(fh);
        }
        style
    }
}

impl Default for LayoutTable {
    fn default() -> Self {
        Self::new()
    }
}

/// If `owner` is a non-root layout box whose sole active layout child is a
/// single `Image` or `Video` node, returns that picture node so the box acts
/// as a CSS replaced-element host (`resolve_replaced_size`).
fn single_picture_child(tree: &TreeTable, owner: NodeIdx) -> Option<NodeIdx> {
    if owner == NodeIdx::ROOT || tree.kind(owner) != NodeKind::Box {
        return None;
    }
    let mut found: Option<NodeIdx> = None;
    let mut child = tree.first_child(owner);
    while child.is_some() {
        if !tree
            .flags(child)
            .intersects(NodeFlags(NodeFlags::LEAVING.0 | NodeFlags::ASLEEP.0))
        {
            match tree.kind(child) {
                NodeKind::Image | NodeKind::Video => {
                    if found.is_some() {
                        return None;
                    }
                    found = Some(child);
                }
                NodeKind::Box | NodeKind::Text | NodeKind::ScriptedLayout => {
                    return None;
                }
                _ => {}
            }
        }
        child = tree.next_sibling(child);
    }
    found
}
