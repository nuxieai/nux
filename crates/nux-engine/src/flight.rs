//! Flat Data-Oriented Design live-move & Magic Move flight table (`FlightTable`).
//!
//! Stores:
//! - `LiveFlight` (62003), `LiveStep` (62001), and `LiveStepUnit` (62002) records.
//! - Active native in-place surface flights (`BeginFlights` / `EndFlights`), driven
//!   by the 4-barrier frame protocol (Size -> Layout -> Pose -> Settle).
//! - Carried `Move` / `flightKey` (61108) damped-spring Magic Move flights that glide
//!   moved or cross-batched boxes smoothly from their pre-commit world rect to their
//!   newly solved world rect.
//!
//! Zero per-frame cost when no flights are active (`!has_active()`).

use std::collections::HashMap;
use std::rc::Rc;

use nux_kernels::math::{mat2d::Mat2D, vec2d::Vec2D};
use nux_render_api::ColorInt;

use crate::compact_map::CompactU64HashMap;
use crate::draw_order::DrawOrder;
use crate::id::{BoxId, NodeId, NodeIdx};
use crate::layout::LayoutTable;
use crate::motion::InterpolatorDef;
use crate::nxcb::BorrowedValue;
use crate::shader::ShaderTable;
use crate::transform::TransformTable;
use crate::tree::{DirtyBits, NodeFlags, NodeKind, TreeTable};

pub const TYPE_LIVE_STEP: u16 = 62001;
pub const TYPE_LIVE_STEP_UNIT: u16 = 62002;
pub const TYPE_LIVE_FLIGHT: u16 = 62003;

pub const PROP_LIVE_STEP_NAME: u16 = 62006;
pub const PROP_LIVE_STEP_FROM_ARTBOARD: u16 = 62007;
pub const PROP_LIVE_STEP_TO_ARTBOARD: u16 = 62008;
pub const PROP_LIVE_STEP_FLIGHT_ANIM_ID: u16 = 62030;

pub const PROP_LIVE_UNIT_INCOMING_KEY: u16 = 62009;
pub const PROP_LIVE_UNIT_OUTGOING_KEY: u16 = 62010;
pub const PROP_LIVE_UNIT_INCOMING_FLIGHT_KEY: u16 = 62011;
pub const PROP_LIVE_UNIT_OUTGOING_FLIGHT_KEY: u16 = 62012;
pub const PROP_LIVE_UNIT_ZOOM: u16 = 62026;
pub const PROP_LIVE_UNIT_TRANSFERS: u16 = 62029;

pub const PROP_LIVE_FLIGHT_KEY: u16 = 62031;
pub const PROP_LIVE_FLIGHT_SIZE_MODE: u16 = 62032;
pub const PROP_LIVE_FLIGHT_PROGRESS: u16 = 62033;
pub const PROP_LIVE_FLIGHT_PATH_X: u16 = 62034;
pub const PROP_LIVE_FLIGHT_PATH_Y: u16 = 62035;
pub const PROP_LIVE_FLIGHT_FADE: u16 = 62036;
pub const PROP_LIVE_FLIGHT_CORNER_TL: u16 = 62037;
pub const PROP_LIVE_FLIGHT_CORNER_TR: u16 = 62038;
pub const PROP_LIVE_FLIGHT_CORNER_BR: u16 = 62039;
pub const PROP_LIVE_FLIGHT_CORNER_BL: u16 = 62040;
pub const PROP_LIVE_FLIGHT_SHADOW_ALPHA: u16 = 62041;
pub const PROP_LIVE_FLIGHT_SHADOW_RED: u16 = 62042;
pub const PROP_LIVE_FLIGHT_SHADOW_GREEN: u16 = 62043;
pub const PROP_LIVE_FLIGHT_SHADOW_BLUE: u16 = 62044;
pub const PROP_LIVE_FLIGHT_SHADOW_BLUR: u16 = 62045;
pub const PROP_LIVE_FLIGHT_SHADOW_OFFSET_X: u16 = 62046;
pub const PROP_LIVE_FLIGHT_SHADOW_OFFSET_Y: u16 = 62047;
pub const PROP_LIVE_FLIGHT_FILTER_BLUR: u16 = 62048;
pub const PROP_LIVE_FLIGHT_BACKDROP_BLUR: u16 = 62049;

/// World-space bounding box snapshot used by surface flights and carried `Move` flights.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WorldRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub opacity: f32,
}

/// Authored `LiveFlight` (62003) control record.
#[derive(Clone, Debug)]
pub struct LiveFlightRecord {
    pub alive: bool,
    pub node: NodeIdx,
    pub key: u32,
    /// `0` = Scale mode, `1` = Layout mode.
    pub size_mode: u32,
    pub progress: f32,
    pub path_x: f32,
    pub path_y: f32,
    pub fade: f32,
    pub corners: [f32; 4],
    pub shadow_alpha: f32,
    pub shadow_red: f32,
    pub shadow_green: f32,
    pub shadow_blue: f32,
    pub shadow_blur: f32,
    pub shadow_offset_x: f32,
    pub shadow_offset_y: f32,
    pub filter_blur: f32,
    pub backdrop_blur: f32,
}

impl LiveFlightRecord {
    fn new(node: NodeIdx) -> Self {
        Self {
            alive: true,
            node,
            key: 0,
            size_mode: 0,
            progress: 0.0,
            path_x: 0.0,
            path_y: 0.0,
            fade: 1.0,
            corners: [-1.0; 4],
            shadow_alpha: -1.0,
            shadow_red: 0.0,
            shadow_green: 0.0,
            shadow_blue: 0.0,
            shadow_blur: 0.0,
            shadow_offset_x: 0.0,
            shadow_offset_y: 0.0,
            filter_blur: -1.0,
            backdrop_blur: -1.0,
        }
    }

    #[inline]
    pub fn active_filter_blur(&self) -> Option<f32> {
        (self.filter_blur.is_finite() && self.filter_blur >= 0.0).then_some(self.filter_blur)
    }

    #[inline]
    pub fn active_backdrop_blur(&self) -> Option<f32> {
        (self.backdrop_blur.is_finite() && self.backdrop_blur >= 0.0).then_some(self.backdrop_blur)
    }

    #[inline]
    pub fn active_corners(&self) -> Option<[f32; 4]> {
        if self.corners.iter().all(|c| c.is_finite() && *c >= 0.0) {
            Some(self.corners)
        } else {
            None
        }
    }

    #[inline]
    pub fn active_shadow(&self) -> Option<FlightShadowOverride> {
        if self.shadow_alpha.is_finite() && self.shadow_alpha >= 0.0 {
            let a = (self.shadow_alpha.clamp(0.0, 1.0) * 255.0).round() as u32;
            let r = self.shadow_red.clamp(0.0, 255.0).round() as u32;
            let g = self.shadow_green.clamp(0.0, 255.0).round() as u32;
            let b = self.shadow_blue.clamp(0.0, 255.0).round() as u32;
            Some(FlightShadowOverride {
                color: (a << 24) | (r << 16) | (g << 8) | b,
                blur: self.shadow_blur.max(0.0),
                offset_x: self.shadow_offset_x,
                offset_y: self.shadow_offset_y,
            })
        } else {
            None
        }
    }
}

/// Authored `LiveStep` (62001) record.
#[derive(Clone, Debug)]
pub struct LiveStepRecord {
    pub alive: bool,
    pub node: NodeIdx,
    pub name: String,
    pub from_artboard: String,
    pub to_artboard: String,
    pub flight_animation_id: u32,
}

/// Authored `LiveStepUnit` (62002) record.
#[derive(Clone, Debug)]
pub struct LiveStepUnitRecord {
    pub alive: bool,
    pub node: NodeIdx,
    pub step_node: NodeIdx,
    pub incoming_unit_key: u32,
    pub outgoing_unit_key: u32,
    pub incoming_flight_key: u32,
    pub outgoing_flight_key: u32,
    pub zoom: u32,
    pub transfers: bool,
}

/// Active outer-shadow override emitted by a flying `LiveFlight` (`shadowAlpha >= 0`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightShadowOverride {
    pub color: ColorInt,
    pub blur: f32,
    pub offset_x: f32,
    pub offset_y: f32,
}

/// Per-element visual override active during a live flight (read by `DrawOrder`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlightRenderOverride {
    pub opacity: Option<f32>,
    pub shadow: Option<FlightShadowOverride>,
    pub filter_blur: Option<f32>,
    pub backdrop_blur: Option<f32>,
}

/// Resolved input descriptor for starting an in-place surface flight (`BeginFlights`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResolvedSurfaceFlight {
    pub record_slot: u32,
    pub element: NodeIdx,
    pub from: NodeIdx,
    pub to: NodeIdx,
    pub anchor: NodeIdx,
    pub from_row_root: Option<NodeIdx>,
    pub to_row_root: Option<NodeIdx>,
}

/// Canonical CSS stacking layer key used for exact paint-layer comparisons
/// across `Move` snapshots without violating `Eq` on [`PreMoveAnchor`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PaintLayerKey {
    /// `0` = negative z-index, `1` = in-flow, `2` = z-level 0 / positive z-index,
    /// `3` = above-list (`fadeOutside == 3`).
    pub layer: u8,
    pub z_index: i32,
    /// `f32::to_bits` of `above_rank` when `layer == 3` (`0.0f32.to_bits()` otherwise).
    pub above_rank_bits: u32,
}

impl PaintLayerKey {
    #[inline]
    pub fn new(layer: u8, z_index: i32, above_rank: f32) -> Self {
        let bits = if layer == 3 && above_rank != 0.0 {
            above_rank.to_bits()
        } else {
            0.0f32.to_bits()
        };
        Self {
            layer,
            z_index,
            above_rank_bits: bits,
        }
    }

    #[inline]
    pub fn cmp_layer(&self, other: &Self) -> std::cmp::Ordering {
        self.layer
            .cmp(&other.layer)
            .then(self.z_index.cmp(&other.z_index))
            .then_with(|| {
                if self.layer == 3 {
                    f32::from_bits(self.above_rank_bits)
                        .total_cmp(&f32::from_bits(other.above_rank_bits))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
    }
}

/// Compact pre-move CSS isolation class recorded per node in [`DepartedRowSnapshot`]
/// so Case-B validation can reconstruct any predecessor's exact pre-move effective
/// layer even if an ancestor's clipping or isolation changes after `Move`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapIsolation {
    /// Non-isolating static box (collects only in-flow `layer == 1`).
    None,
    /// Non-isolating positioned `z:auto` box (collects `layer == 1` and `(2, z == 0)`).
    PositionedAuto,
    /// Clipping non-viewport box without `ShaderEffect` (collects `layer != 3`).
    ClipAllowsAbove,
    /// Stacking context, `position: viewport`, or active `ShaderEffect` (collects all layers).
    Full,
}

/// Immutable CSS paint-order snapshot of a departed row captured once before
/// the first cross-row `CommandRecord::Move` detaches a carried node from it.
///
/// Shared via `Rc` across every node moved out of the same row in a frame so
/// batch transfers stay `O(N_row)` in both time and memory. Generational
/// [`NodeId`]s prevent recycled `TreeTable` slots from aliasing dropped nodes.
#[derive(Debug, PartialEq, Eq)]
pub struct DepartedRowSnapshot {
    /// Generational ID of the snapshot root (`departed_row` or `NodeIdx::ROOT`
    /// when a moved node escaped an unisolated row).
    pub scope_root_id: NodeId,
    /// Monotonic generation within the frame so `sort_bucket` can compare two
    /// anchors captured across an intervening snapshot invalidation.
    pub snapshot_gen: u32,
    /// Paintable nodes that painted in `scope_root_id`, in exact CSS paint order.
    pub order: Vec<NodeId>,
    /// Immediate CSS stacking key captured for each node in `order` (same index)
    /// so Case-B resolution can detect post-`Move` layer drops and raises.
    pub paint_keys: Vec<PaintLayerKey>,
    /// Immediate parent `NodeIdx` captured for each node in `order` (same index).
    pub parents: Vec<NodeIdx>,
    /// Pre-move CSS isolation class captured for each node in `order` (same index).
    pub isolations: Vec<SnapIsolation>,
    /// Map from `NodeIdx` to its index in `order` for `O(1)` rank lookup.
    pub rank_of: nux_render_api::compact_hash_map::CompactU64HashMap<NodeIdx, usize>,
}

/// Pre-move CSS paint slot captured right before a cross-row `CommandRecord::Move`
/// detaches a carried node from its departed row (`upper_row`).
///
/// Used by `LiftedFlightPlan::build` (Case B) when a vacated `transferable`
/// component flies back (`Half::Exited`, `from == to`) so the lifted node
/// stays anchored at its exact departed CSS paint slot inside `upper_row`
/// rather than hopping after departing overlays.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreMoveAnchor {
    /// Generational ID of the departed row root (`upper_row`).
    pub departed_row_id: NodeId,
    /// Generational ID of the immediate parent that owned the moved element
    /// right before `Move` (used to preserve parent-before-child ordering when
    /// an ancestor container is itself hoisted/lifted).
    pub parent_id: NodeId,
    /// Generational ID of the nearest enclosing ancestor that collected the
    /// moved element's CSS paint layer before `Move` (or `NodeIdx::ROOT` when
    /// it escaped an unisolated row).
    pub paint_host_id: NodeId,
    /// Exact index of the moved node in `snapshot.order`, providing a strict
    /// total pre-move order across all nodes vacated from the same snapshot.
    pub departed_rank: usize,
    /// Effective CSS stacking key with which the moved node participated inside
    /// `paint_host_id` before `Move`.
    pub host_key: PaintLayerKey,
    /// Effective CSS stacking key with which the moved node reached
    /// `departed_row_id`'s boundary before `Move`.
    pub row_boundary_key: PaintLayerKey,
    /// Shared linear paint-order snapshot of either `departed_row_id` or
    /// `NodeIdx::ROOT` (when the moved node escaped an unisolated `departed_row`).
    pub snapshot: Rc<DepartedRowSnapshot>,
}

/// Metadata for an active lifted surface flight used by `DrawOrder` to anchor
/// paint order onto the upper row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiftedSurfaceFlight {
    pub element: NodeIdx,
    pub from: NodeIdx,
    pub to: NodeIdx,
    pub anchor: NodeIdx,
    pub from_row_root: Option<NodeIdx>,
    pub to_row_root: Option<NodeIdx>,
    pub pre_move_slot: Option<PreMoveAnchor>,
}

#[derive(Clone, Debug)]
struct ActiveSurfaceFlight {
    record_slot: u32,
    element: NodeIdx,
    from: NodeIdx,
    to: NodeIdx,
    anchor: NodeIdx,
    from_row_root: Option<NodeIdx>,
    to_row_root: Option<NodeIdx>,
    pre_move_slot: Option<PreMoveAnchor>,
    last_from: WorldRect,
    last_to: WorldRect,
    from_override: Option<WorldRect>,
    live_end: Option<WorldRect>,
    has_from: bool,
    has_to: bool,
    currently_lifted: bool,
    render_override: FlightRenderOverride,
}

/// Damped-spring Magic Move flight carried across `Move` / `flightKey` edits.
#[derive(Clone, Copy, Debug)]
struct KeyedSpringFlight {
    node: NodeIdx,
    from_rect: WorldRect,
    elapsed: f32,
    duration: f32,
    spring: InterpolatorDef,
}

/// Flat table owning `LiveFlight`, `LiveStep`, `LiveStepUnit`, active surface
/// flights, and keyed spring flights.
pub struct FlightTable {
    records: Vec<LiveFlightRecord>,
    free_records: Vec<u32>,
    steps: Vec<LiveStepRecord>,
    free_steps: Vec<u32>,
    units: Vec<LiveStepUnitRecord>,
    free_units: Vec<u32>,
    active_surface: Vec<ActiveSurfaceFlight>,
    active_keyed: Vec<KeyedSpringFlight>,
    completed_keyed: Vec<NodeIdx>,
    render_overrides: CompactU64HashMap<NodeIdx, FlightRenderOverride>,
    /// Pre-move resting world rectangles captured right before `CommandRecord::Move`
    /// reparents a live node (used when a carried `transferable` component flies
    /// back from a vacated leaving row via `BeginFlights` with `from == to`).
    recently_moved: CompactU64HashMap<NodeIdx, WorldRect>,
    /// Pre-move CSS paint-order anchors captured right before a cross-row
    /// `CommandRecord::Move` detaches a live node from its departed row.
    recently_moved_slots: CompactU64HashMap<NodeIdx, PreMoveAnchor>,
    /// Per-frame shared paint-order snapshots keyed by scope root (`departed_row`
    /// or `NodeIdx::ROOT`) so multiple transfers out of the same row compute CSS
    /// paint order only once.
    departed_row_snapshots: CompactU64HashMap<NodeIdx, Rc<DepartedRowSnapshot>>,
    /// Per-frame cached row isolation flags `(collects_z0, collects_nonzero, collects_above)`
    /// keyed by departed row root so batch transfers skip repeated child shader scans.
    departed_row_isolation: CompactU64HashMap<NodeIdx, (bool, bool, bool)>,
    /// Monotonic snapshot generation counter within the current frame.
    snapshot_gen_counter: u32,
    /// Live lifted poses preserved when `on_node_dropped` prunes an active flight
    /// whose sibling endpoint or row root was dropped in the same frame before an
    /// interrupting `BeginFlights` replaces the lift (so `f.element` keeps its
    /// exact mid-flight departure pose regardless of Drop/Move command order).
    interrupted_by_drop: CompactU64HashMap<NodeIdx, WorldRect>,
}

impl FlightTable {
    pub fn new() -> Self {
        Self {
            records: Vec::new(),
            free_records: Vec::new(),
            steps: Vec::new(),
            free_steps: Vec::new(),
            units: Vec::new(),
            free_units: Vec::new(),
            active_surface: Vec::new(),
            active_keyed: Vec::new(),
            completed_keyed: Vec::new(),
            render_overrides: CompactU64HashMap::new(),
            recently_moved: CompactU64HashMap::new(),
            recently_moved_slots: CompactU64HashMap::new(),
            departed_row_snapshots: CompactU64HashMap::new(),
            departed_row_isolation: CompactU64HashMap::new(),
            snapshot_gen_counter: 0,
            interrupted_by_drop: CompactU64HashMap::new(),
        }
    }

    #[inline]
    pub fn has_active(&self) -> bool {
        !self.active_surface.is_empty() || !self.active_keyed.is_empty()
    }

    #[inline]
    pub fn active_surface_count(&self) -> usize {
        self.active_surface.len()
    }

    #[inline]
    pub fn active_keyed_count(&self) -> usize {
        self.active_keyed.len()
    }

    #[cfg(test)]
    #[inline]
    pub(crate) fn recently_moved_slot_count(&self) -> usize {
        self.recently_moved_slots.len()
    }

    /// Drain nodes whose keyed spring flight completed since the last step.
    pub fn drain_completed_keyed(&mut self, out: &mut Vec<NodeIdx>) {
        out.append(&mut self.completed_keyed);
    }

    /// Whether `node` is currently lifted by an active in-place surface flight.
    #[inline]
    pub fn is_surface_lifted(&self, node: NodeIdx) -> bool {
        self.active_surface
            .iter()
            .any(|f| f.currently_lifted && f.element == node)
    }

    /// Surface-flight status for `node`:
    /// - `None`: `node` is not the element of any active surface flight.
    /// - `Some(true)`: `node` has an active surface flight and is currently lifted.
    /// - `Some(false)`: `node` has an active surface flight that could not lift.
    #[inline]
    pub fn surface_flight_state(&self, node: NodeIdx) -> Option<bool> {
        let mut found = false;
        for f in &self.active_surface {
            if f.element == node {
                if f.currently_lifted {
                    return Some(true);
                }
                found = true;
            }
        }
        found.then_some(false)
    }

    /// Whether at least one active in-place surface flight is currently lifted.
    #[inline]
    pub fn has_active_surface_lifts(&self) -> bool {
        self.active_surface.iter().any(|f| f.currently_lifted)
    }

    /// Return all node indices currently lifted by an active in-place surface flight, in flight order.
    pub fn active_surface_lifted_nodes(&self) -> Vec<NodeIdx> {
        let mut out = Vec::with_capacity(self.active_surface.len());
        for f in &self.active_surface {
            if f.currently_lifted && !out.contains(&f.element) {
                out.push(f.element);
            }
        }
        out
    }

    /// Return anchor metadata for every currently lifted in-place surface flight,
    /// in flight order (deduped by lifted `element`).
    pub fn active_surface_lifted_flights(&self) -> Vec<LiftedSurfaceFlight> {
        let mut out: Vec<LiftedSurfaceFlight> = Vec::with_capacity(self.active_surface.len());
        for f in &self.active_surface {
            if f.currently_lifted && !out.iter().any(|item| item.element == f.element) {
                out.push(LiftedSurfaceFlight {
                    element: f.element,
                    from: f.from,
                    to: f.to,
                    anchor: f.anchor,
                    from_row_root: f.from_row_root,
                    to_row_root: f.to_row_root,
                    pre_move_slot: f.pre_move_slot.clone(),
                });
            }
        }
        out
    }

    /// Return all node indices currently lifted by an active surface or keyed flight.
    pub fn active_lifted_nodes(&self) -> Vec<NodeIdx> {
        let mut out = Vec::with_capacity(self.active_surface.len() + self.active_keyed.len());
        for f in &self.active_surface {
            if f.currently_lifted && !out.contains(&f.element) {
                out.push(f.element);
            }
        }
        for k in &self.active_keyed {
            if !out.contains(&k.node) {
                out.push(k.node);
            }
        }
        out
    }

    /// Mark all currently lifted flight elements dirty so `TransformTable::update_dirty`
    /// restores their resting `world` and `render_opacity` before endpoints are re-sampled.
    pub fn mark_lifted_dirty_for_rest(&self, tree: &mut TreeTable) {
        let bits = DirtyBits(DirtyBits::WORLD_TRANSFORM.0 | DirtyBits::OPACITY.0);
        for f in &self.active_surface {
            if f.currently_lifted && tree.is_idx_alive(f.element) {
                tree.mark_dirty(f.element, bits);
            }
        }
        for k in &self.active_keyed {
            if tree.is_idx_alive(k.node) {
                tree.mark_dirty(k.node, bits);
            }
        }
    }

    #[inline]
    pub fn owes_time(&self) -> bool {
        !self.active_keyed.is_empty()
    }

    #[inline]
    pub fn render_override(&self, node: NodeIdx) -> Option<FlightRenderOverride> {
        if self.render_overrides.is_empty() {
            return None;
        }
        self.render_overrides.get(&node).copied()
    }

    pub fn alloc_flight_record(&mut self, node: NodeIdx) -> u32 {
        let rec = LiveFlightRecord::new(node);
        if let Some(id) = self.free_records.pop() {
            if let Some(slot) = self.records.get_mut(id as usize) {
                *slot = rec;
            }
            id
        } else {
            let id = self.records.len() as u32;
            self.records.push(rec);
            id
        }
    }

    pub fn retire_flight_record(&mut self, id: u32) {
        if let Some(r) = self.records.get_mut(id as usize)
            && r.alive
        {
            r.alive = false;
            self.free_records.push(id);
            self.active_surface.retain(|f| f.record_slot != id);
        }
    }

    pub fn flight_record(&self, id: u32) -> Option<&LiveFlightRecord> {
        self.records.get(id as usize).filter(|r| r.alive)
    }

    pub fn set_flight_property(
        &mut self,
        id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(r) = self.records.get_mut(id as usize) else {
            return false;
        };
        if !r.alive {
            return false;
        }
        match (property, value) {
            (PROP_LIVE_FLIGHT_KEY, BorrowedValue::Unsigned(v)) => {
                let c = r.key != v;
                r.key = v;
                c
            }
            (PROP_LIVE_FLIGHT_SIZE_MODE, BorrowedValue::Unsigned(v)) => {
                let c = r.size_mode != v;
                r.size_mode = v;
                c
            }
            (PROP_LIVE_FLIGHT_PROGRESS, BorrowedValue::Number(v)) => {
                let c = r.progress.to_bits() != v.to_bits();
                r.progress = v;
                c
            }
            (PROP_LIVE_FLIGHT_PATH_X, BorrowedValue::Number(v)) => {
                let c = r.path_x.to_bits() != v.to_bits();
                r.path_x = v;
                c
            }
            (PROP_LIVE_FLIGHT_PATH_Y, BorrowedValue::Number(v)) => {
                let c = r.path_y.to_bits() != v.to_bits();
                r.path_y = v;
                c
            }
            (PROP_LIVE_FLIGHT_FADE, BorrowedValue::Number(v)) => {
                let c = r.fade.to_bits() != v.to_bits();
                r.fade = v;
                c
            }
            (PROP_LIVE_FLIGHT_CORNER_TL, BorrowedValue::Number(v)) => {
                let c = r.corners[0].to_bits() != v.to_bits();
                r.corners[0] = v;
                c
            }
            (PROP_LIVE_FLIGHT_CORNER_TR, BorrowedValue::Number(v)) => {
                let c = r.corners[1].to_bits() != v.to_bits();
                r.corners[1] = v;
                c
            }
            (PROP_LIVE_FLIGHT_CORNER_BR, BorrowedValue::Number(v)) => {
                let c = r.corners[2].to_bits() != v.to_bits();
                r.corners[2] = v;
                c
            }
            (PROP_LIVE_FLIGHT_CORNER_BL, BorrowedValue::Number(v)) => {
                let c = r.corners[3].to_bits() != v.to_bits();
                r.corners[3] = v;
                c
            }
            (PROP_LIVE_FLIGHT_SHADOW_ALPHA, BorrowedValue::Number(v)) => {
                let c = r.shadow_alpha.to_bits() != v.to_bits();
                r.shadow_alpha = v;
                c
            }
            (PROP_LIVE_FLIGHT_SHADOW_RED, BorrowedValue::Number(v)) => {
                let c = r.shadow_red.to_bits() != v.to_bits();
                r.shadow_red = v;
                c
            }
            (PROP_LIVE_FLIGHT_SHADOW_GREEN, BorrowedValue::Number(v)) => {
                let c = r.shadow_green.to_bits() != v.to_bits();
                r.shadow_green = v;
                c
            }
            (PROP_LIVE_FLIGHT_SHADOW_BLUE, BorrowedValue::Number(v)) => {
                let c = r.shadow_blue.to_bits() != v.to_bits();
                r.shadow_blue = v;
                c
            }
            (PROP_LIVE_FLIGHT_SHADOW_BLUR, BorrowedValue::Number(v)) => {
                let c = r.shadow_blur.to_bits() != v.to_bits();
                r.shadow_blur = v;
                c
            }
            (PROP_LIVE_FLIGHT_SHADOW_OFFSET_X, BorrowedValue::Number(v)) => {
                let c = r.shadow_offset_x.to_bits() != v.to_bits();
                r.shadow_offset_x = v;
                c
            }
            (PROP_LIVE_FLIGHT_SHADOW_OFFSET_Y, BorrowedValue::Number(v)) => {
                let c = r.shadow_offset_y.to_bits() != v.to_bits();
                r.shadow_offset_y = v;
                c
            }
            (PROP_LIVE_FLIGHT_FILTER_BLUR, BorrowedValue::Number(v)) => {
                let c = r.filter_blur.to_bits() != v.to_bits();
                r.filter_blur = v;
                c
            }
            (PROP_LIVE_FLIGHT_BACKDROP_BLUR, BorrowedValue::Number(v)) => {
                let c = r.backdrop_blur.to_bits() != v.to_bits();
                r.backdrop_blur = v;
                c
            }
            _ => false,
        }
    }

    pub fn alloc_step(&mut self, node: NodeIdx) -> u32 {
        let rec = LiveStepRecord {
            alive: true,
            node,
            name: String::new(),
            from_artboard: String::new(),
            to_artboard: String::new(),
            flight_animation_id: u32::MAX,
        };
        if let Some(id) = self.free_steps.pop() {
            if let Some(slot) = self.steps.get_mut(id as usize) {
                *slot = rec;
            }
            id
        } else {
            let id = self.steps.len() as u32;
            self.steps.push(rec);
            id
        }
    }

    pub fn retire_step(&mut self, id: u32) {
        if let Some(s) = self.steps.get_mut(id as usize)
            && s.alive
        {
            s.alive = false;
            self.free_steps.push(id);
        }
    }

    pub fn set_step_property(&mut self, id: u32, property: u16, value: BorrowedValue<'_>) -> bool {
        let Some(s) = self.steps.get_mut(id as usize) else {
            return false;
        };
        if !s.alive {
            return false;
        }
        match (property, value) {
            (PROP_LIVE_STEP_NAME, BorrowedValue::Text(t)) => {
                let c = s.name != t;
                s.name.clear();
                s.name.push_str(t);
                c
            }
            (PROP_LIVE_STEP_FROM_ARTBOARD, BorrowedValue::Text(t)) => {
                let c = s.from_artboard != t;
                s.from_artboard.clear();
                s.from_artboard.push_str(t);
                c
            }
            (PROP_LIVE_STEP_TO_ARTBOARD, BorrowedValue::Text(t)) => {
                let c = s.to_artboard != t;
                s.to_artboard.clear();
                s.to_artboard.push_str(t);
                c
            }
            (PROP_LIVE_STEP_FLIGHT_ANIM_ID, BorrowedValue::Unsigned(v)) => {
                let c = s.flight_animation_id != v;
                s.flight_animation_id = v;
                c
            }
            _ => false,
        }
    }

    pub fn alloc_unit(&mut self, node: NodeIdx, step_node: NodeIdx) -> u32 {
        let rec = LiveStepUnitRecord {
            alive: true,
            node,
            step_node,
            incoming_unit_key: 0,
            outgoing_unit_key: 0,
            incoming_flight_key: 0,
            outgoing_flight_key: 0,
            zoom: 0,
            transfers: false,
        };
        if let Some(id) = self.free_units.pop() {
            if let Some(slot) = self.units.get_mut(id as usize) {
                *slot = rec;
            }
            id
        } else {
            let id = self.units.len() as u32;
            self.units.push(rec);
            id
        }
    }

    pub fn retire_unit(&mut self, id: u32) {
        if let Some(u) = self.units.get_mut(id as usize)
            && u.alive
        {
            u.alive = false;
            self.free_units.push(id);
        }
    }

    pub fn set_unit_property(&mut self, id: u32, property: u16, value: BorrowedValue<'_>) -> bool {
        let Some(u) = self.units.get_mut(id as usize) else {
            return false;
        };
        if !u.alive {
            return false;
        }
        match (property, value) {
            (PROP_LIVE_UNIT_INCOMING_KEY, BorrowedValue::Unsigned(v)) => {
                let c = u.incoming_unit_key != v;
                u.incoming_unit_key = v;
                c
            }
            (PROP_LIVE_UNIT_OUTGOING_KEY, BorrowedValue::Unsigned(v)) => {
                let c = u.outgoing_unit_key != v;
                u.outgoing_unit_key = v;
                c
            }
            (PROP_LIVE_UNIT_INCOMING_FLIGHT_KEY, BorrowedValue::Unsigned(v)) => {
                let c = u.incoming_flight_key != v;
                u.incoming_flight_key = v;
                c
            }
            (PROP_LIVE_UNIT_OUTGOING_FLIGHT_KEY, BorrowedValue::Unsigned(v)) => {
                let c = u.outgoing_flight_key != v;
                u.outgoing_flight_key = v;
                c
            }
            (PROP_LIVE_UNIT_ZOOM, BorrowedValue::Unsigned(v)) => {
                let c = u.zoom != v;
                u.zoom = v;
                c
            }
            (PROP_LIVE_UNIT_TRANSFERS, BorrowedValue::Bool(v)) => {
                let c = u.transfers != v;
                u.transfers = v;
                c
            }
            _ => false,
        }
    }

    pub fn steps(&self) -> impl Iterator<Item = &LiveStepRecord> {
        self.steps.iter().filter(|s| s.alive)
    }

    pub fn units_for_step(&self, step_node: NodeIdx) -> impl Iterator<Item = &LiveStepUnitRecord> {
        self.units
            .iter()
            .filter(move |u| u.alive && u.step_node == step_node)
    }

    /// Snapshot a node's pre-move world rect and (for cross-row transfers) its
    /// departed CSS paint slot immediately before `CommandRecord::Move` reparents
    /// it so a subsequent `BeginFlights` with `from == to` can fly the carried
    /// node smoothly from its departed geometry and exact departed paint slot.
    #[allow(clippy::too_many_arguments)]
    pub fn note_node_moved(
        &mut self,
        node: NodeIdx,
        new_parent: NodeIdx,
        tree: &TreeTable,
        layout: &LayoutTable,
        transforms: &TransformTable,
        shaders: &ShaderTable,
        draw_order: &DrawOrder,
    ) {
        if !tree.is_idx_alive(node) {
            return;
        }
        // Locate the owning page row root (direct child of `NodeIdx::ROOT`) for
        // both the departed position and destination parent in O(depth).
        let old_row_root = owning_row_root(tree, node);
        let new_row_root = owning_row_root_inclusive(tree, new_parent);
        // Moving into or reordering within a row invalidates any cached departure
        // snapshot of that row. Keep `NodeIdx::ROOT` shared across consecutive
        // cross-row transfers out of `old_row_root` unless `new_row_root` was itself
        // a previously snapshotted row or this is an in-row reorder.
        if let Some(nr) = new_row_root {
            let was_snapshotted = self.departed_row_snapshots.remove(&nr).is_some();
            self.departed_row_isolation.remove(&nr);
            if old_row_root == new_row_root || was_snapshotted {
                self.departed_row_snapshots.remove(&NodeIdx::ROOT);
            }
        }
        // Only cross-row moves can produce a Case-B vacated `CarriedPair` flight;
        // same-parent reorders and in-row reparents skip snapshot capture completely.
        if let Some(departed_row) = old_row_root
            && Some(departed_row) != new_row_root
            && !self.recently_moved_slots.contains_key(&node)
            && let Some(departed_row_id) = tree.node_id(departed_row)
            && let Some(parent_id) = tree.node_id(tree.parent(node))
        {
            let (inner_paint_host, row_boundary_key) = draw_order
                .effective_paint_host_and_row_boundary(node, departed_row, tree, layout, shaders);
            let escaped_row = if row_boundary_key.layer == 1
                || departed_row == NodeIdx::ROOT
                || tree
                    .flags(departed_row)
                    .contains(NodeFlags::IS_STACKING_CTX)
            {
                false
            } else {
                let (collects_z0, collects_nonzero, collects_above) = self
                    .departed_row_isolation
                    .get_or_insert_with(departed_row, || {
                        draw_order.row_collection_flags(departed_row, tree, layout, shaders)
                    })
                    .copied()
                    .unwrap_or((false, false, false));
                match row_boundary_key.layer {
                    3 => !collects_above,
                    0 => !collects_nonzero,
                    2 if row_boundary_key.z_index > 0 => !collects_nonzero,
                    2 => !collects_z0,
                    _ => false,
                }
            };
            let scope_root = if escaped_row {
                NodeIdx::ROOT
            } else {
                departed_row
            };
            let (paint_host, host_key) = inner_paint_host.unwrap_or((scope_root, row_boundary_key));
            if let Some(scope_root_id) = tree.node_id(scope_root)
                && let Some(paint_host_id) = tree.node_id(paint_host)
            {
                if let Some(snapshot) = self
                    .departed_row_snapshots
                    .get_or_insert_with(scope_root, || {
                        let snap_gen = self.snapshot_gen_counter;
                        self.snapshot_gen_counter = self.snapshot_gen_counter.wrapping_add(1);
                        Rc::new(draw_order.snapshot_row_paint_order(
                            scope_root,
                            scope_root_id,
                            snap_gen,
                            tree,
                            layout,
                            shaders,
                        ))
                    })
                    && let Some(&departed_rank) = snapshot.rank_of.get(&node)
                {
                    self.recently_moved_slots.insert(
                        node,
                        PreMoveAnchor {
                            departed_row_id,
                            parent_id,
                            paint_host_id,
                            departed_rank,
                            host_key,
                            row_boundary_key,
                            snapshot: Rc::clone(snapshot),
                        },
                    );
                }
            }
        }
        if let Some(live) = self
            .active_surface
            .iter()
            .find(|f| f.currently_lifted && f.element == node)
            .and_then(|f| f.live_end)
            .or_else(|| self.interrupted_by_drop.get(&node).copied())
        {
            let _ = self.recently_moved.get_or_insert_with(node, || live);
            return;
        }
        // Exclude the owning page row root (direct child of `NodeIdx::ROOT`)
        // from ancestor opacity so row fade opacity never double-multiplies into
        // `LiveFlight::fade`.
        if let Some(rect) =
            sample_world_rect_stopping_before(node, old_row_root, tree, layout, transforms)
            && (rect.width > 0.0 || rect.height > 0.0)
        {
            let _ = self.recently_moved.get_or_insert_with(node, || rect);
        }
    }

    /// Invalidate cached departure snapshot & isolation flags for the row owning
    /// `node` (plus `NodeIdx::ROOT` if an escaped-row snapshot was cached) after a
    /// structural or stacking-order edit. Unrelated rows keep their shared snapshots intact.
    #[inline]
    pub fn invalidate_departed_row_snapshot_for_node(&mut self, node: NodeIdx, tree: &TreeTable) {
        if self.departed_row_snapshots.is_empty() && self.departed_row_isolation.is_empty() {
            return;
        }
        self.departed_row_snapshots.remove(&NodeIdx::ROOT);
        if let Some(row_root) = owning_row_root_inclusive(tree, node) {
            self.departed_row_snapshots.remove(&row_root);
            self.departed_row_isolation.remove(&row_root);
        }
    }

    /// Clear unconsumed `CommandRecord::Move` / drop-interrupted departure snapshots at frame end.
    pub fn clear_recently_moved(&mut self) {
        self.recently_moved.clear();
        self.recently_moved_slots.clear();
        self.departed_row_snapshots.clear();
        self.departed_row_isolation.clear();
        self.snapshot_gen_counter = 0;
        self.interrupted_by_drop.clear();
    }

    /// Begin a batch of native in-place surface flights (`CommandRecord::BeginFlights`).
    pub fn begin_surface_flights(
        &mut self,
        flights: &[ResolvedSurfaceFlight],
        tree: &TreeTable,
        layout: &mut LayoutTable,
        transforms: &TransformTable,
    ) {
        let mut interrupted_live = core::mem::take(&mut self.interrupted_by_drop);
        for prev in &self.active_surface {
            if prev.currently_lifted
                && let Some(live) = prev.live_end
            {
                interrupted_live.insert(prev.element, live);
            }
        }
        let recently_moved = core::mem::take(&mut self.recently_moved);
        let recently_moved_slots = core::mem::take(&mut self.recently_moved_slots);
        self.departed_row_snapshots.clear();
        self.departed_row_isolation.clear();
        self.snapshot_gen_counter = 0;
        self.end_surface_flights(tree, layout);
        let _ = transforms;
        for &f in flights {
            let from_override = interrupted_live
                .get(&f.element)
                .or_else(|| interrupted_live.get(&f.from))
                .or_else(|| {
                    (f.from == f.to)
                        .then(|| recently_moved.get(&f.element))
                        .flatten()
                })
                .copied();
            let pre_move_slot = (f.from == f.to)
                .then(|| recently_moved_slots.get(&f.element).cloned())
                .flatten();
            // Defer non-interrupted endpoint capture until after layout + transform
            // settle so newly created or newly woken rows never seed stale/0x0 rects.
            self.active_surface.push(ActiveSurfaceFlight {
                record_slot: f.record_slot,
                element: f.element,
                from: f.from,
                to: f.to,
                anchor: f.anchor,
                from_row_root: f.from_row_root,
                to_row_root: f.to_row_root,
                pre_move_slot,
                last_from: from_override.unwrap_or_default(),
                last_to: WorldRect::default(),
                from_override,
                live_end: None,
                has_from: from_override.is_some(),
                has_to: false,
                currently_lifted: false,
                render_override: FlightRenderOverride {
                    opacity: None,
                    shadow: None,
                    filter_blur: None,
                    backdrop_blur: None,
                },
            });
        }
    }

    /// End all active surface flights (`CommandRecord::EndFlights`) and clear
    /// layout size/corner/render overrides.
    pub fn end_surface_flights(&mut self, tree: &TreeTable, layout: &mut LayoutTable) {
        for f in self.active_surface.drain(..) {
            if tree.is_idx_alive(f.element) && tree.kind(f.element).is_layout_box() {
                let box_id = BoxId(tree.payload(f.element));
                layout.clear_flight_overrides(box_id);
            }
            self.render_overrides.remove(&f.element);
        }
    }

    /// Prune any active flights referencing a dropped `node`.
    pub fn on_node_dropped(&mut self, node: NodeIdx, layout: &mut LayoutTable, tree: &TreeTable) {
        let mut i = 0usize;
        while let Some(f) = self.active_surface.get_mut(i) {
            let matches_node = f.element == node
                || f.from == node
                || f.to == node
                || f.anchor == node
                || f.from_row_root == Some(node)
                || f.to_row_root == Some(node);
            if matches_node {
                let element = f.element;
                if element != node
                    && f.currently_lifted
                    && let Some(live) = f.live_end
                {
                    let _ = self.interrupted_by_drop.get_or_insert_with(element, || live);
                }
                if tree.is_idx_alive(element) && tree.kind(element).is_layout_box() {
                    layout.clear_flight_overrides(BoxId(tree.payload(element)));
                }
                self.render_overrides.remove(&element);
                self.active_surface.swap_remove(i);
            } else {
                i = i.saturating_add(1);
            }
        }
        self.active_keyed.retain(|k| k.node != node);
        self.completed_keyed.retain(|&n| n != node);
        self.recently_moved.remove(&node);
        self.recently_moved_slots.remove(&node);
        self.departed_row_snapshots.remove(&node);
        self.departed_row_isolation.remove(&node);
        self.interrupted_by_drop.remove(&node);
    }

    /// Snapshot current world rectangles for all live boxes with a nonzero `flightKey` (61108).
    pub fn snapshot_flight_keys(
        tree: &TreeTable,
        layout: &LayoutTable,
        transforms: &TransformTable,
    ) -> HashMap<u32, WorldRect> {
        let mut map = HashMap::new();
        for raw in 0..tree.slot_count() {
            let idx = NodeIdx(raw as u32);
            if !tree.is_idx_alive(idx) || !tree.kind(idx).is_layout_box() {
                continue;
            }
            let key = layout.flight_key(BoxId(tree.payload(idx)));
            if key != 0
                && let Some(rect) = sample_world_rect(idx, tree, layout, transforms)
            {
                map.insert(key, rect);
            }
        }
        map
    }

    /// Start damped-spring Magic Move flights for every live box whose `flightKey`
    /// appears in `before` and whose world rect changed.
    pub fn start_keyed_spring_flights(
        &mut self,
        before: &HashMap<u32, WorldRect>,
        spring: InterpolatorDef,
        duration: f32,
        tree: &TreeTable,
        layout: &LayoutTable,
        transforms: &TransformTable,
    ) -> usize {
        if before.is_empty() {
            return 0;
        }
        let mut started = 0usize;
        for raw in 0..tree.slot_count() {
            let idx = NodeIdx(raw as u32);
            if !tree.is_idx_alive(idx) || !tree.kind(idx).is_layout_box() {
                continue;
            }
            let key = layout.flight_key(BoxId(tree.payload(idx)));
            let Some(&from_rect) = before.get(&key) else {
                continue;
            };
            let Some(to_rect) = sample_world_rect(idx, tree, layout, transforms) else {
                continue;
            };
            let moved = (from_rect.x - to_rect.x).abs() > 0.01
                || (from_rect.y - to_rect.y).abs() > 0.01
                || (from_rect.width - to_rect.width).abs() > 0.01
                || (from_rect.height - to_rect.height).abs() > 0.01;
            if !moved {
                continue;
            }
            let flight = KeyedSpringFlight {
                node: idx,
                from_rect,
                elapsed: 0.0,
                duration: duration.max(0.001),
                spring,
            };
            if let Some(existing) = self.active_keyed.iter_mut().find(|k| k.node == idx) {
                *existing = flight;
            } else {
                self.active_keyed.push(flight);
            }
            started = started.saturating_add(1);
        }
        started
    }

    /// Start a single carried-`Move` spring flight directly on `node` from `from_rect`.
    pub fn start_node_spring_flight(
        &mut self,
        node: NodeIdx,
        from_rect: WorldRect,
        spring: InterpolatorDef,
        duration: f32,
    ) {
        let flight = KeyedSpringFlight {
            node,
            from_rect,
            elapsed: 0.0,
            duration: duration.max(0.001),
            spring,
        };
        if let Some(existing) = self.active_keyed.iter_mut().find(|k| k.node == node) {
            *existing = flight;
        } else {
            self.active_keyed.push(flight);
        }
    }

    /// Barrier 1 (Size): capture keyed `LiveFlight` controls and apply Layout-mode
    /// size holds and corner overrides before Taffy layout solves.
    pub fn apply_size_barrier(&mut self, tree: &TreeTable, layout: &mut LayoutTable) {
        if self.active_surface.is_empty() {
            return;
        }
        for f in &self.active_surface {
            let Some(rec) = self.records.get(f.record_slot as usize).filter(|r| r.alive) else {
                continue;
            };
            if !tree.is_idx_alive(f.element) || !tree.kind(f.element).is_layout_box() {
                continue;
            }
            let box_id = BoxId(tree.payload(f.element));
            let p = rec.progress;
            if rec.size_mode == 1 && f.has_from && f.has_to {
                let w = lerp(f.last_from.width, f.last_to.width, p).max(0.0);
                let h = lerp(f.last_from.height, f.last_to.height, p).max(0.0);
                layout.set_flight_size_override(box_id, w, h);
            } else {
                layout.clear_flight_size_override(box_id);
            }
            if let Some(corners) = rec.active_corners() {
                layout.set_flight_corner_override(box_id, corners);
            } else {
                layout.clear_flight_corner_override(box_id);
            }
        }
    }

    /// Collect distinct `to` endpoint nodes for active Layout-mode
    /// (`size_mode == 1`) flights that have not yet captured their resting
    /// destination rect (`!f.has_to`).
    pub fn pending_layout_to_nodes(&self, out: &mut Vec<NodeIdx>) {
        for f in &self.active_surface {
            if f.has_to {
                continue;
            }
            let Some(rec) = self.records.get(f.record_slot as usize).filter(|r| r.alive) else {
                continue;
            };
            if rec.size_mode == 1 && !out.contains(&f.to) {
                out.push(f.to);
            }
        }
    }

    /// Capture any newly laid-out endpoints for active surface flights whose
    /// `has_from` or `has_to` was still `false` at `BeginFlights` time (e.g.
    /// when `Detail` was created in the same batch as `BeginFlights`).
    /// Returns `true` if at least one Layout-mode (`size_mode == 1`) flight now
    /// has both endpoints and needs `apply_size_barrier` + layout re-solve.
    pub fn capture_pending_layout_endpoints(
        &mut self,
        tree: &TreeTable,
        layout: &LayoutTable,
        transforms: &TransformTable,
    ) -> bool {
        let mut needs_layout_pass = false;
        for f in &mut self.active_surface {
            let Some(rec) = self.records.get(f.record_slot as usize).filter(|r| r.alive) else {
                continue;
            };
            let was_ready = f.has_from && f.has_to;
            if !f.has_from
                && let Some(rect) = sample_world_rect_stopping_before(
                    f.from,
                    f.from_row_root,
                    tree,
                    layout,
                    transforms,
                )
                && (rec.size_mode == 0 || rect.width > 0.0 || rect.height > 0.0)
            {
                f.last_from = rect;
                f.has_from = true;
            }
            if !f.has_to
                && let Some(rect) =
                    sample_world_rect_stopping_before(f.to, f.to_row_root, tree, layout, transforms)
                && (rec.size_mode == 0 || rect.width > 0.0 || rect.height > 0.0)
            {
                f.last_to = rect;
                f.has_to = true;
            }
            if !was_ready && f.has_from && f.has_to && rec.size_mode == 1 {
                needs_layout_pass = true;
            }
        }
        needs_layout_pass
    }

    /// Barriers 3 & 4 (Pose + Settle): sample awake endpoints, write lifted world
    /// transforms & render overrides, advance keyed spring flights, and settle
    /// descendants of every flying element. Returns `true` if the set of lifted
    /// surface elements changed (requiring stacking-context draw order refresh).
    pub fn apply_pose_and_settle(
        &mut self,
        dt: f32,
        tree: &mut TreeTable,
        layout: &LayoutTable,
        transforms: &mut TransformTable,
        walk_scratch: &mut Vec<(NodeIdx, bool, bool)>,
    ) -> bool {
        if !self.has_active() {
            return false;
        }

        // 1. In-place surface flights (`BeginFlights`).
        // Pass 3a: sample all resting endpoint rects BEFORE mutating any
        // `transforms.world[f.element]`, so multi-copy flights sharing an
        // endpoint (`copy 0: element = from`, `copy 1: element = to, from = copy0`)
        // read identical resting departure/destination rects instead of
        // double-interpolating copy 1 off copy 0's already-lifted transform.
        for f in &mut self.active_surface {
            if self
                .records
                .get(f.record_slot as usize)
                .is_none_or(|r| !r.alive)
            {
                continue;
            }
            if !tree.is_idx_alive(f.element) {
                continue;
            }
            let from_has_size_hold = tree.is_idx_alive(f.from)
                && tree.kind(f.from).is_layout_box()
                && layout.has_flight_size_override(BoxId(tree.payload(f.from)));
            let to_has_size_hold = tree.is_idx_alive(f.to)
                && tree.kind(f.to).is_layout_box()
                && layout.has_flight_size_override(BoxId(tree.payload(f.to)));
            let from_asleep = f
                .from_row_root
                .is_some_and(|r| tree.flags(r).intersects(NodeFlags::ASLEEP))
                || tree.flags(f.from).intersects(NodeFlags::ASLEEP);
            if let Some(over) = f.from_override {
                f.last_from = over;
                f.has_from = true;
            } else if !from_asleep
                && let Some(rect) = sample_world_rect_stopping_before(
                    f.from,
                    f.from_row_root,
                    tree,
                    layout,
                    transforms,
                )
            {
                if from_has_size_hold && f.has_from {
                    f.last_from.opacity = rect.opacity;
                } else {
                    f.last_from = rect;
                    f.has_from = true;
                }
            }
            let to_asleep = f
                .to_row_root
                .is_some_and(|r| tree.flags(r).intersects(NodeFlags::ASLEEP))
                || tree.flags(f.to).intersects(NodeFlags::ASLEEP);
            if !to_asleep
                && let Some(rect) =
                    sample_world_rect_stopping_before(f.to, f.to_row_root, tree, layout, transforms)
            {
                if to_has_size_hold && f.has_to {
                    f.last_to.opacity = rect.opacity;
                } else {
                    f.last_to = rect;
                    f.has_to = true;
                }
            }
        }

        // Pass 3b: write lifted transforms and render overrides from the sampled endpoints.
        let mut lifted_nodes: Vec<NodeIdx> = Vec::new();
        let mut lift_set_changed = false;
        for f in &mut self.active_surface {
            let Some(rec) = self.records.get(f.record_slot as usize).filter(|r| r.alive) else {
                continue;
            };
            if !tree.is_idx_alive(f.element) {
                continue;
            }
            let was_lifted = f.currently_lifted;
            if !f.has_from || !f.has_to {
                f.currently_lifted = false;
                if was_lifted {
                    lift_set_changed = true;
                }
                self.render_overrides.remove(&f.element);
                continue;
            }

            let p = rec.progress;
            let target_x = lerp(f.last_from.x, f.last_to.x, p) + rec.path_x;
            let target_y = lerp(f.last_from.y, f.last_to.y, p) + rec.path_y;
            let target_w = lerp(f.last_from.width, f.last_to.width, p).max(0.0);
            let target_h = lerp(f.last_from.height, f.last_to.height, p).max(0.0);

            let elem_rect = node_size(f.element, tree, layout);
            if rec.size_mode == 0 && (elem_rect.0 <= 1e-4 || elem_rect.1 <= 1e-4) {
                f.currently_lifted = false;
                if was_lifted {
                    lift_set_changed = true;
                }
                self.render_overrides.remove(&f.element);
                continue;
            }
            let (sx, sy) = if rec.size_mode == 0 {
                (target_w / elem_rect.0, target_h / elem_rect.1)
            } else {
                (1.0, 1.0)
            };

            f.currently_lifted = true;
            if !was_lifted {
                lift_set_changed = true;
            }
            let ancestor_opacity =
                lerp(f.last_from.opacity, f.last_to.opacity, p.clamp(0.0, 1.0)).clamp(0.0, 1.0);
            f.live_end = Some(WorldRect {
                x: target_x,
                y: target_y,
                width: target_w,
                height: target_h,
                opacity: ancestor_opacity,
            });
            let lifted = Mat2D::new(sx, 0.0, 0.0, sy, target_x, target_y);
            if let Some(slot) = transforms.world.get_mut(f.element.as_usize()) {
                *slot = lifted;
            }
            let blended_opacity = (ancestor_opacity * rec.fade).clamp(0.0, 1.0);
            if let Some(op) = transforms.render_opacity.get_mut(f.element.as_usize()) {
                *op = blended_opacity;
            }
            let ro = FlightRenderOverride {
                opacity: Some(blended_opacity),
                shadow: rec.active_shadow(),
                filter_blur: rec.active_filter_blur(),
                backdrop_blur: rec.active_backdrop_blur(),
            };
            f.render_override = ro;
            self.render_overrides.insert(f.element, ro);
            lifted_nodes.push(f.element);
        }

        // 2. Carried `Move` / `flightKey` damped-spring flights.
        let mut ki = 0usize;
        while ki < self.active_keyed.len() {
            let kf = &mut self.active_keyed[ki];
            if !tree.is_idx_alive(kf.node) {
                self.active_keyed.swap_remove(ki);
                continue;
            }
            kf.elapsed += dt.max(0.0);
            let raw = (kf.elapsed / kf.duration).clamp(0.0, 1.0);
            let eased = kf.spring.evaluate(raw, kf.duration);
            let done = match kf.spring {
                InterpolatorDef::Spring {
                    stiffness,
                    damping,
                    mass,
                    ..
                } if stiffness > 0.0 => {
                    kf.elapsed as f64 >= crate::motion::spring_rest_time(stiffness, damping, mass)
                }
                _ => raw >= 1.0,
            };

            if done {
                let finished = self.active_keyed.swap_remove(ki);
                self.completed_keyed.push(finished.node);
            } else {
                if let Some(to_rect) = sample_world_rect(kf.node, tree, layout, transforms) {
                    let cur_x = lerp(kf.from_rect.x, to_rect.x, eased);
                    let cur_y = lerp(kf.from_rect.y, to_rect.y, eased);
                    let cur_w = lerp(kf.from_rect.width, to_rect.width, eased).max(0.0);
                    let cur_h = lerp(kf.from_rect.height, to_rect.height, eased).max(0.0);
                    let sx = if to_rect.width > 1e-4 {
                        cur_w / to_rect.width
                    } else {
                        1.0
                    };
                    let sy = if to_rect.height > 1e-4 {
                        cur_h / to_rect.height
                    } else {
                        1.0
                    };
                    let lifted = Mat2D::new(sx, 0.0, 0.0, sy, cur_x, cur_y);
                    if let Some(slot) = transforms.world.get_mut(kf.node.as_usize()) {
                        *slot = lifted;
                    }
                    lifted_nodes.push(kf.node);
                }
                ki += 1;
            }
        }

        // Barrier 4 (Settle): propagate lifted world matrices to direct & nested descendants,
        // skipping any descendant that is itself a lifted flight root.
        for &node in &lifted_nodes {
            propagate_lifted_descendants(node, &lifted_nodes, tree, transforms, walk_scratch);
        }
        lift_set_changed
    }
}

impl Default for FlightTable {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn owning_row_root(tree: &TreeTable, node: NodeIdx) -> Option<NodeIdx> {
    let mut cursor = node;
    while cursor.is_some() && cursor != NodeIdx::ROOT {
        let parent = tree.parent(cursor);
        if parent == NodeIdx::ROOT {
            return (cursor != node).then_some(cursor);
        }
        cursor = parent;
    }
    None
}

#[inline]
fn owning_row_root_inclusive(tree: &TreeTable, node: NodeIdx) -> Option<NodeIdx> {
    let mut cursor = node;
    while cursor.is_some() && cursor != NodeIdx::ROOT {
        let parent = tree.parent(cursor);
        if parent == NodeIdx::ROOT {
            return Some(cursor);
        }
        cursor = parent;
    }
    None
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn node_size(node: NodeIdx, tree: &TreeTable, layout: &LayoutTable) -> (f32, f32) {
    match tree.kind(node) {
        NodeKind::Root | NodeKind::Box => {
            let r = layout.solved_rect(BoxId(tree.payload(node)));
            (r.width, r.height)
        }
        NodeKind::Text | NodeKind::Image => {
            let r = layout.leaf_solved_rect(node);
            (r.width, r.height)
        }
        _ => (0.0, 0.0),
    }
}

/// Sample a node's settled world-space bounding rectangle.
pub fn sample_world_rect(
    node: NodeIdx,
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
) -> Option<WorldRect> {
    sample_world_rect_stopping_before(node, None, tree, layout, transforms)
}

/// Sample a node's settled world-space bounding rectangle, accumulating
/// ancestor opacity up to (but excluding) `stop_before` so a row root's own
/// crossfade opacity does not double-multiply into `LiveFlight.fade`.
fn sample_world_rect_stopping_before(
    node: NodeIdx,
    stop_before: Option<NodeIdx>,
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
) -> Option<WorldRect> {
    if !tree.is_idx_alive(node) {
        return None;
    }
    let world = transforms.world(node);
    let (w, h) = node_size(node, tree, layout);
    let c0 = world * Vec2D::new(0.0, 0.0);
    let c1 = world * Vec2D::new(w, 0.0);
    let c2 = world * Vec2D::new(0.0, h);
    let c3 = world * Vec2D::new(w, h);
    let min_x = c0.x.min(c1.x).min(c2.x).min(c3.x);
    let min_y = c0.y.min(c1.y).min(c2.y).min(c3.y);
    let max_x = c0.x.max(c1.x).max(c2.x).max(c3.x);
    let max_y = c0.y.max(c1.y).max(c2.y).max(c3.y);
    let opacity = if let Some(stop) = stop_before {
        let mut op = 1.0f32;
        let mut cursor = node;
        while cursor.is_some() && cursor != stop {
            op *= transforms
                .opacity
                .get(cursor.as_usize())
                .copied()
                .unwrap_or(1.0);
            cursor = tree.parent(cursor);
        }
        op
    } else {
        transforms.render_opacity(node)
    };
    Some(WorldRect {
        x: min_x,
        y: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
        opacity,
    })
}

fn propagate_lifted_descendants(
    root: NodeIdx,
    lifted_nodes: &[NodeIdx],
    tree: &mut TreeTable,
    transforms: &mut TransformTable,
    stack: &mut Vec<(NodeIdx, bool, bool)>,
) {
    stack.clear();
    let mut child = tree.last_child(root);
    while child.is_some() {
        stack.push((child, true, true));
        child = tree.prev_sibling(child);
    }
    while let Some((node, _, _)) = stack.pop() {
        if lifted_nodes.contains(&node) {
            continue;
        }
        let flags = tree.flags(node);
        if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
            continue;
        }
        let parent = tree.parent(node);
        let mut parent_world = transforms.world(parent);
        if let Some(ct) = transforms.child_transform(parent) {
            parent_world = parent_world * ct;
        }
        let ni = node.as_usize();
        let mut placed = transforms.local(node);
        placed[4] += transforms.layout_x.get(ni).copied().unwrap_or(0.0);
        placed[5] += transforms.layout_y.get(ni).copied().unwrap_or(0.0);
        let world = if parent_world[0] == 1.0
            && parent_world[1] == 0.0
            && parent_world[2] == 0.0
            && parent_world[3] == 1.0
        {
            placed[4] += parent_world[4];
            placed[5] += parent_world[5];
            placed
        } else {
            parent_world * placed
        };
        if let Some(slot) = transforms.world.get_mut(ni) {
            *slot = world;
        }
        let parent_op = transforms.render_opacity(parent);
        let self_op = transforms.opacity.get(ni).copied().unwrap_or(1.0);
        if let Some(slot) = transforms.render_opacity.get_mut(ni) {
            *slot = parent_op * self_op;
        }
        if let Some(d) = tree.dirty.get_mut(ni) {
            d.remove(DirtyBits(
                DirtyBits::WORLD_TRANSFORM.0 | DirtyBits::OPACITY.0,
            ));
        }
        let mut c = tree.last_child(node);
        while c.is_some() {
            stack.push((c, true, true));
            c = tree.prev_sibling(c);
        }
    }
}
