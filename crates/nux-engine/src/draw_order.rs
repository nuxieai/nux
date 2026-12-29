//! Per-stacking-context paint order (`DrawOrder`) and direct renderer emission.
//!
//! Single source of truth — zero `draw_replay` cache, zero `CoreHandle`, zero
//! `Rc`/`RefCell`, zero full-scene rebuilds when only one stacking context
//! changed. Supports CSS `z-index` stacking contexts, `fadeOutside`/`aboveRank`
//! ordering, `ClippingShape`, `BoxShadow` spread, `Feather` offsets, and
//! `TrimPath`/`DashPath` per-paint effect paths.

use std::collections::HashMap;
use std::rc::Rc;

use nux_kernels::css_layout::paint::{
    BorderStyle, Radii, add_overflow_clip, border_marks, box_border, inner_radii,
};
use nux_kernels::math::{aabb::Aabb, mat2d::Mat2D, raw_path::RawPath};
use nux_render_api::{
    BlendMode, DeferredCanvasHostHandle, Factory, FillRule, FilterPassOutput, ImageSampler,
    Mat2D as RenderMat2D, NullRenderer, OreContextHandle, RenderBufferFlags, RenderBufferType,
    RenderCanvasHandle, RenderImage, RenderPaint, RenderPaintStyle, RenderPath, Renderer,
};

use crate::compact_map::{CompactFastU64HashMap, CompactFastU64HashSet};
use crate::filter::{
    CachedBoxPaintLayerKey, CachedClipBoxKey, CachedCssFilterSpecKey, FilterTable,
    StaticLeafBoxFilterKey, StaticLeafImageFilterKey, norm_f32_bits,
};
use crate::flight::{DepartedRowSnapshot, FlightTable, PaintLayerKey, SnapIsolation};
use crate::id::{
    BoxId, FilterId, ImageId, Model3dId, NodeId, NodeIdx, PaintId, Scene3dId, ScriptId,
    ShaderId, ShapeId, StackingCtxId, TextId, TextInputId, TextStyleId, VideoId,
};
use crate::input::InputTable;
use crate::layout::LayoutTable;
use crate::media::MediaTable;
use crate::model3d::Model3dTable;
use crate::nxcb::BorrowedValue;
use crate::scene3d::Scene3dTable;
use crate::script::ScriptTable;
use crate::shader::{DirectScreenShaderRequest, RenderedOreCanvas, ShaderTable};
use crate::shape::{PaintKind, ShapeTable, color_modulate_opacity};
use crate::target_pool::OffscreenTargetPool;
use crate::text::TextTable;
use crate::transform::TransformTable;
use crate::tree::{NodeFlags, NodeKind, TreeTable};
use crate::video::VideoTable;

/// Schema type/property keys for `ClippingShape` (42).
pub const TYPE_CLIPPING_SHAPE: u16 = 42;
pub const PROP_CLIP_SOURCE_ID: u16 = 92;
pub const PROP_CLIP_FILL_RULE: u16 = 93;
pub const PROP_CLIP_IS_VISIBLE: u16 = 94;

/// `ClippingShape` entry attached to a container node.
#[derive(Clone, Copy, Debug)]
pub struct ClipEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_node: NodeIdx,
    pub source_node: Option<NodeIdx>,
    pub fill_rule: FillRule,
    pub is_visible: bool,
}

/// Compact draw operation stored inside a [`StackingCtx`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DrawOp {
    /// Draw a CSS box's own background/border/shadow paints with its rounded border-box path.
    BoxPaint { node: NodeIdx, box_id: BoxId },
    /// Push a clip for a clipping `LayoutComponent` box (supports CSS elliptical radii).
    PushClipBox { node: NodeIdx, box_id: BoxId },
    /// Push a vector `ClippingShape` clip using its `source` shape geometry.
    PushShapeClip {
        source_node: NodeIdx,
        source_shape_id: ShapeId,
    },
    /// Pop the matching clip pushed by `PushClipBox` or `PushShapeClip`.
    PopClip,
    /// Draw a vector shape (`ShapeId` + owning `NodeIdx`).
    Shape { node: NodeIdx, shape_id: ShapeId },
    /// Draw a shaped rich text node (`TextId` + owning `NodeIdx`).
    Text { node: NodeIdx, text_id: TextId },
    /// Draw a single-line/multi-line interactive `TextInput` (selection, glyphs, caret).
    TextInput {
        node: NodeIdx,
        text_input_id: TextInputId,
    },
    /// Draw a bitmap/GPU image (`ImageId` + owning `NodeIdx`).
    Image { node: NodeIdx, image_id: ImageId },
    /// Draw a decoded video frame or poster (`VideoId` + owning `NodeIdx`).
    Video { node: NodeIdx, video_id: VideoId },
    /// Execute a Luau `ScriptedDrawable` / `ScriptedLayout` `draw(self, renderer)`.
    Scripted { node: NodeIdx, script_id: ScriptId },
    /// Execute a declarative GPU `ShaderDrawable` hook (`shader` tag).
    Shader { node: NodeIdx, shader_id: ShaderId },
    /// Begin a `ShaderEffect` subtree capture around `node`.
    PushShaderEffect { node: NodeIdx, shader_id: ShaderId },
    /// End a `ShaderEffect` subtree capture and composite through `shader_id`.
    PopShaderEffect { node: NodeIdx, shader_id: ShaderId },
    /// Begin an isolated offscreen group capture around `node` (CSS group opacity).
    PushIsolation { node: NodeIdx },
    /// End an isolated offscreen group capture and composite once onto the parent target.
    PopIsolation { node: NodeIdx },
    /// Begin a CSS element `filter:` capture around `node`.
    PushFilter { node: NodeIdx, filter_id: FilterId },
    /// End a CSS element `filter:` capture, execute `FilterGpuCache`, and composite onto parent.
    PopFilter { node: NodeIdx, filter_id: FilterId },
    /// Begin a CSS Filter Effects Level 2 Backdrop Root capture around `node`
    /// (`NodeIdx::ROOT` for full-viewport `SceneTex`, or a nested `backdrop-filter` owner).
    PushBackdropRoot { node: NodeIdx },
    /// End a CSS Backdrop Root capture and composite onto the parent target.
    PopBackdropRoot { node: NodeIdx },
    /// Draw a native `<model3d>` PBR model (`Model3dId` + owning `NodeIdx`).
    Model3d { node: NodeIdx, model_id: Model3dId },
    /// Draw a procedural `<scene3d>` Luau 3D scene (`Scene3dId` + owning `NodeIdx`).
    Scene3d {
        node: NodeIdx,
        scene3d_id: Scene3dId,
    },
    /// Recurse into a child stacking context.
    ChildCtx(StackingCtxId),
    /// Draw a lifted in-place surface flight subtree at its anchored paint-order
    /// slot, temporarily escaping ancestor clips while preserving internal
    /// stacking-context z-order and skipping nested lifted descendants.
    LiftedFlight(NodeIdx),
}

/// Flattened CSS paint-order stream entry for hosts that interleave external
/// layers (such as recording devices) with the engine's scene graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InterleavedDrawOp {
    /// Entering a non-root `NodeKind::Box` container subtree (balanced with `LeaveContainer`).
    EnterContainer(NodeIdx),
    /// Concrete engine draw/clip operation.
    Op(DrawOp),
    /// Explicit CSS paint-order position for a requested marker node (emitted even if the node
    /// itself has no box paint or clip).
    Marker(NodeIdx),
    /// Leaving a non-root `NodeKind::Box` container subtree.
    LeaveContainer(NodeIdx),
}

struct StackingCtx {
    alive: bool,
    owner: NodeIdx,
    z_index: i32,
    fade_outside: u8,
    above_rank: f32,
    items: Vec<DrawOp>,
    dirty: bool,
}

/// Maximum mid-canvas `backdrop-filter` pass splits permitted per frame before
/// remaining overlapping backdrop boxes degrade gracefully to their translucent fill.
pub const MAX_BACKDROP_SPLITS_PER_FRAME: usize = 4;

/// Maximum CSS Filter Effects Level 2 Backdrop Root nesting depth.
pub const MAX_BACKDROP_NESTING_DEPTH: u8 = 2;

/// Statistics returned by [`DrawOrder::draw`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DrawStats {
    pub ctxs_rebuilt: usize,
    pub boxes_drawn: usize,
    pub shapes_drawn: usize,
    pub texts_drawn: usize,
    pub images_drawn: usize,
    pub videos_drawn: usize,
    pub scripts_drawn: usize,
    pub shaders_drawn: usize,
    pub shader_effects_applied: usize,
    pub isolations_applied: usize,
    pub filters_applied: usize,
    pub static_filter_cache_hits: usize,
    pub backdrop_filters_applied: usize,
    pub backdrop_splits: usize,
    pub models_drawn: usize,
    pub scene3d_drawn: usize,
    pub clips_pushed: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveClip {
    Box {
        node: NodeIdx,
        box_id: BoxId,
    },
    Shape {
        source_node: NodeIdx,
        source_shape_id: ShapeId,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FlightSlot {
    Before(NodeIdx),
    AtOrAfter(NodeIdx),
    EndOfContainer(NodeIdx),
}

type NodeMap<V> = CompactFastU64HashMap<NodeIdx, V>;
type NodeSet = CompactFastU64HashSet<NodeIdx>;

static EMPTY_NODE_RANKS: NodeMap<usize> = NodeMap::new();

#[inline]
fn push_node_bucket<V>(map: &mut NodeMap<Vec<V>>, key: NodeIdx, value: V) {
    if let Some(bucket) = map.get_or_default(key) {
        bucket.push(value);
    }
}

#[derive(Default)]
struct LiftedFlightPlan {
    before: NodeMap<Vec<NodeIdx>>,
    at_or_after: NodeMap<Vec<NodeIdx>>,
    end_of_container: NodeMap<Vec<NodeIdx>>,
    signature: Vec<(NodeIdx, FlightSlot)>,
}

impl LiftedFlightPlan {
    fn has_hosted_at(&self, node: NodeIdx) -> bool {
        self.before.contains_key(&node)
            || self.at_or_after.contains_key(&node)
            || self.end_of_container.contains_key(&node)
    }

    fn before(&self, node: NodeIdx) -> &[NodeIdx] {
        self.before.get(&node).map_or(&[], Vec::as_slice)
    }

    fn at_or_after(&self, node: NodeIdx) -> &[NodeIdx] {
        self.at_or_after.get(&node).map_or(&[], Vec::as_slice)
    }

    fn end_of_container(&self, node: NodeIdx) -> &[NodeIdx] {
        self.end_of_container.get(&node).map_or(&[], Vec::as_slice)
    }

    fn build(
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        flights: &FlightTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        owner_to_clips: &NodeMap<Vec<u32>>,
        clips: &[ClipEntry],
        ctxs: &[StackingCtx],
    ) -> Self {
        let lifted = flights.active_surface_lifted_flights();
        if lifted.is_empty() {
            return Self::default();
        }

        #[derive(Clone, Copy)]
        struct PendingEntry {
            flight_idx: usize,
            upper_row: Option<NodeIdx>,
        }

        type SuffixMinEntry = Option<(usize, NodeIdx)>;
        let mut rank_cache: NodeMap<NodeMap<usize>> = NodeMap::new();
        let mut local_rank_cache: NodeMap<NodeMap<usize>> = NodeMap::new();
        let mut row_isolation_cache: NodeMap<(bool, bool, bool, bool)> = NodeMap::new();
        let mut iso_cache: NodeMap<NodeIsolation> = NodeMap::new();
        type SuffixPrefixPair = (Vec<SuffixMinEntry>, Vec<Option<usize>>);
        let mut suffix_prefix_cache: NodeMap<
            CompactFastU64HashMap<usize, [Option<SuffixPrefixPair>; 2]>,
        > = NodeMap::new();

        let mut case_a: Vec<(PendingEntry, NodeIdx)> = Vec::new();
        let mut case_b: Vec<(PendingEntry, NodeIdx)> = Vec::new();
        let mut before_buckets: NodeMap<Vec<PendingEntry>> = NodeMap::new();
        let mut after_buckets: NodeMap<Vec<PendingEntry>> = NodeMap::new();
        let mut end_buckets: NodeMap<Vec<PendingEntry>> = NodeMap::new();

        for (flight_idx, f) in lifted.iter().enumerate() {
            let upper_row = match (f.from_row_root, f.to_row_root) {
                (Some(a), Some(b)) if tree.is_idx_alive(a) && tree.is_idx_alive(b) => {
                    Some(later_row_in_paint_order(
                        tree,
                        layout,
                        shaders,
                        owner_to_clips,
                        clips,
                        ctxs,
                        a,
                        b,
                        &mut rank_cache,
                    ))
                }
                (Some(a), _) if tree.is_idx_alive(a) => Some(a),
                (_, Some(b)) if tree.is_idx_alive(b) => Some(b),
                _ => None,
            };
            let entry = PendingEntry {
                flight_idx,
                upper_row,
            };

            if f.anchor == NodeIdx::ROOT || !tree.is_idx_alive(f.anchor) {
                push_node_bucket(&mut end_buckets, NodeIdx::ROOT, entry);
                continue;
            }

            if let Some(ur) = upper_row {
                let ur_safe = tree.is_idx_alive(ur)
                    && !has_asleep_or_collapsed_chain(tree, ur)
                    && !flights.is_surface_lifted(ur)
                    && collect_direct_shader_effects(tree, shaders, ur).is_empty()
                    && filters.active_element_filter_for(ur, tree, None).is_none();
                if !ur_safe {
                    push_node_bucket(&mut end_buckets, NodeIdx::ROOT, entry);
                } else if is_ancestor_or_eq(tree, ur, f.anchor) {
                    if has_asleep_or_collapsed_chain(tree, f.anchor) {
                        push_node_bucket(&mut end_buckets, NodeIdx::ROOT, entry);
                    } else {
                        let host = highest_hoist_ancestor(
                            tree, transforms, flights, shaders, filters, f.anchor, ur,
                        )
                        .unwrap_or(f.anchor);
                        push_node_bucket(&mut after_buckets, host, entry);
                        case_a.push((entry, host));
                    }
                } else {
                    case_b.push((entry, ur));
                }
            } else if has_asleep_or_collapsed_chain(tree, f.anchor) {
                push_node_bucket(&mut end_buckets, NodeIdx::ROOT, entry);
            } else {
                let host = highest_hoist_ancestor(
                    tree,
                    transforms,
                    flights,
                    shaders,
                    filters,
                    f.anchor,
                    NodeIdx::ROOT,
                )
                .unwrap_or(f.anchor);
                push_node_bucket(&mut after_buckets, host, entry);
            }
        }

        // Place Case-B flights (vacated CarriedPair on Half::Exited whose anchor sits in
        // `to_row_root` rather than `upper_row`):
        // 1. Prefer the exact pre-move CSS paint slot captured right before the first
        //    cross-row `Move` out of `upper_row` (covering escaped wrapper descendants,
        //    non-isolating rows, post-move z-index changes, and lifted ancestor cards).
        // 2. Fall back to placing right before the earliest Case-A flight whose `to`
        //    node paints after this flight's `to` node in `to_row_root` (or end of
        //    `upper_row`) when no valid pre-move slot for `upper_row` exists.
        // Collect Case-B vacated elements so escaped ROOT-scope successor lookup
        // excludes every moved element and its descendants at their destination rows.
        let vacated_elements: NodeSet = case_b
            .iter()
            .filter_map(|(e, _)| lifted.get(e.flight_idx).map(|f| f.element))
            .collect();
        let is_in_vacated_subtree = |node: NodeIdx| -> bool {
            let mut cur = node;
            while cur.is_some() && cur != NodeIdx::ROOT {
                if vacated_elements.contains(&cur) {
                    return true;
                }
                cur = tree.parent(cur);
            }
            false
        };

        for (entry, ur) in case_b {
            let Some(flight) = lifted.get(entry.flight_idx) else {
                continue;
            };
            if let Some(slot) = &flight.pre_move_slot
                && tree.is_alive(slot.departed_row_id)
                && slot.departed_row_id.idx == ur
            {
                // Cache `ur`'s isolation & clip flags once per `ur` so `has_active_direct_shader_effect`
                // never re-scans `ur`'s children per flight.
                let (ur_collects_z0, ur_collects_nonzero, ur_collects_above, ur_clips) =
                    row_isolation_cache
                        .get_or_insert_with(ur, || {
                            let ur_is_ctx = ur == NodeIdx::ROOT
                                || tree.flags(ur).contains(NodeFlags::IS_STACKING_CTX);
                            let (collects_z0, collects_nonzero, collects_above) = if ur_is_ctx {
                                (true, true, true)
                            } else {
                                let ur_iso = iso_cache
                                    .get_or_insert_with(ur, || {
                                        node_isolation_kind(
                                            tree,
                                            layout,
                                            shaders,
                                            owner_to_clips,
                                            clips,
                                            ur,
                                        )
                                    })
                                    .copied()
                                    .unwrap_or(NodeIsolation::None);
                                (
                                    ur_iso != NodeIsolation::None
                                        || is_positioned_box(tree, layout, ur),
                                    ur_iso != NodeIsolation::None,
                                    ur_iso == NodeIsolation::Full,
                                )
                            };
                            let clips_self = is_clipping_box_flags(tree, ur)
                                || has_active_shape_clip(owner_to_clips, clips, tree, ur);
                            (collects_z0, collects_nonzero, collects_above, clips_self)
                        })
                        .copied()
                        .unwrap_or((false, false, false, false));
                let node_escaped_ur = match slot.row_boundary_key.layer {
                    3 => !ur_collects_above,
                    0 => !ur_collects_nonzero,
                    2 if slot.row_boundary_key.z_index > 0 => !ur_collects_nonzero,
                    2 => !ur_collects_z0,
                    _ => false,
                };
                let ranks: &NodeMap<usize> = if node_escaped_ur {
                    cached_css_paint_ranks(
                        tree,
                        layout,
                        shaders,
                        owner_to_clips,
                        clips,
                        ctxs,
                        NodeIdx::ROOT,
                        &mut rank_cache,
                    )
                } else {
                    cached_css_local_paint_ranks(
                        tree,
                        layout,
                        shaders,
                        owner_to_clips,
                        clips,
                        ctxs,
                        ur,
                        &mut local_rank_cache,
                    )
                };
                let slot_parent = tree.is_alive(slot.parent_id).then_some(slot.parent_id.idx);
                let paint_host = tree
                    .is_alive(slot.paint_host_id)
                    .then_some(slot.paint_host_id.idx);
                let anchor_ref = slot_parent.or(paint_host).unwrap_or(ur);

                let node_clips = |n: NodeIdx| -> bool {
                    is_clipping_box_flags(tree, n)
                        || has_active_shape_clip(owner_to_clips, clips, tree, n)
                };
                let is_enclosing_host = |node: NodeIdx| -> bool {
                    node == ur
                        || paint_host.map_or_else(
                            || slot_parent.is_some_and(|sp| is_ancestor_or_eq(tree, node, sp)),
                            |ph| is_ancestor_or_eq(tree, node, ph),
                        )
                };
                let dep_key_at =
                    |lca: NodeIdx, cache: &mut NodeMap<NodeIsolation>| -> PaintLayerKey {
                        match paint_host {
                            Some(ph) if is_ancestor_or_eq(tree, ph, lca) => slot.host_key,
                            Some(ph) => effective_layer_to_ancestor(
                                ph,
                                lca,
                                tree,
                                layout,
                                shaders,
                                owner_to_clips,
                                clips,
                                ctxs,
                                cache,
                            ),
                            None => slot.row_boundary_key,
                        }
                    };
                // A formerly clipping enclosing stacking context whose clip was removed
                // after `Move` now paints its own background AFTER its negative-z children,
                // so it must not stay in `min_bg_rank` or hoist negative-z flights after it.
                let bg_now_paints_after_neg =
                    |anc: NodeIdx, cache: &mut NodeMap<NodeIsolation>| -> bool {
                        anc != NodeIdx::ROOT
                            && is_enclosing_host(anc)
                            && tree.flags(anc).contains(NodeFlags::IS_STACKING_CTX)
                            && !node_clips(anc)
                            && dep_key_at(anc, cache).layer == 0
                    };

                // Compute the background rank boundary of every enclosing container
                // (`slot_parent..=ur`) that originally painted BEFORE the moved node and
                // still paints before it now, so lowering a successor after `Move` cannot
                // pull the flight behind an opaque ancestor background. Also track the
                // earliest enclosing stacking context that stopped clipping after `Move`
                // so a negative-z flight anchors before its newly unclipped background
                // even when no other successor exists.
                let mut min_bg_rank: Option<usize> = None;
                let mut earliest_unclipped_bg: Option<(usize, NodeIdx)> = None;
                let mut bg_cursor = slot_parent.unwrap_or(ur);
                loop {
                    if slot
                        .snapshot
                        .rank_of
                        .get(&bg_cursor)
                        .is_some_and(|&r| r < slot.departed_rank)
                        && let Some(&anc_cur_rank) = ranks.get(&bg_cursor)
                    {
                        if bg_now_paints_after_neg(bg_cursor, &mut iso_cache) {
                            if !has_asleep_or_collapsed_chain(tree, bg_cursor)
                                && earliest_unclipped_bg.is_none_or(|(best, _)| anc_cur_rank < best)
                            {
                                earliest_unclipped_bg = Some((anc_cur_rank, bg_cursor));
                            }
                        } else {
                            min_bg_rank =
                                Some(min_bg_rank.map_or(anc_cur_rank, |m| m.max(anc_cur_rank)));
                        }
                    }
                    if bg_cursor == ur || bg_cursor.is_none() {
                        break;
                    }
                    bg_cursor = tree.parent(bg_cursor);
                    if bg_cursor.is_none() || !is_ancestor_or_eq(tree, ur, bg_cursor) {
                        if slot
                            .snapshot
                            .rank_of
                            .get(&ur)
                            .is_some_and(|&r| r < slot.departed_rank)
                            && let Some(&ur_cur_rank) = ranks.get(&ur)
                        {
                            if bg_now_paints_after_neg(ur, &mut iso_cache) {
                                if !has_asleep_or_collapsed_chain(tree, ur)
                                    && earliest_unclipped_bg
                                        .is_none_or(|(best, _)| ur_cur_rank < best)
                                {
                                    earliest_unclipped_bg = Some((ur_cur_rank, ur));
                                }
                            } else {
                                min_bg_rank =
                                    Some(min_bg_rank.map_or(ur_cur_rank, |m| m.max(ur_cur_rank)));
                            }
                        }
                        break;
                    }
                }

                // Precompute earliest surviving successor per snapshot suffix and maximum
                // live predecessor rank per snapshot prefix once per `(snapshot, ur, node_escaped_ur)`
                // so multi-transfer batches stay O(N + K) in the common unmutated path.
                let scope_root = if node_escaped_ur { NodeIdx::ROOT } else { ur };
                let snap_ptr = std::rc::Rc::as_ptr(&slot.snapshot) as usize;
                let escape_slot = usize::from(node_escaped_ur);
                let compute_suffix_prefix = || {
                    let order = &slot.snapshot.order;
                    let len = order.len();
                    let mut smin: Vec<SuffixMinEntry> = vec![None; len];
                    let mut running: SuffixMinEntry = None;
                    let mut idx = len;
                    while idx > 0 {
                        idx = idx.saturating_sub(1);
                        if let Some(&cand_id) = order.get(idx)
                            && tree.is_alive(cand_id)
                        {
                            let cand = cand_id.idx;
                            if cand != NodeIdx::ROOT
                                && !(cand == ur && ur_clips)
                                && (if scope_root == NodeIdx::ROOT {
                                    !is_in_vacated_subtree(cand)
                                } else {
                                    is_ancestor_or_eq(tree, scope_root, cand)
                                })
                                && !has_asleep_or_collapsed_chain(tree, cand)
                                && let Some(&cur_rank) = ranks.get(&cand)
                                && running.is_none_or(|(best_rank, _)| cur_rank < best_rank)
                            {
                                running = Some((cur_rank, cand));
                            }
                        }
                        if let Some(cell) = smin.get_mut(idx) {
                            *cell = running;
                        }
                    }
                    let mut pmax: Vec<Option<usize>> = vec![None; len.saturating_add(1)];
                    let mut run_max: Option<usize> = None;
                    for (p_idx, &pred_id) in order.iter().enumerate() {
                        if let Some(cell) = pmax.get_mut(p_idx) {
                            *cell = run_max;
                        }
                        if tree.is_alive(pred_id) {
                            let pred = pred_id.idx;
                            if pred != NodeIdx::ROOT
                                && (if scope_root == NodeIdx::ROOT {
                                    !is_in_vacated_subtree(pred)
                                } else {
                                    is_ancestor_or_eq(tree, scope_root, pred)
                                })
                                && !has_asleep_or_collapsed_chain(tree, pred)
                                && let Some(&cur_rank) = ranks.get(&pred)
                            {
                                run_max = Some(run_max.map_or(cur_rank, |m| m.max(cur_rank)));
                            }
                        }
                    }
                    if let Some(cell) = pmax.get_mut(len) {
                        *cell = run_max;
                    }
                    (smin, pmax)
                };
                let mut fallback_suffix_prefix: Option<SuffixPrefixPair> = None;
                let (suffix_min, prefix_max) = if let Some(by_snap) =
                    suffix_prefix_cache.get_or_default(ur)
                    && let Some(pair_slots) = by_snap.get_or_default(snap_ptr)
                    && let Some(cell) = pair_slots.get_mut(escape_slot)
                {
                    cell.get_or_insert_with(compute_suffix_prefix)
                } else {
                    fallback_suffix_prefix.get_or_insert_with(compute_suffix_prefix)
                };

                // Lazily computed maximum live rank of any unraised surviving predecessor
                // (only populated when an equal-layer candidate's live rank falls at or
                // below `prefix_max[slot.departed_rank]`).
                let mut max_unraised_pred_rank: Option<Option<usize>> = None;
                let mut is_valid_successor = |cand: NodeIdx,
                                              cur_rank: usize,
                                              cache: &mut NodeMap<NodeIsolation>|
                 -> bool {
                    if min_bg_rank.is_some_and(|min_rank| cur_rank <= min_rank) {
                        return false;
                    }
                    let cand_is_slot_anc = cand == ur
                        || slot_parent.is_some_and(|sp| is_ancestor_or_eq(tree, cand, sp));
                    if cand_is_slot_anc && node_clips(cand) {
                        return false;
                    }
                    if is_enclosing_host(cand) {
                        return true;
                    }
                    let mut lca = lowest_common_ancestor(tree, anchor_ref, cand, scope_root);
                    if lca == cand {
                        // `cand` is an ancestor of `slot_parent` strictly below `paint_host`
                        // (e.g. a non-isolated wrapper whose child escaped to `paint_host`).
                        lca = paint_host
                            .filter(|&ph| is_ancestor_or_eq(tree, scope_root, ph))
                            .unwrap_or(scope_root);
                    }
                    let dep_key = dep_key_at(lca, cache);
                    let (cand_key, trap_pred_anc) = effective_layer_and_pred_trap(
                        cand,
                        lca,
                        slot.departed_rank,
                        &slot.snapshot.rank_of,
                        tree,
                        layout,
                        shaders,
                        owner_to_clips,
                        clips,
                        ctxs,
                        cache,
                    );
                    match cand_key.cmp_layer(&dep_key) {
                        std::cmp::Ordering::Less => false,
                        std::cmp::Ordering::Greater => true,
                        std::cmp::Ordering::Equal => {
                            // If `cand` became trapped inside a predecessor ancestor `trap_anc`
                            // on the same layer (e.g. a DOM-earlier static box gained `clip`),
                            // reject `cand` unless `trap_anc` itself was raised to this layer.
                            if let Some(trap_anc) = trap_pred_anc {
                                let trap_raised = snapshot_effective_layer_at_shared_scope(
                                    trap_anc,
                                    lca,
                                    scope_root,
                                    &slot.snapshot,
                                    tree,
                                )
                                .is_some_and(
                                    |(snap_eff, shared_stop)| {
                                        effective_layer_to_ancestor(
                                            trap_anc,
                                            shared_stop,
                                            tree,
                                            layout,
                                            shaders,
                                            owner_to_clips,
                                            clips,
                                            ctxs,
                                            cache,
                                        )
                                        .cmp_layer(&snap_eff)
                                        .is_gt()
                                    },
                                );
                                if !trap_raised {
                                    return false;
                                }
                            }
                            // O(1) fast path: if `cur_rank` exceeds every surviving
                            // predecessor's live rank, no crossing occurred.
                            if prefix_max
                                .get(slot.departed_rank)
                                .copied()
                                .flatten()
                                .is_none_or(|pm| cur_rank > pm)
                            {
                                return true;
                            }
                            let floor = *max_unraised_pred_rank.get_or_insert_with(|| {
                                let mut max_rank: Option<usize> = None;
                                if let Some(preceding) =
                                    slot.snapshot.order.get(..slot.departed_rank)
                                {
                                    for &pred_id in preceding {
                                        if !tree.is_alive(pred_id) {
                                            continue;
                                        }
                                        let pred = pred_id.idx;
                                        if pred == NodeIdx::ROOT
                                            || pred == ur
                                            || slot_parent
                                                .is_some_and(|sp| is_ancestor_or_eq(tree, pred, sp))
                                            || (if scope_root == NodeIdx::ROOT {
                                                is_in_vacated_subtree(pred)
                                            } else {
                                                !is_ancestor_or_eq(tree, scope_root, pred)
                                            })
                                            || has_asleep_or_collapsed_chain(tree, pred)
                                        {
                                            continue;
                                        }
                                        let Some(&p_rank) = ranks.get(&pred) else {
                                            continue;
                                        };
                                        let lca_p = lowest_common_ancestor(
                                            tree, anchor_ref, pred, scope_root,
                                        );
                                        if lca_p == pred {
                                            continue;
                                        }
                                        let dep_p = dep_key_at(lca_p, cache);
                                        let pred_live_key = effective_layer_to_ancestor(
                                            pred,
                                            lca_p,
                                            tree,
                                            layout,
                                            shaders,
                                            owner_to_clips,
                                            clips,
                                            ctxs,
                                            cache,
                                        );
                                        if pred_live_key.cmp_layer(&dep_p).is_gt() {
                                            continue;
                                        }
                                        // Compare effective pre-move vs live layers at the nearest
                                        // paint scope shared by `pred`'s snapshot and live chains
                                        // so nested reparents + raises are never masked by an
                                        // outer stacking context.
                                        if let Some((snap_eff_key, shared_stop)) =
                                            snapshot_effective_layer_at_shared_scope(
                                                pred,
                                                lca_p,
                                                scope_root,
                                                &slot.snapshot,
                                                tree,
                                            )
                                        {
                                            let cmp_live = if shared_stop == lca_p {
                                                pred_live_key
                                            } else {
                                                effective_layer_to_ancestor(
                                                    pred,
                                                    shared_stop,
                                                    tree,
                                                    layout,
                                                    shaders,
                                                    owner_to_clips,
                                                    clips,
                                                    ctxs,
                                                    cache,
                                                )
                                            };
                                            if cmp_live.cmp_layer(&snap_eff_key).is_gt() {
                                                continue;
                                            }
                                        }
                                        max_rank = Some(max_rank.map_or(p_rank, |m| m.max(p_rank)));
                                    }
                                }
                                max_rank
                            });
                            floor.is_none_or(|min_r| cur_rank > min_r)
                        }
                    }
                };

                let next_idx = slot.departed_rank.saturating_add(1);
                let mut best_cand = suffix_min.get(next_idx).copied().flatten();
                if let Some((cand_rank, cand)) = best_cand
                    && !is_valid_successor(cand, cand_rank, &mut iso_cache)
                {
                    // Rare fallback when a successor dropped below the departed paint layer,
                    // crossed an unraised predecessor on the same layer, or an enclosing
                    // container started clipping after `Move`: scan past the invalidated
                    // suffix minimum.
                    best_cand = None;
                    if let Some(following) = slot.snapshot.order.get(next_idx..) {
                        for &cand_id in following {
                            if !tree.is_alive(cand_id) {
                                continue;
                            }
                            let cand = cand_id.idx;
                            if cand == NodeIdx::ROOT
                                || (cand == ur && ur_clips)
                                || (if scope_root == NodeIdx::ROOT {
                                    is_in_vacated_subtree(cand)
                                } else {
                                    !is_ancestor_or_eq(tree, scope_root, cand)
                                })
                                || has_asleep_or_collapsed_chain(tree, cand)
                            {
                                continue;
                            }
                            let Some(&cur_rank) = ranks.get(&cand) else {
                                continue;
                            };
                            if !is_valid_successor(cand, cur_rank, &mut iso_cache) {
                                continue;
                            }
                            if best_cand.is_none_or(|(best_rank, _)| cur_rank < best_rank) {
                                best_cand = Some((cur_rank, cand));
                            }
                        }
                    }
                }
                if let Some((ub_rank, ub_node)) = earliest_unclipped_bg
                    && best_cand.is_none_or(|(best_rank, _)| ub_rank < best_rank)
                {
                    best_cand = Some((ub_rank, ub_node));
                }

                if let Some((_, mut cand)) = best_cand {
                    let cand_is_enclosing_ctx = is_enclosing_host(cand)
                        && (cand == NodeIdx::ROOT
                            || tree.flags(cand).contains(NodeFlags::IS_STACKING_CTX));
                    if cand_is_enclosing_ctx {
                        // A `z < 0` node inside a non-clipping enclosing stacking context `cand`
                        // (`ur` itself or a nested stacking context ancestor) painted BEFORE
                        // `cand`'s own background, but AFTER any surviving more-negative
                        // child `prev_neg` inside `cand` (including former successors that
                        // dropped below the departed layer after `Move`). Anchor after
                        // `prev_neg` if one exists; otherwise `before_buckets[cand]`.
                        let cand_cur_rank = ranks.get(&cand).copied().unwrap_or(0);
                        let dep_cand_key = dep_key_at(cand, &mut iso_cache);
                        let mut latest_prev_neg: Option<(usize, NodeIdx)> = None;
                        for (snap_idx, &node_id) in slot.snapshot.order.iter().enumerate() {
                            if snap_idx == slot.departed_rank || !tree.is_alive(node_id) {
                                continue;
                            }
                            let pred = node_id.idx;
                            if pred == cand
                                || !is_ancestor_or_eq(tree, cand, pred)
                                || has_asleep_or_collapsed_chain(tree, pred)
                            {
                                continue;
                            }
                            let Some(&p_rank) = ranks.get(&pred) else {
                                continue;
                            };
                            if p_rank >= cand_cur_rank
                                || latest_prev_neg.is_some_and(|(best, _)| p_rank <= best)
                            {
                                continue;
                            }
                            let is_neg_before_flight = if snap_idx < slot.departed_rank {
                                effective_layer_to_ancestor(
                                    pred,
                                    cand,
                                    tree,
                                    layout,
                                    shaders,
                                    owner_to_clips,
                                    clips,
                                    ctxs,
                                    &mut iso_cache,
                                )
                                .cmp_layer(&dep_cand_key)
                                .is_le()
                            } else {
                                !is_valid_successor(pred, p_rank, &mut iso_cache)
                            };
                            if is_neg_before_flight {
                                latest_prev_neg = Some((p_rank, pred));
                            }
                        }
                        if let Some((_, mut prev_neg)) = latest_prev_neg {
                            // Lift `prev_neg` to its top-most negative-z sibling root inside
                            // `cand` that actually collects `prev_neg`'s paint layer, so
                            // `after_buckets[prev_neg]` emits outside any clip/opacity/effect
                            // on that sibling's container without pulling it before an escaped
                            // positioned descendant.
                            loop {
                                let parent = tree.parent(prev_neg);
                                if parent.is_none()
                                    || parent == cand
                                    || parent == scope_root
                                    || parent == ur
                                {
                                    break;
                                }
                                if slot_parent.is_some_and(|sp| is_ancestor_or_eq(tree, parent, sp))
                                {
                                    break;
                                }
                                if node_escapes_parent(
                                    prev_neg,
                                    parent,
                                    tree,
                                    layout,
                                    shaders,
                                    owner_to_clips,
                                    clips,
                                    ctxs,
                                    &mut iso_cache,
                                ) {
                                    break;
                                }
                                let Some(&parent_rank) = ranks.get(&parent) else {
                                    break;
                                };
                                if parent_rank >= cand_cur_rank {
                                    break;
                                }
                                let parent_before_flight = match slot.snapshot.rank_of.get(&parent)
                                {
                                    Some(&r) if r < slot.departed_rank => true,
                                    Some(&r) if r > slot.departed_rank => {
                                        !is_valid_successor(parent, parent_rank, &mut iso_cache)
                                    }
                                    _ => false,
                                };
                                if !parent_before_flight {
                                    break;
                                }
                                prev_neg = parent;
                            }
                            let stop_at = if is_ancestor_or_eq(tree, ur, prev_neg) {
                                ur
                            } else {
                                NodeIdx::ROOT
                            };
                            if let Some(host) = highest_hoist_ancestor(
                                tree, transforms, flights, shaders, filters, prev_neg, stop_at,
                            ) {
                                if slot
                                    .snapshot
                                    .rank_of
                                    .get(&host)
                                    .is_some_and(|&r| r < slot.departed_rank)
                                    && !bg_now_paints_after_neg(host, &mut iso_cache)
                                {
                                    push_node_bucket(&mut after_buckets, host, entry);
                                } else {
                                    push_node_bucket(&mut before_buckets, host, entry);
                                }
                            } else {
                                push_node_bucket(&mut after_buckets, prev_neg, entry);
                            }
                        } else {
                            let stop_at = if is_ancestor_or_eq(tree, ur, cand) {
                                ur
                            } else {
                                NodeIdx::ROOT
                            };
                            if let Some(host) = highest_hoist_ancestor(
                                tree, transforms, flights, shaders, filters, cand, stop_at,
                            ) {
                                if slot
                                    .snapshot
                                    .rank_of
                                    .get(&host)
                                    .is_some_and(|&r| r < slot.departed_rank)
                                    && !bg_now_paints_after_neg(host, &mut iso_cache)
                                {
                                    push_node_bucket(&mut after_buckets, host, entry);
                                } else {
                                    push_node_bucket(&mut before_buckets, host, entry);
                                }
                            } else {
                                push_node_bucket(&mut before_buckets, cand, entry);
                            }
                        }
                    } else {
                        // If `cand` sits inside a later sibling subtree (e.g. a negative-z
                        // child of a translucent sibling overlay, or a successor collected by
                        // a predecessor wrapper that was raised above the departed layer) whose
                        // ancestor is not an ancestor of `slot_parent`, anchor before that
                        // sibling root rather than sandwiching inside it.
                        loop {
                            let parent = tree.parent(cand);
                            if parent.is_none() || parent == scope_root || parent == ur {
                                break;
                            }
                            if slot_parent.is_some_and(|sp| is_ancestor_or_eq(tree, parent, sp)) {
                                break;
                            }
                            let Some(&parent_rank) = ranks.get(&parent) else {
                                break;
                            };
                            let parent_after_flight = slot
                                .snapshot
                                .rank_of
                                .get(&parent)
                                .is_some_and(|&r| r > slot.departed_rank)
                                || (!node_escapes_parent(
                                    cand,
                                    parent,
                                    tree,
                                    layout,
                                    shaders,
                                    owner_to_clips,
                                    clips,
                                    ctxs,
                                    &mut iso_cache,
                                ) && is_valid_successor(parent, parent_rank, &mut iso_cache));
                            if !parent_after_flight {
                                break;
                            }
                            cand = parent;
                        }
                        let stop_at = if is_ancestor_or_eq(tree, ur, cand) {
                            ur
                        } else {
                            NodeIdx::ROOT
                        };
                        let hoisted = highest_hoist_ancestor(
                            tree, transforms, flights, shaders, filters, cand, stop_at,
                        );
                        if let Some(host) = hoisted {
                            // When hoisting lands on an ancestor of the departed element
                            // that painted BEFORE it and still paints before it now (e.g.
                            // an opaque lifted Case-A card, clipping ancestor, or
                            // ShaderEffect parent), place the vacated child AFTER `host`
                            // so `host`'s own paint cannot obscure it.
                            if slot_parent.is_some_and(|sp| is_ancestor_or_eq(tree, host, sp))
                                && slot
                                    .snapshot
                                    .rank_of
                                    .get(&host)
                                    .is_none_or(|&r| r < slot.departed_rank)
                                && !bg_now_paints_after_neg(host, &mut iso_cache)
                            {
                                push_node_bucket(&mut after_buckets, host, entry);
                            } else {
                                push_node_bucket(&mut before_buckets, host, entry);
                            }
                        } else {
                            push_node_bucket(&mut before_buckets, cand, entry);
                        }
                    }
                } else if node_escaped_ur
                    && (slot.row_boundary_key.layer == 3
                        || (slot.row_boundary_key.layer == 2 && slot.row_boundary_key.z_index > 0))
                {
                    push_node_bucket(&mut end_buckets, NodeIdx::ROOT, entry);
                } else {
                    push_node_bucket(&mut end_buckets, ur, entry);
                }
                continue;
            }

            let mut chosen_host: Option<(usize, usize, NodeIdx)> = None;
            if let Some(to_row) = flight.to_row_root
                && tree.is_idx_alive(to_row)
            {
                let my_to_rank = cached_css_paint_ranks(
                    tree,
                    layout,
                    shaders,
                    owner_to_clips,
                    clips,
                    ctxs,
                    to_row,
                    &mut rank_cache,
                )
                .get(&flight.to)
                .copied();
                if let Some(my_rank) = my_to_rank {
                    for &(other, other_host) in &case_a {
                        let Some(other_flight) = lifted.get(other.flight_idx) else {
                            continue;
                        };
                        if other.upper_row != Some(ur) || other_flight.to_row_root != Some(to_row) {
                            continue;
                        }
                        let Some(&other_to_rank) = cached_css_paint_ranks(
                            tree,
                            layout,
                            shaders,
                            owner_to_clips,
                            clips,
                            ctxs,
                            to_row,
                            &mut rank_cache,
                        )
                        .get(&other_flight.to) else {
                            continue;
                        };
                        if other_to_rank > my_rank {
                            let other_upper_rank = cached_css_paint_ranks(
                                tree,
                                layout,
                                shaders,
                                owner_to_clips,
                                clips,
                                ctxs,
                                ur,
                                &mut rank_cache,
                            )
                            .get(&other_host)
                            .copied()
                            .unwrap_or(usize::MAX);
                            let cand = (other_to_rank, other_upper_rank, other_host);
                            if chosen_host.is_none_or(|best| (cand.0, cand.1) < (best.0, best.1)) {
                                chosen_host = Some(cand);
                            }
                        }
                    }
                }
            }
            if let Some((_, _, host)) = chosen_host {
                push_node_bucket(&mut before_buckets, host, entry);
            } else {
                push_node_bucket(&mut end_buckets, ur, entry);
            }
        }

        let sort_bucket =
            |entries: &mut Vec<PendingEntry>,
             prefer_upper: bool,
             cache: &mut NodeMap<NodeMap<usize>>| {
                if entries.len() <= 1 {
                    return;
                }
                let Some(first_entry) = entries.first().copied() else {
                    return;
                };
                let Some(first_flight) = lifted.get(first_entry.flight_idx) else {
                    return;
                };
                let common_upper = first_entry.upper_row.filter(|&ur| {
                    tree.is_idx_alive(ur) && entries.iter().all(|e| e.upper_row == Some(ur))
                });
                // When every entry in this bucket carries a pre-move slot from `common_upper`:
                // - Fast path (same shared `Rc` snapshot): `departed_rank` is a strict total order.
                // - Mixed snapshot generations (intervening paint-order edit between moves):
                //   compare each pair in the earlier snapshot where the later-moved element was
                //   still present, avoiding stale cross-snapshot index comparisons.
                if let Some(ur) = common_upper
                    && let Some(first_slot) = first_flight.pre_move_slot.as_ref()
                    && entries.iter().all(|e| {
                        lifted
                            .get(e.flight_idx)
                            .and_then(|f| f.pre_move_slot.as_ref())
                            .is_some_and(|s| {
                                tree.is_alive(s.departed_row_id) && s.departed_row_id.idx == ur
                            })
                    })
                {
                    let all_same_snapshot = entries.iter().all(|e| {
                        lifted
                            .get(e.flight_idx)
                            .and_then(|f| f.pre_move_slot.as_ref())
                            .is_some_and(|s| std::rc::Rc::ptr_eq(&s.snapshot, &first_slot.snapshot))
                    });
                    if all_same_snapshot {
                        crate::compact_sort::sort_by_key(entries, |e| {
                            let dep_rank = lifted
                                .get(e.flight_idx)
                                .and_then(|f| f.pre_move_slot.as_ref())
                                .map_or(usize::MAX, |s| s.departed_rank);
                            (dep_rank, e.flight_idx)
                        });
                    } else {
                        let mut keyed: Vec<(usize, usize, PendingEntry)> = entries
                            .iter()
                            .map(|&e| {
                                let Some(fi) = lifted.get(e.flight_idx) else {
                                    return (usize::MAX, e.flight_idx, e);
                                };
                                let Some(si) = fi.pre_move_slot.as_ref() else {
                                    return (usize::MAX, e.flight_idx, e);
                                };
                                let precede_count = entries
                                    .iter()
                                    .filter(|&&other| {
                                        if other.flight_idx == e.flight_idx {
                                            return false;
                                        }
                                        let Some(fj) = lifted.get(other.flight_idx) else {
                                            return false;
                                        };
                                        let Some(sj) = fj.pre_move_slot.as_ref() else {
                                            return false;
                                        };
                                        if std::rc::Rc::ptr_eq(&sj.snapshot, &si.snapshot) {
                                            sj.departed_rank < si.departed_rank
                                        } else if sj.snapshot.snapshot_gen
                                            < si.snapshot.snapshot_gen
                                        {
                                            // `sj` was captured while `fi.element` was still in `ur`.
                                            sj.snapshot
                                                .rank_of
                                                .get(&fi.element)
                                                .is_some_and(|&ri| sj.departed_rank < ri)
                                        } else {
                                            // `si` was captured while `fj.element` was still in `ur`.
                                            si.snapshot
                                                .rank_of
                                                .get(&fj.element)
                                                .is_some_and(|&rj| rj < si.departed_rank)
                                        }
                                    })
                                    .count();
                                (precede_count, e.flight_idx, e)
                            })
                            .collect();
                        crate::compact_sort::sort_by_key(&mut keyed, |&(prec, f_idx, _)| {
                            (prec, f_idx)
                        });
                        entries.clear();
                        entries.extend(keyed.into_iter().map(|(_, _, e)| e));
                    }
                    return;
                }
                let same_anchor = entries.iter().all(|e| {
                    lifted
                        .get(e.flight_idx)
                        .is_some_and(|f| f.anchor == first_flight.anchor)
                });
                if prefer_upper && same_anchor {
                    crate::compact_sort::sort_by_key(entries, |e| e.flight_idx);
                    return;
                }
                let common_to = first_flight.to_row_root.filter(|&tr| {
                    tree.is_idx_alive(tr)
                        && entries.iter().all(|e| {
                            lifted
                                .get(e.flight_idx)
                                .is_some_and(|f| f.to_row_root == Some(tr))
                        })
                });
                if prefer_upper {
                    let rank_root = common_upper.unwrap_or(NodeIdx::ROOT);
                    let ranks = cached_css_paint_ranks(
                        tree,
                        layout,
                        shaders,
                        owner_to_clips,
                        clips,
                        ctxs,
                        rank_root,
                        cache,
                    );
                    crate::compact_sort::sort_by_key(entries, |e| {
                        let Some(f) = lifted.get(e.flight_idx) else {
                            return (usize::MAX, 2u8, usize::MAX, e.flight_idx);
                        };
                        if let Some(&anchor_rank) = ranks.get(&f.anchor) {
                            // Case-A own anchor (sub-order 0) always precedes any vacated
                            // child hoisted onto the same ancestor (sub-order 1).
                            (anchor_rank, 0u8, 0usize, e.flight_idx)
                        } else if let Some(slot) = f.pre_move_slot.as_ref()
                            && tree.is_alive(slot.parent_id)
                            && let Some(&parent_rank) = ranks.get(&slot.parent_id.idx)
                        {
                            (parent_rank, 1u8, slot.departed_rank, e.flight_idx)
                        } else {
                            (usize::MAX, 2u8, usize::MAX, e.flight_idx)
                        }
                    });
                } else if let Some(tr) = common_to {
                    let ranks = cached_css_paint_ranks(
                        tree,
                        layout,
                        shaders,
                        owner_to_clips,
                        clips,
                        ctxs,
                        tr,
                        cache,
                    );
                    crate::compact_sort::sort_by_key(entries, |e| {
                        let rank = lifted
                            .get(e.flight_idx)
                            .and_then(|f| ranks.get(&f.to))
                            .copied()
                            .unwrap_or(usize::MAX);
                        (rank, e.flight_idx)
                    });
                } else if let Some(ur) = common_upper {
                    let ranks = cached_css_paint_ranks(
                        tree,
                        layout,
                        shaders,
                        owner_to_clips,
                        clips,
                        ctxs,
                        ur,
                        cache,
                    );
                    crate::compact_sort::sort_by_key(entries, |e| {
                        let rank = lifted
                            .get(e.flight_idx)
                            .and_then(|f| ranks.get(&f.anchor))
                            .copied()
                            .unwrap_or(usize::MAX);
                        (rank, e.flight_idx)
                    });
                } else {
                    crate::compact_sort::sort_by_key(entries, |e| e.flight_idx);
                }
            };

        let mut plan = Self::default();
        let mut sig_keys: Vec<(u8, u32, FlightSlot, Vec<NodeIdx>)> = Vec::new();

        for (host, mut entries) in before_buckets.drain_pairs() {
            sort_bucket(&mut entries, false, &mut rank_cache);
            let nodes: Vec<NodeIdx> = entries
                .into_iter()
                .filter_map(|e| lifted.get(e.flight_idx).map(|f| f.element))
                .collect();
            sig_keys.push((0, host.0, FlightSlot::Before(host), nodes.clone()));
            plan.before.insert(host, nodes);
        }
        for (host, mut entries) in after_buckets.drain_pairs() {
            sort_bucket(&mut entries, true, &mut rank_cache);
            let nodes: Vec<NodeIdx> = entries
                .into_iter()
                .filter_map(|e| lifted.get(e.flight_idx).map(|f| f.element))
                .collect();
            sig_keys.push((1, host.0, FlightSlot::AtOrAfter(host), nodes.clone()));
            plan.at_or_after.insert(host, nodes);
        }
        for (container, mut entries) in end_buckets.drain_pairs() {
            sort_bucket(&mut entries, false, &mut rank_cache);
            let nodes: Vec<NodeIdx> = entries
                .into_iter()
                .filter_map(|e| lifted.get(e.flight_idx).map(|f| f.element))
                .collect();
            sig_keys.push((
                2,
                container.0,
                FlightSlot::EndOfContainer(container),
                nodes.clone(),
            ));
            plan.end_of_container.insert(container, nodes);
        }

        crate::compact_sort::sort_by_key(&mut sig_keys, |(kind, id, _, _)| (*kind, *id));
        for (_, _, slot, nodes) in sig_keys {
            for node in nodes {
                plan.signature.push((node, slot));
            }
        }
        plan
    }
}

fn is_ancestor_or_eq(tree: &TreeTable, ancestor: NodeIdx, node: NodeIdx) -> bool {
    let mut cursor = node;
    while cursor.is_some() {
        if cursor == ancestor {
            return true;
        }
        cursor = tree.parent(cursor);
    }
    false
}

fn lowest_common_ancestor(tree: &TreeTable, a: NodeIdx, b: NodeIdx, stop_root: NodeIdx) -> NodeIdx {
    let mut cursor = a;
    while cursor.is_some() && cursor != stop_root && cursor != NodeIdx::ROOT {
        if is_ancestor_or_eq(tree, cursor, b) {
            return cursor;
        }
        cursor = tree.parent(cursor);
    }
    stop_root
}

#[allow(clippy::too_many_arguments)]
fn node_escapes_parent(
    node: NodeIdx,
    parent: NodeIdx,
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    iso_cache: &mut NodeMap<NodeIsolation>,
) -> bool {
    if parent == NodeIdx::ROOT || tree.flags(parent).contains(NodeFlags::IS_STACKING_CTX) {
        return false;
    }
    let parent_ctx = tree.stacking_ctx(parent);
    let (layer, z_index, _, _) = sibling_paint_key(tree, layout, ctxs, parent_ctx, node, 0);
    let iso = iso_cache
        .get_or_insert_with(parent, || {
            node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, parent)
        })
        .copied()
        .unwrap_or(NodeIsolation::None);
    match iso {
        NodeIsolation::Full => false,
        NodeIsolation::ClipAllowsAbove => layer == 3,
        NodeIsolation::None if is_positioned_box(tree, layout, parent) => {
            layer == 0 || layer == 3 || (layer == 2 && z_index > 0)
        }
        NodeIsolation::None => layer != 1,
    }
}

fn snapshot_effective_layer_at_shared_scope(
    node: NodeIdx,
    stop_anc: NodeIdx,
    scope_root: NodeIdx,
    snapshot: &DepartedRowSnapshot,
    tree: &TreeTable,
) -> Option<(PaintLayerKey, NodeIdx)> {
    let idx = *snapshot.rank_of.get(&node)?;
    let mut key = *snapshot.paint_keys.get(idx)?;
    let mut parent = *snapshot.parents.get(idx)?;
    while parent.is_some()
        && parent != stop_anc
        && parent != scope_root
        && parent != NodeIdx::ROOT
        && !is_ancestor_or_eq(tree, parent, stop_anc)
    {
        let Some(&p_idx) = snapshot.rank_of.get(&parent) else {
            break;
        };
        let p_iso = *snapshot.isolations.get(p_idx)?;
        let escapes = match p_iso {
            SnapIsolation::Full => false,
            SnapIsolation::ClipAllowsAbove => key.layer == 3,
            SnapIsolation::PositionedAuto => {
                key.layer == 0 || key.layer == 3 || (key.layer == 2 && key.z_index > 0)
            }
            SnapIsolation::None => key.layer != 1,
        };
        let grand = *snapshot.parents.get(p_idx)?;
        if !escapes {
            key = *snapshot.paint_keys.get(p_idx)?;
        }
        parent = grand;
    }
    let shared_stop = if parent == stop_anc
        || parent == scope_root
        || (parent.is_some() && is_ancestor_or_eq(tree, parent, stop_anc))
    {
        parent
    } else {
        scope_root
    };
    Some((key, shared_stop))
}

#[allow(clippy::too_many_arguments)]
fn effective_layer_to_ancestor(
    node: NodeIdx,
    stop_anc: NodeIdx,
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    iso_cache: &mut NodeMap<NodeIsolation>,
) -> PaintLayerKey {
    effective_layer_walk(
        node,
        stop_anc,
        None,
        tree,
        layout,
        shaders,
        owner_to_clips,
        clips,
        ctxs,
        iso_cache,
    )
    .0
}

#[allow(clippy::too_many_arguments)]
fn effective_layer_and_pred_trap(
    node: NodeIdx,
    stop_anc: NodeIdx,
    departed_rank: usize,
    snapshot_rank_of: &nux_render_api::compact_hash_map::CompactU64HashMap<NodeIdx, usize>,
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    iso_cache: &mut NodeMap<NodeIsolation>,
) -> (PaintLayerKey, Option<NodeIdx>) {
    effective_layer_walk(
        node,
        stop_anc,
        Some((departed_rank, snapshot_rank_of)),
        tree,
        layout,
        shaders,
        owner_to_clips,
        clips,
        ctxs,
        iso_cache,
    )
}

#[allow(clippy::too_many_arguments)]
fn effective_layer_walk(
    node: NodeIdx,
    stop_anc: NodeIdx,
    pred_trap_check: Option<(
        usize,
        &nux_render_api::compact_hash_map::CompactU64HashMap<NodeIdx, usize>,
    )>,
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    iso_cache: &mut NodeMap<NodeIsolation>,
) -> (PaintLayerKey, Option<NodeIdx>) {
    let mut parent = tree.parent(node);
    let parent_ctx = if parent.is_some() {
        tree.stacking_ctx(parent)
    } else {
        StackingCtxId::ROOT
    };
    let (mut layer, mut z_index, mut above_rank, _) =
        sibling_paint_key(tree, layout, ctxs, parent_ctx, node, 0);
    let mut trapped_in_pred_anc: Option<NodeIdx> = None;
    while parent.is_some() && parent != stop_anc && parent != NodeIdx::ROOT {
        // Skip `node_isolation_kind` for stacking contexts (nothing escapes) and
        // cache it for non-context ancestors so wide lowered containers stay O(N).
        let escapes_anc = if tree.flags(parent).contains(NodeFlags::IS_STACKING_CTX) {
            false
        } else {
            let anc_iso = iso_cache
                .get_or_insert_with(parent, || {
                    node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, parent)
                })
                .copied()
                .unwrap_or(NodeIsolation::None);
            match anc_iso {
                NodeIsolation::Full => false,
                NodeIsolation::ClipAllowsAbove => layer == 3,
                NodeIsolation::None if is_positioned_box(tree, layout, parent) => {
                    layer == 0 || layer == 3 || (layer == 2 && z_index > 0)
                }
                NodeIsolation::None => layer != 1,
            }
        };
        let grand = tree.parent(parent);
        if !escapes_anc {
            if let Some((dep_rank, rank_of)) = pred_trap_check
                && rank_of.get(&parent).is_some_and(|&r| r < dep_rank)
            {
                trapped_in_pred_anc = Some(parent);
            }
            let grand_ctx = if grand.is_some() {
                tree.stacking_ctx(grand)
            } else {
                StackingCtxId::ROOT
            };
            let (p_layer, p_z, p_above, _) =
                sibling_paint_key(tree, layout, ctxs, grand_ctx, parent, 0);
            layer = p_layer;
            z_index = p_z;
            above_rank = p_above;
        }
        parent = grand;
    }
    (
        PaintLayerKey::new(layer, z_index, above_rank),
        trapped_in_pred_anc,
    )
}

fn has_asleep_or_collapsed_chain(tree: &TreeTable, node: NodeIdx) -> bool {
    let mut cursor = node;
    while cursor.is_some() {
        let flags = tree.flags(cursor);
        if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
            return true;
        }
        cursor = tree.parent(cursor);
    }
    false
}

/// Returns `true` when `node` is a non-root `Box` with `opacity < 1.0` that
/// establishes an isolated opacity group (CSS group opacity).
#[inline]
fn node_has_opacity_isolation(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    node: NodeIdx,
) -> bool {
    node != NodeIdx::ROOT
        && tree.kind(node) == NodeKind::Box
        && layout.has_css_style(BoxId(tree.payload(node)))
        && transforms.effective_opacity(node) < 1.0
}

/// Find the highest strict ancestor of `anchor` strictly below `stop_at` that
/// owns a direct `ShaderEffect` or is itself a lifted flight root.
/// Translucent opacity wrappers are intentionally NOT hoisted past here so
/// lifted flights remain in their anchor's paint order and trigger the
/// sandwiched-flight isolation bypass per `docs/CSS_LAYOUT.md:421`.
fn highest_hoist_ancestor(
    tree: &TreeTable,
    _transforms: &TransformTable,
    flights: &FlightTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    anchor: NodeIdx,
    stop_at: NodeIdx,
) -> Option<NodeIdx> {
    let mut hoist = None;
    let mut cursor = tree.parent(anchor);
    while cursor.is_some() && cursor != stop_at {
        if flights.is_surface_lifted(cursor)
            || !collect_direct_shader_effects(tree, shaders, cursor).is_empty()
            || filters
                .active_element_filter_for(cursor, tree, None)
                .is_some()
        {
            hoist = Some(cursor);
        }
        cursor = tree.parent(cursor);
    }
    hoist
}

#[inline]
fn is_positioned_box(tree: &TreeTable, layout: &LayoutTable, node: NodeIdx) -> bool {
    tree.kind(node) == NodeKind::Box && layout.is_positioned(BoxId(tree.payload(node)))
}

#[inline]
fn is_viewport_box(tree: &TreeTable, layout: &LayoutTable, node: NodeIdx) -> bool {
    tree.kind(node) == NodeKind::Box && layout.is_viewport(BoxId(tree.payload(node)))
}

#[inline]
fn is_clipping_box_flags(tree: &TreeTable, node: NodeIdx) -> bool {
    tree.kind(node) == NodeKind::Box
        && tree
            .flags(node)
            .intersects(NodeFlags(NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0))
}

#[inline]
fn resolve_clip_shape_node(tree: &TreeTable, src: NodeIdx) -> Option<NodeIdx> {
    if !tree.is_idx_alive(src) {
        return None;
    }
    if tree.kind(src) == NodeKind::Shape {
        return Some(src);
    }
    let mut sub = tree.first_child(src);
    while sub.is_some() {
        if tree.kind(sub) == NodeKind::Shape {
            return Some(sub);
        }
        sub = tree.next_sibling(sub);
    }
    None
}

#[inline]
fn has_active_shape_clip(
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    tree: &TreeTable,
    owner: NodeIdx,
) -> bool {
    if owner_to_clips.is_empty() {
        return false;
    }
    let Some(ids) = owner_to_clips.get(&owner) else {
        return false;
    };
    ids.iter().any(|&cid| {
        clips.get(cid as usize).is_some_and(|clip| {
            clip.alive
                && clip.is_visible
                && clip
                    .source_node
                    .is_some_and(|src| resolve_clip_shape_node(tree, src).is_some())
        })
    })
}

/// Zero-allocation check matching `!collect_direct_shader_effects(tree, shaders, parent).is_empty()`.
#[inline]
pub(crate) fn has_active_direct_shader_effect(
    tree: &TreeTable,
    shaders: &ShaderTable,
    parent: NodeIdx,
) -> bool {
    let mut c = tree.first_child(parent);
    while c.is_some() {
        if tree.kind(c) == NodeKind::ShaderEffect
            && !tree.flags(c).intersects(NodeFlags::ASLEEP)
            && !tree.flags(c).intersects(NodeFlags::COLLAPSED)
            && shaders.is_effect_active(ShaderId(tree.payload(c)))
        {
            return true;
        }
        c = tree.next_sibling(c);
    }
    false
}

/// Stacking isolation kind for a non-stacking-context node, shared by paint
/// order, paint-rank calculation, and hit testing (`docs/CSS_LAYOUT.md §4.4`,
/// `docs/live-moves.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum NodeIsolation {
    /// Non-isolating wrapper: positioned & stacking-context descendants escape.
    None,
    /// Clipped non-viewport box without an active `ShaderEffect`: isolates
    /// negative, zero, and ordinary positive stacking layers inside the clip,
    /// while `fadeOutside == 3` above-list contexts still hoist past the clip.
    ClipAllowsAbove,
    /// `position: viewport` box or active `ShaderEffect` owner: keeps its
    /// entire subtree atomic (nothing escapes).
    Full,
}

#[inline]
fn node_isolation_kind(
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    node: NodeIdx,
) -> NodeIsolation {
    if has_active_direct_shader_effect(tree, shaders, node) || is_viewport_box(tree, layout, node) {
        return NodeIsolation::Full;
    }
    if is_clipping_box_flags(tree, node) || has_active_shape_clip(owner_to_clips, clips, tree, node)
    {
        return NodeIsolation::ClipAllowsAbove;
    }
    NodeIsolation::None
}

#[inline]
fn sibling_paint_key(
    tree: &TreeTable,
    layout: &LayoutTable,
    ctxs: &[StackingCtx],
    parent_ctx: StackingCtxId,
    node: NodeIdx,
    dom_idx: usize,
) -> (u8, i32, f32, usize) {
    let flags = tree.flags(node);
    let ctx_id = tree.stacking_ctx(node);
    if flags.contains(NodeFlags::IS_STACKING_CTX)
        && ctx_id != parent_ctx
        && let Some(c) = ctxs.get(ctx_id.as_usize()).filter(|c| c.alive)
    {
        let (layer, rank) = if c.fade_outside == 3 {
            (3, c.above_rank)
        } else if c.z_index < 0 {
            (0, 0.0)
        } else {
            // Only `fadeOutside == 3` orders by `above_rank`; ordinary z-index
            // and z-level 0 contexts tie-break strictly by tree order.
            (2, 0.0)
        };
        return (layer, c.z_index, rank, dom_idx);
    }
    if is_positioned_box(tree, layout, node) {
        return (2, 0, 0.0, dom_idx);
    }
    (1, 0, 0.0, dom_idx)
}

#[allow(clippy::too_many_arguments)]
fn later_row_in_paint_order(
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    a: NodeIdx,
    b: NodeIdx,
    rank_cache: &mut NodeMap<NodeMap<usize>>,
) -> NodeIdx {
    if a == b {
        return a;
    }
    let pa = tree.parent(a);
    let pb = tree.parent(b);
    if pa.is_some() && pa == pb {
        let parent_ctx = tree.stacking_ctx(pa);
        let key_of = |node: NodeIdx| -> (u8, i32, f32, usize) {
            let mut sib_idx = 0usize;
            let mut cur = tree.first_child(pa);
            while cur.is_some() && cur != node {
                sib_idx = sib_idx.saturating_add(1);
                cur = tree.next_sibling(cur);
            }
            sibling_paint_key(tree, layout, ctxs, parent_ctx, node, sib_idx)
        };
        let ka = key_of(a);
        let kb = key_of(b);
        let ord =
            ka.0.cmp(&kb.0)
                .then(ka.1.cmp(&kb.1))
                .then(ka.2.total_cmp(&kb.2))
                .then(ka.3.cmp(&kb.3));
        return if ord.is_gt() { a } else { b };
    }
    let root_ranks = rank_cache
        .get_or_insert_with(NodeIdx::ROOT, || {
            let mut ranks = NodeMap::new();
            let mut next_rank = 0usize;
            assign_css_paint_ranks(
                tree,
                layout,
                shaders,
                owner_to_clips,
                clips,
                ctxs,
                NodeIdx::ROOT,
                &mut next_rank,
                &mut ranks,
            );
            ranks
        })
        .map_or(&EMPTY_NODE_RANKS, |r| &*r);
    let ra = root_ranks.get(&a).copied().unwrap_or(0);
    let rb = root_ranks.get(&b).copied().unwrap_or(0);
    if ra > rb { a } else { b }
}

#[allow(clippy::too_many_arguments)]
fn cached_css_paint_ranks<'a>(
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    root: NodeIdx,
    cache: &'a mut NodeMap<NodeMap<usize>>,
) -> &'a NodeMap<usize> {
    cache
        .get_or_insert_with(root, || {
            let mut ranks = NodeMap::new();
            let mut next_rank = 0usize;
            assign_css_paint_ranks(
                tree,
                layout,
                shaders,
                owner_to_clips,
                clips,
                ctxs,
                root,
                &mut next_rank,
                &mut ranks,
            );
            ranks
        })
        .map_or(&EMPTY_NODE_RANKS, |r| &*r)
}

#[allow(clippy::too_many_arguments)]
fn cached_css_local_paint_ranks<'a>(
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    root: NodeIdx,
    cache: &'a mut NodeMap<NodeMap<usize>>,
) -> &'a NodeMap<usize> {
    cache
        .get_or_insert_with(root, || {
            let mut ranks = NodeMap::new();
            let mut next_rank = 0usize;
            assign_css_local_paint_ranks(
                tree,
                layout,
                shaders,
                owner_to_clips,
                clips,
                ctxs,
                root,
                &mut next_rank,
                &mut ranks,
            );
            ranks
        })
        .map_or(&EMPTY_NODE_RANKS, |r| &*r)
}

/// Assign monotonically increasing CSS paint-order ranks to `root` and only the
/// awake, non-collapsed descendants that paint *locally* inside `root` given
/// `root`'s actual CSS stacking isolation (excluding children that escape into
/// an ancestor stacking context such as `NodeIdx::ROOT`).
#[allow(clippy::too_many_arguments)]
fn assign_css_local_paint_ranks(
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    root: NodeIdx,
    next_rank: &mut usize,
    out: &mut NodeMap<usize>,
) {
    let root_is_ctx =
        root == NodeIdx::ROOT || tree.flags(root).contains(NodeFlags::IS_STACKING_CTX);
    let iso = node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, root);
    let collect_z0 =
        root_is_ctx || iso != NodeIsolation::None || is_positioned_box(tree, layout, root);
    let collect_nonzero = root_is_ctx || iso != NodeIsolation::None;
    let collect_above = root_is_ctx || iso == NodeIsolation::Full;
    assign_css_paint_ranks_inner(
        tree,
        layout,
        shaders,
        owner_to_clips,
        clips,
        ctxs,
        root,
        collect_z0,
        collect_nonzero,
        collect_above,
        next_rank,
        out,
    );
}

#[derive(Clone, Copy)]
enum RankZ0 {
    Ctx(NodeIdx),
    PositionedAuto(NodeIdx),
}

#[derive(Clone, Copy)]
enum RankFlow {
    Node(NodeIdx),
    Isolated(NodeIdx, NodeIsolation),
}

/// Assign monotonically increasing CSS paint-order ranks to `root` and all
/// awake, non-collapsed descendants (without skipping lifted nodes).
#[allow(clippy::too_many_arguments)]
fn assign_css_paint_ranks(
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    root: NodeIdx,
    next_rank: &mut usize,
    out: &mut NodeMap<usize>,
) {
    assign_css_paint_ranks_inner(
        tree,
        layout,
        shaders,
        owner_to_clips,
        clips,
        ctxs,
        root,
        true,
        true,
        true,
        next_rank,
        out,
    );
}

#[allow(clippy::too_many_arguments)]
fn hoist_rank_escaped(
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    parent: NodeIdx,
    current_ctx: StackingCtxId,
    mut neg_out: Option<&mut Vec<(i32, usize, NodeIdx)>>,
    mut gt0_out: Option<&mut Vec<(i32, usize, NodeIdx)>>,
    mut above_out: Option<&mut Vec<(i32, f32, usize, NodeIdx)>>,
) {
    if neg_out.is_none() && gt0_out.is_none() && above_out.is_none() {
        return;
    }
    let mut child = tree.first_child(parent);
    while child.is_some() {
        let flags = tree.flags(child);
        if !flags.intersects(NodeFlags::ASLEEP) && !flags.intersects(NodeFlags::COLLAPSED) {
            let child_ctx = tree.stacking_ctx(child);
            if flags.contains(NodeFlags::IS_STACKING_CTX) && child_ctx != current_ctx {
                if let Some(c) = ctxs.get(child_ctx.as_usize()).filter(|c| c.alive) {
                    if c.fade_outside == 3 {
                        if let Some(buf) = above_out.as_deref_mut() {
                            buf.push((c.z_index, c.above_rank, buf.len(), child));
                        }
                    } else if c.z_index < 0 {
                        if let Some(buf) = neg_out.as_deref_mut() {
                            buf.push((c.z_index, buf.len(), child));
                        }
                    } else if c.z_index > 0
                        && let Some(buf) = gt0_out.as_deref_mut()
                    {
                        buf.push((c.z_index, buf.len(), child));
                    }
                }
            } else {
                match node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, child) {
                    NodeIsolation::Full => {}
                    NodeIsolation::ClipAllowsAbove => {
                        if above_out.is_some() {
                            hoist_rank_escaped(
                                tree,
                                layout,
                                shaders,
                                owner_to_clips,
                                clips,
                                ctxs,
                                child,
                                current_ctx,
                                None,
                                None,
                                above_out.as_deref_mut(),
                            );
                        }
                    }
                    NodeIsolation::None => {
                        hoist_rank_escaped(
                            tree,
                            layout,
                            shaders,
                            owner_to_clips,
                            clips,
                            ctxs,
                            child,
                            current_ctx,
                            neg_out.as_deref_mut(),
                            gt0_out.as_deref_mut(),
                            above_out.as_deref_mut(),
                        );
                    }
                }
            }
        }
        child = tree.next_sibling(child);
    }
}

#[allow(clippy::too_many_arguments)]
fn assign_css_paint_ranks_inner(
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    ctxs: &[StackingCtx],
    root: NodeIdx,
    collect_z0: bool,
    collect_nonzero: bool,
    collect_above: bool,
    next_rank: &mut usize,
    out: &mut NodeMap<usize>,
) {
    if !tree.is_idx_alive(root) {
        return;
    }
    let flags = tree.flags(root);
    if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
        return;
    }
    let root_is_stacking_ctx = root == NodeIdx::ROOT || flags.contains(NodeFlags::IS_STACKING_CTX);
    let root_clips = root != NodeIdx::ROOT
        && (is_clipping_box_flags(tree, root)
            || has_active_shape_clip(owner_to_clips, clips, tree, root));
    // Match `rebuild_dirty`: clipping stacking contexts paint their own BoxPaint
    // and push their clip BEFORE negative-z children (`split_at = owner_prefix_len`),
    // while non-clipping stacking contexts paint negative-z children behind them.
    let root_paints_before_neg = !root_is_stacking_ctx || root_clips;
    if root_paints_before_neg {
        out.insert(root, *next_rank);
        *next_rank = next_rank.saturating_add(1);
    }

    let current_ctx = tree.stacking_ctx(root);
    let mut neg_ctxs: Vec<(i32, usize, NodeIdx)> = Vec::new();
    let mut pos_z0: Vec<RankZ0> = Vec::new();
    let mut pos_gt0: Vec<(i32, usize, NodeIdx)> = Vec::new();
    let mut pos_above: Vec<(i32, f32, usize, NodeIdx)> = Vec::new();
    let mut flow_nodes: Vec<RankFlow> = Vec::new();

    #[allow(clippy::too_many_arguments)]
    fn walk_flow(
        tree: &TreeTable,
        layout: &LayoutTable,
        shaders: &ShaderTable,
        owner_to_clips: &NodeMap<Vec<u32>>,
        clips: &[ClipEntry],
        ctxs: &[StackingCtx],
        parent: NodeIdx,
        current_ctx: StackingCtxId,
        flow_nodes: &mut Vec<RankFlow>,
        mut neg_out: Option<&mut Vec<(i32, usize, NodeIdx)>>,
        mut pos_z0: Option<&mut Vec<RankZ0>>,
        mut gt0_out: Option<&mut Vec<(i32, usize, NodeIdx)>>,
        mut above_out: Option<&mut Vec<(i32, f32, usize, NodeIdx)>>,
    ) {
        let mut child = tree.first_child(parent);
        while child.is_some() {
            let flags = tree.flags(child);
            if !flags.intersects(NodeFlags::ASLEEP) && !flags.intersects(NodeFlags::COLLAPSED) {
                let child_ctx = tree.stacking_ctx(child);
                if flags.contains(NodeFlags::IS_STACKING_CTX) && child_ctx != current_ctx {
                    if let Some(c) = ctxs.get(child_ctx.as_usize()).filter(|c| c.alive) {
                        if c.fade_outside == 3 {
                            if let Some(buf) = above_out.as_deref_mut() {
                                buf.push((c.z_index, c.above_rank, buf.len(), child));
                            }
                        } else if c.z_index < 0 {
                            if let Some(buf) = neg_out.as_deref_mut() {
                                buf.push((c.z_index, buf.len(), child));
                            }
                        } else if c.z_index > 0 {
                            if let Some(buf) = gt0_out.as_deref_mut() {
                                buf.push((c.z_index, buf.len(), child));
                            }
                        } else if let Some(buf) = pos_z0.as_deref_mut() {
                            buf.push(RankZ0::Ctx(child));
                        }
                    }
                } else if is_positioned_box(tree, layout, child) {
                    if let Some(buf) = pos_z0.as_deref_mut() {
                        buf.push(RankZ0::PositionedAuto(child));
                    }
                    match node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, child) {
                        NodeIsolation::Full => {}
                        NodeIsolation::ClipAllowsAbove => {
                            if above_out.is_some() {
                                hoist_rank_escaped(
                                    tree,
                                    layout,
                                    shaders,
                                    owner_to_clips,
                                    clips,
                                    ctxs,
                                    child,
                                    current_ctx,
                                    None,
                                    None,
                                    above_out.as_deref_mut(),
                                );
                            }
                        }
                        NodeIsolation::None => {
                            hoist_rank_escaped(
                                tree,
                                layout,
                                shaders,
                                owner_to_clips,
                                clips,
                                ctxs,
                                child,
                                current_ctx,
                                neg_out.as_deref_mut(),
                                gt0_out.as_deref_mut(),
                                above_out.as_deref_mut(),
                            );
                        }
                    }
                } else {
                    let iso =
                        node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, child);
                    if iso != NodeIsolation::None {
                        flow_nodes.push(RankFlow::Isolated(child, iso));
                        if iso == NodeIsolation::ClipAllowsAbove && above_out.is_some() {
                            hoist_rank_escaped(
                                tree,
                                layout,
                                shaders,
                                owner_to_clips,
                                clips,
                                ctxs,
                                child,
                                current_ctx,
                                None,
                                None,
                                above_out.as_deref_mut(),
                            );
                        }
                    } else {
                        flow_nodes.push(RankFlow::Node(child));
                        walk_flow(
                            tree,
                            layout,
                            shaders,
                            owner_to_clips,
                            clips,
                            ctxs,
                            child,
                            current_ctx,
                            flow_nodes,
                            neg_out.as_deref_mut(),
                            pos_z0.as_deref_mut(),
                            gt0_out.as_deref_mut(),
                            above_out.as_deref_mut(),
                        );
                    }
                }
            }
            child = tree.next_sibling(child);
        }
    }

    walk_flow(
        tree,
        layout,
        shaders,
        owner_to_clips,
        clips,
        ctxs,
        root,
        current_ctx,
        &mut flow_nodes,
        collect_nonzero.then_some(&mut neg_ctxs),
        collect_z0.then_some(&mut pos_z0),
        collect_nonzero.then_some(&mut pos_gt0),
        collect_above.then_some(&mut pos_above),
    );

    crate::compact_sort::sort_by(&mut neg_ctxs, |a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    crate::compact_sort::sort_by(&mut pos_gt0, |a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    crate::compact_sort::sort_by(&mut pos_above, |a, b| {
        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
    });

    for &(_, _, child_owner) in &neg_ctxs {
        assign_css_paint_ranks_inner(
            tree,
            layout,
            shaders,
            owner_to_clips,
            clips,
            ctxs,
            child_owner,
            true,
            true,
            true,
            next_rank,
            out,
        );
    }
    if !root_paints_before_neg {
        out.insert(root, *next_rank);
        *next_rank = next_rank.saturating_add(1);
    }
    for entry in flow_nodes {
        match entry {
            RankFlow::Node(node) => {
                out.insert(node, *next_rank);
                *next_rank = next_rank.saturating_add(1);
            }
            RankFlow::Isolated(node, iso) => {
                assign_css_paint_ranks_inner(
                    tree,
                    layout,
                    shaders,
                    owner_to_clips,
                    clips,
                    ctxs,
                    node,
                    true,
                    true,
                    iso == NodeIsolation::Full,
                    next_rank,
                    out,
                );
            }
        }
    }
    for item in pos_z0 {
        match item {
            RankZ0::Ctx(child_owner) => {
                assign_css_paint_ranks_inner(
                    tree,
                    layout,
                    shaders,
                    owner_to_clips,
                    clips,
                    ctxs,
                    child_owner,
                    true,
                    true,
                    true,
                    next_rank,
                    out,
                );
            }
            RankZ0::PositionedAuto(child_pos) => {
                let iso =
                    node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, child_pos);
                assign_css_paint_ranks_inner(
                    tree,
                    layout,
                    shaders,
                    owner_to_clips,
                    clips,
                    ctxs,
                    child_pos,
                    true,
                    iso != NodeIsolation::None,
                    iso == NodeIsolation::Full,
                    next_rank,
                    out,
                );
            }
        }
    }
    for &(_, _, child_owner) in &pos_gt0 {
        assign_css_paint_ranks_inner(
            tree,
            layout,
            shaders,
            owner_to_clips,
            clips,
            ctxs,
            child_owner,
            true,
            true,
            true,
            next_rank,
            out,
        );
    }
    for &(_, _, _, child_owner) in &pos_above {
        assign_css_paint_ranks_inner(
            tree,
            layout,
            shaders,
            owner_to_clips,
            clips,
            ctxs,
            child_owner,
            true,
            true,
            true,
            next_rank,
            out,
        );
    }
}

/// Deferred CSS Step 8 (`z-level 0`) entry emitted directly into the final op
/// buffer in a single linear pass (avoiding nested buffer copying).
#[derive(Clone, Copy)]
enum Z0Entry {
    Ctx(StackingCtxId),
    PositionedAuto(NodeIdx),
}

/// Maximum resident `RenderPath` entries retained in [`DrawOrder`]'s bounded
/// static clip/border/shadow-spread cache.
const STATIC_PATH_CACHE_CAPACITY: usize = 256;
const STATIC_PATH_NONE_SLOT: u16 = u16::MAX;

#[inline]
fn aabb_bits(rect: Aabb) -> [u32; 4] {
    [
        norm_f32_bits(rect.min_x),
        norm_f32_bits(rect.min_y),
        norm_f32_bits(rect.max_x),
        norm_f32_bits(rect.max_y),
    ]
}

#[inline]
fn radii_bits(radii: Radii) -> [u32; 8] {
    [
        norm_f32_bits(radii[0].x),
        norm_f32_bits(radii[0].y),
        norm_f32_bits(radii[1].x),
        norm_f32_bits(radii[1].y),
        norm_f32_bits(radii[2].x),
        norm_f32_bits(radii[2].y),
        norm_f32_bits(radii[3].x),
        norm_f32_bits(radii[3].y),
    ]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum StaticPathKey {
    OverflowClip {
        clip_box: [u32; 4],
        inner_radii: [u32; 8],
        axes: (bool, bool),
    },
    OriginRect {
        w_bits: u32,
        h_bits: u32,
    },
    SubrectMeshClip {
        w_bits: u32,
        h_bits: u32,
    },
    BoxBorder {
        border_box: [u32; 4],
        radii: [u32; 8],
        pad_box: [u32; 4],
        inner: [u32; 8],
        sides: u8,
    },
    BoxShadowSpread {
        w_bits: u32,
        h_bits: u32,
        radii: [u32; 8],
        spread_bits: u32,
    },
}

struct CachedStaticPathSlot {
    key: StaticPathKey,
    path: Box<dyn RenderPath>,
    /// Optional secondary clip outline emitted alongside [`StaticPathKey::BoxBorder`].
    aux_clip: Option<Box<dyn RenderPath>>,
    last_used_frame_id: Option<u64>,
    prev: u16,
    next: u16,
}

enum StaticPathCacheDomain {
    None,
    /// Allocation domain bound to a live `PersistentFactory` via a non-owning
    /// `Weak` token: persists across frames while the exact same factory stays
    /// alive, never extends factory lifetime, and cannot suffer pointer ABA.
    Persistent(nux_render_api::PersistentFactoryWeak),
    /// Single-pass domain for factories without a persistent allocation domain
    /// (e.g. stack `RecordingFactory`, `SerializingFactory`, standalone
    /// `DeferredSession`): deduplicates identical immutable paths within one
    /// scoped draw pass and clears on pass exit so stale handles can never
    /// leak across factories or command streams.
    Ephemeral,
}

/// Bounded per-[`DrawOrder`] LRU cache for static non-zero `RenderPath`s
/// (overflow box clips, viewport/bucket sub-rect clips, sub-rect mesh clips,
/// solid/ring box borders, and spread-expanded shadow boxes).
///
/// Entries are immutable while resident so multiple draws/clips in the same
/// frame can safely share one handle. When evicting at capacity, a prior-frame
/// handle (`Some(prev) != Some(curr)`) is rewound in place to avoid
/// `MakeEmptyPath` / `DestroyResource` churn even under animated box sizes;
/// same-frame or uncertain (`None`) evictions are dropped without rewinding.
struct StaticPathCache {
    domain: StaticPathCacheDomain,
    in_draw_pass: bool,
    index: HashMap<StaticPathKey, u16>,
    slots: Vec<Option<CachedStaticPathSlot>>,
    free_slots: Vec<u16>,
    head: u16,
    tail: u16,
    raw_scratch: RawPath,
}

impl Default for StaticPathCache {
    fn default() -> Self {
        Self::new()
    }
}

impl StaticPathCache {
    fn new() -> Self {
        Self {
            domain: StaticPathCacheDomain::None,
            in_draw_pass: false,
            index: HashMap::new(),
            slots: Vec::new(),
            free_slots: Vec::new(),
            head: STATIC_PATH_NONE_SLOT,
            tail: STATIC_PATH_NONE_SLOT,
            raw_scratch: RawPath::default(),
        }
    }

    fn clear(&mut self) {
        self.domain = StaticPathCacheDomain::None;
        self.index.clear();
        self.slots.clear();
        self.free_slots.clear();
        self.head = STATIC_PATH_NONE_SLOT;
        self.tail = STATIC_PATH_NONE_SLOT;
    }

    fn begin_draw_pass(&mut self, factory: &dyn Factory) {
        self.in_draw_pass = true;
        if let Some(ctx) = factory.persistent_context() {
            let matches = matches!(
                &self.domain,
                StaticPathCacheDomain::Persistent(weak) if weak.matches(&ctx)
            );
            if !matches {
                self.clear();
                self.domain = StaticPathCacheDomain::Persistent(ctx.downgrade());
            }
        } else {
            self.clear();
            self.domain = StaticPathCacheDomain::Ephemeral;
        }
    }

    fn end_draw_pass(&mut self) {
        self.in_draw_pass = false;
        if matches!(self.domain, StaticPathCacheDomain::Ephemeral) {
            self.clear();
        }
    }

    #[cfg(test)]
    #[inline]
    fn len(&self) -> usize {
        self.index.len()
    }

    #[inline]
    fn sync_factory(&mut self, factory: &dyn Factory) -> Option<u64> {
        if let Some(ctx) = factory.persistent_context() {
            let matches = matches!(
                &self.domain,
                StaticPathCacheDomain::Persistent(weak) if weak.matches(&ctx)
            );
            if !matches {
                self.clear();
                self.domain = StaticPathCacheDomain::Persistent(ctx.downgrade());
            }
        } else if self.in_draw_pass {
            if !matches!(self.domain, StaticPathCacheDomain::Ephemeral) {
                self.clear();
                self.domain = StaticPathCacheDomain::Ephemeral;
            }
        } else {
            // Outside a scoped draw pass, an ephemeral factory has no retained
            // allocation-domain identity — never reuse entries across calls.
            self.clear();
            self.domain = StaticPathCacheDomain::Ephemeral;
        }
        factory.render_frame_id()
    }

    fn unlink(&mut self, idx: u16) {
        let (prev, next) = match self.slots.get_mut(usize::from(idx)) {
            Some(Some(slot)) => {
                let prev = slot.prev;
                let next = slot.next;
                slot.prev = STATIC_PATH_NONE_SLOT;
                slot.next = STATIC_PATH_NONE_SLOT;
                (prev, next)
            }
            _ => return,
        };
        if prev != STATIC_PATH_NONE_SLOT {
            if let Some(Some(prev_slot)) = self.slots.get_mut(usize::from(prev)) {
                prev_slot.next = next;
            }
        } else {
            self.head = next;
        }
        if next != STATIC_PATH_NONE_SLOT {
            if let Some(Some(next_slot)) = self.slots.get_mut(usize::from(next)) {
                next_slot.prev = prev;
            }
        } else {
            self.tail = prev;
        }
    }

    fn push_front(&mut self, idx: u16) {
        let old_head = self.head;
        if let Some(Some(slot)) = self.slots.get_mut(usize::from(idx)) {
            slot.prev = STATIC_PATH_NONE_SLOT;
            slot.next = old_head;
        }
        if old_head != STATIC_PATH_NONE_SLOT {
            if let Some(Some(head_slot)) = self.slots.get_mut(usize::from(old_head)) {
                head_slot.prev = idx;
            }
        } else {
            self.tail = idx;
        }
        self.head = idx;
    }

    fn move_to_front(&mut self, idx: u16) {
        if self.head == idx {
            return;
        }
        self.unlink(idx);
        self.push_front(idx);
    }

    fn evict_tail(&mut self) -> Option<CachedStaticPathSlot> {
        let tail = self.tail;
        if tail == STATIC_PATH_NONE_SLOT {
            return None;
        }
        self.unlink(tail);
        let slot = self.slots.get_mut(usize::from(tail))?.take()?;
        self.index.remove(&slot.key);
        self.free_slots.push(tail);
        Some(slot)
    }

    fn alloc_or_recycle_path(
        &mut self,
        factory: &mut dyn Factory,
        current_frame: Option<u64>,
        raw: &RawPath,
    ) -> (u16, Box<dyn RenderPath>, Option<Box<dyn RenderPath>>) {
        let (idx, recycled) = if let Some(idx) = self.free_slots.pop() {
            (idx, None)
        } else if self.slots.len() < STATIC_PATH_CACHE_CAPACITY
            && let Ok(next_idx) = u16::try_from(self.slots.len())
        {
            self.slots.push(None);
            (next_idx, None)
        } else {
            let evicted = self.evict_tail();
            let idx = self.free_slots.pop().unwrap_or(0);
            (idx, evicted)
        };

        let mut reusable_aux: Option<Box<dyn RenderPath>> = None;
        let path = if let Some(evicted) = recycled
            && matches!(
                (evicted.last_used_frame_id, current_frame),
                (Some(prev), Some(curr)) if prev != curr
            ) {
            let mut rp = evicted.path;
            rp.rewind();
            rp.add_raw_path(raw.as_render_path_ref());
            reusable_aux = evicted.aux_clip;
            rp
        } else {
            make_nonzero_render_path(factory, raw)
        };
        (idx, path, reusable_aux)
    }

    fn insert_slot(
        &mut self,
        idx: u16,
        key: StaticPathKey,
        path: Box<dyn RenderPath>,
        aux_clip: Option<Box<dyn RenderPath>>,
        current_frame: Option<u64>,
    ) -> Option<&CachedStaticPathSlot> {
        if let Some(slot_ref) = self.slots.get_mut(usize::from(idx)) {
            *slot_ref = Some(CachedStaticPathSlot {
                key,
                path,
                aux_clip,
                last_used_frame_id: current_frame,
                prev: STATIC_PATH_NONE_SLOT,
                next: STATIC_PATH_NONE_SLOT,
            });
            self.index.insert(key, idx);
            self.push_front(idx);
        }
        self.slots.get(usize::from(idx)).and_then(Option::as_ref)
    }

    fn get_or_build_single(
        &mut self,
        factory: &mut dyn Factory,
        key: StaticPathKey,
        build: impl FnOnce(&mut RawPath) -> bool,
    ) -> Option<&dyn RenderPath> {
        let current_frame = self.sync_factory(factory);
        let slot_idx = if let Some(&idx) = self.index.get(&key) {
            self.move_to_front(idx);
            if let Some(Some(slot)) = self.slots.get_mut(usize::from(idx)) {
                slot.last_used_frame_id = current_frame;
            }
            idx
        } else {
            self.raw_scratch.rewind();
            if !build(&mut self.raw_scratch) {
                return None;
            }
            let mut raw = std::mem::take(&mut self.raw_scratch);
            let (idx, path, _unused_aux) = self.alloc_or_recycle_path(factory, current_frame, &raw);
            raw.rewind();
            self.raw_scratch = raw;
            self.insert_slot(idx, key, path, None, current_frame);
            idx
        };
        self.slots
            .get(usize::from(slot_idx))
            .and_then(Option::as_ref)
            .map(|slot| slot.path.as_ref())
    }

    fn get_or_build_overflow_clip(
        &mut self,
        factory: &mut dyn Factory,
        clip_box: Aabb,
        inner: Radii,
        axes: (bool, bool),
    ) -> Option<&dyn RenderPath> {
        let key = StaticPathKey::OverflowClip {
            clip_box: aabb_bits(clip_box),
            inner_radii: radii_bits(inner),
            axes,
        };
        self.get_or_build_single(factory, key, |raw| {
            add_overflow_clip(raw, clip_box, inner, axes)
        })
    }

    fn get_or_build_origin_rect(
        &mut self,
        factory: &mut dyn Factory,
        w: f32,
        h: f32,
    ) -> Option<&dyn RenderPath> {
        let key = StaticPathKey::OriginRect {
            w_bits: norm_f32_bits(w),
            h_bits: norm_f32_bits(h),
        };
        self.get_or_build_single(factory, key, |raw| {
            raw.add_rect(
                Aabb::new(0.0, 0.0, w, h),
                nux_kernels::math::path_types::PathDirection::Clockwise,
            );
            true
        })
    }

    fn get_or_build_subrect_mesh_clip(
        &mut self,
        factory: &mut dyn Factory,
        logical_w: f32,
        logical_h: f32,
    ) -> Option<&dyn RenderPath> {
        let key = StaticPathKey::SubrectMeshClip {
            w_bits: norm_f32_bits(logical_w),
            h_bits: norm_f32_bits(logical_h),
        };
        self.get_or_build_single(factory, key, |raw| {
            raw.move_to(0.0, 0.0);
            raw.line_to(logical_w * 0.5, 0.0);
            raw.line_to(logical_w, 0.0);
            raw.line_to(logical_w, logical_h);
            raw.line_to(0.0, logical_h);
            raw.close();
            true
        })
    }

    fn get_or_build_box_shadow_spread(
        &mut self,
        factory: &mut dyn Factory,
        layout: &LayoutTable,
        box_id: BoxId,
        spread: f32,
    ) -> Option<&dyn RenderPath> {
        let rect = layout.solved_rect(box_id);
        let radii = layout.box_radii(box_id);
        let key = StaticPathKey::BoxShadowSpread {
            w_bits: norm_f32_bits(rect.width),
            h_bits: norm_f32_bits(rect.height),
            radii: radii_bits(radii),
            spread_bits: norm_f32_bits(spread),
        };
        self.get_or_build_single(factory, key, |raw| {
            layout.build_box_path_with_spread(box_id, spread, raw);
            true
        })
    }

    fn get_or_build_box_border(
        &mut self,
        factory: &mut dyn Factory,
        border_box: Aabb,
        radii: Radii,
        pad_box: Aabb,
        inner: Radii,
        sides: u8,
    ) -> Option<(&dyn RenderPath, Option<&dyn RenderPath>)> {
        let current_frame = self.sync_factory(factory);
        let key = StaticPathKey::BoxBorder {
            border_box: aabb_bits(border_box),
            radii: radii_bits(radii),
            pad_box: aabb_bits(pad_box),
            inner: radii_bits(inner),
            sides,
        };
        let slot_idx = if let Some(&idx) = self.index.get(&key) {
            self.move_to_front(idx);
            if let Some(Some(slot)) = self.slots.get_mut(usize::from(idx)) {
                slot.last_used_frame_id = current_frame;
            }
            idx
        } else {
            let geom = box_border(border_box, radii, pad_box, inner, sides);
            let mut ring_raw = geom.path.outline;
            if !geom.path.holes.empty() {
                // Wind holes counter-clockwise opposite the clockwise outline so
                // NonZero and Clockwise fill rules both cut out the box interior.
                ring_raw.add_path_backwards(&geom.path.holes, None);
            }
            let (idx, ring_rp, reusable_aux) =
                self.alloc_or_recycle_path(factory, current_frame, &ring_raw);
            let clip_rp = geom.clip.map(|clip| {
                if let Some(mut recycled_clip) = reusable_aux {
                    recycled_clip.rewind();
                    recycled_clip.add_raw_path(clip.outline.as_render_path_ref());
                    recycled_clip
                } else {
                    make_nonzero_render_path(factory, &clip.outline)
                }
            });
            self.insert_slot(idx, key, ring_rp, clip_rp, current_frame);
            idx
        };
        self.slots
            .get(usize::from(slot_idx))
            .and_then(Option::as_ref)
            .map(|slot| (slot.path.as_ref(), slot.aux_clip.as_deref()))
    }
}

/// Incremental per-stacking-context paint order table.
pub struct DrawOrder {
    ctxs: Vec<StackingCtx>,
    free_ctxs: Vec<StackingCtxId>,
    dirty_ctxs: Vec<StackingCtxId>,
    above_ctx_count: usize,
    clips: Vec<ClipEntry>,
    free_clips: Vec<u32>,
    owner_to_clips: NodeMap<Vec<u32>>,
    source_to_clips: NodeMap<Vec<u32>>,
    scratch_neg: Vec<(i32, usize, StackingCtxId)>,
    scratch_z0: Vec<Z0Entry>,
    scratch_pos: Vec<(i32, usize, StackingCtxId)>,
    scratch_above: Vec<(i32, f32, usize, StackingCtxId)>,
    scratch_flow: Vec<DrawOp>,
    pressed_overlay_paint: Option<Box<dyn RenderPaint>>,
    flight_shadow_paint: Option<Box<dyn RenderPaint>>,
    border_paint: Option<Box<dyn RenderPaint>>,
    static_path_cache: StaticPathCache,
    interleaved_effect_stack: Vec<ActiveOffscreenCapture>,
    interleaved_clip_stack: Vec<ActiveClip>,
    interleaved_backdrop_splits: usize,
    last_flight_signature: Vec<(NodeIdx, FlightSlot)>,
    target_pool: OffscreenTargetPool,
    /// Dedicated pooled backing store for ORE filter & shader-hook outputs
    /// (kept separate from `target_pool` so transient ORE outputs never starve
    /// Rive source captures or collide on per-bucket capacity).
    output_pool: OffscreenTargetPool,
    pixel_ratio: f32,
    allow_occlusion_culling: bool,
    screen_target_context: Option<ScreenTargetContext>,
    direct_screen_rendered_shaders: Vec<ShaderId>,
    /// Per-frame `ctx_id`-indexed cache of `find_ctx_full_viewport_occluder`
    /// results computed while checking direct-to-screen shader eligibility so
    /// `draw_ctx` reuses them in O(1) with zero duplicate scene traversals.
    precomputed_occluders: Vec<Option<usize>>,
    top_layer_overlays: Vec<NodeIdx>,
}

/// Host screen target parameters for a single `DrawOrder::draw()` invocation,
/// enabling direct-to-screen rendering of leading root-level `<shader>` layers
/// into `ore.targetView()` with zero offscreen `RenderCanvas` allocation.
#[derive(Clone, Copy, Debug)]
pub struct ScreenTargetContext {
    /// Artboard-to-surface-pixel affine transform (`[xx, xy, yx, yy, tx, ty]`).
    pub transform: [f32; 6],
    /// Target surface width in pixels.
    pub width_px: u32,
    /// Target surface height in pixels.
    pub height_px: u32,
    /// Target surface ARGB clear color.
    pub clear_color: nux_render_api::ColorInt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptureKind {
    BackdropRoot { node: NodeIdx },
    ShaderEffect { node: NodeIdx, shader_id: ShaderId },
    Isolation(NodeIdx),
    Filter { node: NodeIdx, filter_id: FilterId },
}

struct CoalescedBackdrop {
    canvas: RenderCanvasHandle,
    /// Active top-left pixel dimensions `(active_w, active_h)` inside `canvas`,
    /// which may be smaller than `canvas`'s bucketed backing texture.
    active_dims: (u32, u32),
    /// Snapped ROI bounds `[px0, py0, px1, py1]` in the source capture's device pixels.
    capture_px_rect: [f32; 4],
    /// Capture transform of the source Backdrop Root canvas.
    source_capture_xform: Mat2D,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DirectOreProducerKey {
    Shader { node: NodeIdx, shader_id: ShaderId },
    ShaderEffect { node: NodeIdx, shader_id: ShaderId },
    Scene3d { node: NodeIdx, scene3d_id: Scene3dId },
    Model3d { node: NodeIdx, model_id: Model3dId },
}

type ReservedShaderCapture = (u32, u32, RenderCanvasHandle, Option<(u32, u32)>);

struct DirectOreProducerSpec {
    key: DirectOreProducerKey,
    /// Pre-reserved offscreen capture canvas `(exact_w, exact_h, canvas, bucket_clip_px)`
    /// for a planned `ShaderEffect` producer so `SceneTex` elision never commits
    /// to a capture that fails to allocate at draw time.
    reserved_capture: Option<ReservedShaderCapture>,
    /// Retained ORE canvas recorded at runtime once this producer executes
    /// (or pre-rendered during planning for opaque `Scene3d` producers occluding
    /// earlier overlapping paint).
    rendered: Option<RenderedOreCanvas>,
    /// True when `rendered` was already produced during planning (so `DrawOp::Scene3d`
    /// composites it directly without re-running `execute_pass`).
    pre_rendered: bool,
    /// True when a planned `ShaderEffect` fell back to a root-viewport unshaded
    /// capture canvas whose texel origin matches root `SceneTex` (`(0, 0)`),
    /// rather than the effect's local origin.
    use_scene_px_origin: bool,
}

struct DirectOreBackdropJob {
    producer_idx: usize,
    /// Snapped ROI bounds `[px0, py0, px1, py1]` in root viewport `SceneTex` pixels.
    scene_px_rect: [f32; 4],
    /// Mapped integer pixel origin `(ox, oy)` inside the producer's active texture.
    ore_px_origin: (f32, f32),
    out_w: u32,
    out_h: u32,
}

/// Frame-local plan allowing `DrawOrder::draw` to elide full-viewport `SceneTex`
/// root promotion and sample directly from already-rendered retained ORE outputs
/// when every active visible `backdrop-filter:` element is provably pixel-equivalent.
struct DirectOreBackdropState {
    scene_xform: Mat2D,
    scene_scale: f32,
    min_decimation_k: u32,
    producers: Vec<DirectOreProducerSpec>,
    jobs: NodeMap<DirectOreBackdropJob>,
}

impl DirectOreBackdropState {
    fn take_reserved_capture(
        &mut self,
        key: DirectOreProducerKey,
        target_w: u32,
        target_h: u32,
    ) -> Option<(RenderCanvasHandle, Option<(u32, u32)>)> {
        let slot = self.producers.iter_mut().find(|p| p.key == key)?;
        if slot
            .reserved_capture
            .as_ref()
            .is_some_and(|(w, h, _, _)| *w == target_w && *h == target_h)
        {
            slot.reserved_capture
                .take()
                .map(|(_, _, c, clip_px)| (c, clip_px))
        } else {
            None
        }
    }

    fn pre_rendered_producer(&self, key: DirectOreProducerKey) -> Option<&RenderedOreCanvas> {
        self.producers
            .iter()
            .find(|p| p.key == key && p.pre_rendered)
            .and_then(|p| p.rendered.as_ref())
    }

    fn record_producer(
        &mut self,
        key: DirectOreProducerKey,
        output: RenderedOreCanvas,
        use_scene_px_origin: bool,
    ) {
        if let Some(slot) = self.producers.iter_mut().find(|p| p.key == key) {
            slot.rendered = Some(output);
            slot.use_scene_px_origin = use_scene_px_origin;
        }
    }
}

/// Failure modes for [`DrawOrder::draw_into_backdrop_root`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackdropRootDrawError {
    /// `ExternalBackdropRoot` had invalid dimensions or a singular transform, or
    /// the initial `resume_canvas_content` call returned `None`. `backdrop.canvas`
    /// was NOT modified; the caller may composite it as-is and fall back to a
    /// regular `draw(...)` on top.
    NotStarted,
    /// A mid-frame `resume_canvas_content` call returned `None` after a backdrop
    /// blur split. Earlier draw commands may already have been recorded onto
    /// `backdrop.canvas` (and its content bracket is closed); the caller must
    /// discard `backdrop.canvas` rather than retrying this layer on top of it.
    InterruptedMidFrame,
}

/// Host-owned offscreen canvas already populated with lower layer pixels that
/// [`DrawOrder::draw_into_backdrop_root`] resumes as the root Backdrop Root
/// (`NodeIdx::ROOT`) so `backdrop-filter:` boxes in this scene sample and blur
/// pixels rendered by lower layers without allocating a fresh `SceneTex`.
///
/// The host retains ownership of `canvas` and composites it onto the final
/// render target after `draw_into_backdrop_root` returns.
#[derive(Clone)]
pub struct ExternalBackdropRoot {
    pub host: DeferredCanvasHostHandle,
    pub canvas: RenderCanvasHandle,
    /// Logical viewport width in points covered by `canvas`.
    pub width: f32,
    /// Logical viewport height in points covered by `canvas`.
    pub height: f32,
    /// Transform mapping this scene's world coordinates into `canvas` device pixels.
    pub capture_xform: Mat2D,
    /// Effective horizontal device-pixel scale (`canvas_px_w / width`).
    pub scale_x: f32,
    /// Effective vertical device-pixel scale (`canvas_px_h / height`).
    pub scale_y: f32,
}

impl ExternalBackdropRoot {
    /// Builds a viewport-aligned [`ExternalBackdropRoot`] mapping `(0..width, 0..height)`
    /// into `canvas`'s full pixel dimensions. Returns `None` if `width`, `height`,
    /// or `canvas` dimensions are non-positive or non-finite.
    pub fn for_viewport(
        host: DeferredCanvasHostHandle,
        canvas: RenderCanvasHandle,
        width: f32,
        height: f32,
    ) -> Option<Self> {
        if !width.is_finite() || !height.is_finite() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        let (cw, ch) = {
            let c = canvas.borrow();
            (c.width(), c.height())
        };
        if cw == 0 || ch == 0 {
            return None;
        }
        let scale_x = cw as f32 / width;
        let scale_y = ch as f32 / height;
        if !scale_x.is_finite() || !scale_y.is_finite() || scale_x <= 0.0 || scale_y <= 0.0 {
            return None;
        }
        Some(Self {
            host,
            canvas,
            width,
            height,
            capture_xform: Mat2D::from_scale(scale_x, scale_y),
            scale_x,
            scale_y,
        })
    }

    fn is_valid(&self) -> bool {
        if !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
            || !self.scale_x.is_finite()
            || !self.scale_y.is_finite()
            || self.scale_x <= 0.0
            || self.scale_y <= 0.0
        {
            return false;
        }
        if !self.capture_xform.values().iter().all(|v| v.is_finite()) {
            return false;
        }
        let mut inv = Mat2D::default();
        if !self.capture_xform.invert(&mut inv) || !inv.values().iter().all(|v| v.is_finite()) {
            return false;
        }
        let c = self.canvas.borrow();
        c.width() > 0 && c.height() > 0
    }
}

struct ActiveOffscreenCapture {
    kind: CaptureKind,
    host: Option<DeferredCanvasHostHandle>,
    canvas: Option<RenderCanvasHandle>,
    renderer: Option<Box<dyn Renderer>>,
    width: f32,
    height: f32,
    /// Effective per-axis device-pixel scales (`target_px / logical_pt`) of this capture.
    capture_scale_x: f32,
    capture_scale_y: f32,
    /// Transform installed on `renderer` mapping world space into this capture's pixels.
    capture_xform: Mat2D,
    /// When a pooled isolation canvas has backing dimensions larger than its exact
    /// active region, stores `(exact_w, exact_h)` in capture pixels so mid-canvas
    /// `backdrop-filter` resumes re-apply the active-area pixel clip and
    /// `composite_captured_canvas` samples strictly inside `[0..exact_w, 0..exact_h]`.
    bucket_clip_px: Option<(u32, u32)>,
    /// `clip_stack.len()` when this capture was pushed (for clip save/restore across splits).
    clip_base_len: usize,
    /// Nesting depth of active Backdrop Root captures (`0` = root `SceneTex`).
    backdrop_depth: u8,
    /// Pre-blurred backdrop textures coalesced during a mid-canvas split.
    coalesced_backdrops: NodeMap<CoalescedBackdrop>,
    world: Mat2D,
    /// Inherited render opacity of the capture owner (applied once at composite time).
    opacity: f32,
    /// Cumulative ancestor capture opacity (for removing inherited opacity from children).
    world_opacity: f32,
    /// Tracks whether `end_canvas_content` has already been called so `Drop` can
    /// unwind abandoned captures safely without double-ending.
    finished: bool,
    /// True when this root capture was borrowed from an [`ExternalBackdropRoot`]
    /// and must be ended without compositing onto `root_renderer`.
    borrowed: bool,
    /// Set when a mid-frame `resume_canvas_content` fails after a backdrop split,
    /// preventing duplicate `end_canvas_content` calls and allowing borrowed draws
    /// to propagate failure cleanly to the caller.
    resume_failed: bool,
    /// True when a planned `ShaderEffect` capture failed to open at its local
    /// dimensions and fell back to a root-viewport unshaded capture so direct
    /// `backdrop-filter` elements can still blur the visible unshaded subtree.
    fallback_unshaded: bool,
}

impl ActiveOffscreenCapture {
    fn finish_content(&mut self) {
        if self.finished {
            return;
        }
        self.finished = true;
        // Drop the scoped content renderer BEFORE ending the content bracket.
        drop(self.renderer.take());
        if let (Some(host), Some(canvas)) = (self.host.as_ref(), self.canvas.as_ref()) {
            host.borrow_mut().end_canvas_content(canvas);
        }
    }
}

impl Drop for ActiveOffscreenCapture {
    fn drop(&mut self) {
        self.finish_content();
    }
}

fn unwind_effect_stack(stack: &mut Vec<ActiveOffscreenCapture>) {
    while let Some(mut capture) = stack.pop() {
        capture.finish_content();
    }
}

type OffscreenCaptureTarget = (
    DeferredCanvasHostHandle,
    RenderCanvasHandle,
    Box<dyn Renderer>,
    Mat2D,
    f32,
    f32,
);

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn push_offscreen_capture(
    effect_stack: &mut Vec<ActiveOffscreenCapture>,
    kind: CaptureKind,
    target: Option<OffscreenCaptureTarget>,
    width: f32,
    height: f32,
    override_scale: Option<(f32, f32)>,
    clip_base_len: usize,
    backdrop_depth: u8,
    world: Mat2D,
    opacity: f32,
    world_opacity: f32,
) {
    let (host, canvas, renderer, capture_xform, target_sx, target_sy) = match target {
        Some((h, c, r, xform, sx, sy)) => (Some(h), Some(c), Some(r), xform, sx, sy),
        None => (None, None, None, Mat2D::default(), 1.0, 1.0),
    };
    let (capture_scale_x, capture_scale_y) = override_scale.unwrap_or((target_sx, target_sy));
    effect_stack.push(ActiveOffscreenCapture {
        kind,
        host,
        canvas,
        renderer,
        width,
        height,
        capture_scale_x,
        capture_scale_y,
        capture_xform,
        bucket_clip_px: None,
        clip_base_len,
        backdrop_depth,
        coalesced_backdrops: NodeMap::new(),
        world,
        opacity,
        world_opacity,
        finished: false,
        borrowed: false,
        resume_failed: false,
        fallback_unshaded: false,
    });
}

#[inline(never)]
fn pop_matching_capture(
    effect_stack: &mut Vec<ActiveOffscreenCapture>,
    kind: CaptureKind,
) -> Option<ActiveOffscreenCapture> {
    if effect_stack.last().is_some_and(|c| c.kind == kind) {
        let mut capture = effect_stack.pop()?;
        capture.finish_content();
        Some(capture)
    } else {
        None
    }
}

fn build_marker_ancestors(tree: &TreeTable, marker_nodes: &[NodeIdx]) -> NodeSet {
    let mut ancestors = NodeSet::new();
    for &marker in marker_nodes {
        let mut cursor = marker;
        while cursor.is_some() && ancestors.insert(cursor) {
            cursor = tree.parent(cursor);
        }
    }
    ancestors
}

/// Returns `(clips_x, clips_y)` for `node`. `ClippingShape` / `ScrollConstraint`
/// clip both axes; CSS `overflow-x` / `overflow-y` clip their respective axis
/// independently so one-axis clips clamp descendant bounds on the clipped axis
/// without clipping the visible axis during `ShaderEffect` capture estimation.
fn box_clip_axes(tree: &TreeTable, layout: &LayoutTable, node: NodeIdx) -> (bool, bool) {
    if tree.kind(node) != NodeKind::Box {
        return (false, false);
    }
    let flags = tree.flags(node);
    if flags.contains(NodeFlags::CLIPS) {
        return (true, true);
    }
    if flags.contains(NodeFlags::CLIPS_OVERFLOW) {
        return layout.box_overflow_axes(BoxId(tree.payload(node)));
    }
    (false, false)
}

impl DrawOrder {
    pub fn new() -> Self {
        Self {
            ctxs: vec![StackingCtx {
                alive: true,
                owner: NodeIdx::ROOT,
                z_index: 0,
                fade_outside: 0,
                above_rank: 0.0,
                items: Vec::new(),
                dirty: true,
            }],
            free_ctxs: Vec::new(),
            dirty_ctxs: vec![StackingCtxId::ROOT],
            above_ctx_count: 0,
            clips: Vec::new(),
            free_clips: Vec::new(),
            owner_to_clips: NodeMap::new(),
            source_to_clips: NodeMap::new(),
            scratch_neg: Vec::new(),
            scratch_z0: Vec::new(),
            scratch_pos: Vec::new(),
            scratch_above: Vec::new(),
            scratch_flow: Vec::new(),
            pressed_overlay_paint: None,
            flight_shadow_paint: None,
            border_paint: None,
            static_path_cache: StaticPathCache::new(),
            interleaved_effect_stack: Vec::new(),
            interleaved_clip_stack: Vec::new(),
            interleaved_backdrop_splits: 0,
            last_flight_signature: Vec::new(),
            target_pool: OffscreenTargetPool::new(),
            output_pool: OffscreenTargetPool::new(),
            pixel_ratio: 1.0,
            allow_occlusion_culling: false,
            screen_target_context: None,
            direct_screen_rendered_shaders: Vec::new(),
            precomputed_occluders: Vec::new(),
            top_layer_overlays: Vec::new(),
        }
    }

    /// Configures the host screen target context for the next `draw()` call.
    pub fn set_screen_target_context(&mut self, ctx: Option<ScreenTargetContext>) {
        self.screen_target_context = ctx;
    }

    /// Sync active non-hidden top-layer overlay root nodes (painted after root tree).
    pub fn set_active_overlays(&mut self, overlays: &[NodeIdx]) {
        if self.top_layer_overlays.as_slice() != overlays {
            self.top_layer_overlays.clear();
            self.top_layer_overlays.extend_from_slice(overlays);
            self.mark_all_dirty();
        }
    }

    /// Active top-layer overlay root nodes in bottom-to-top paint order.
    #[inline]
    pub fn active_overlays(&self) -> &[NodeIdx] {
        &self.top_layer_overlays
    }

    /// Updates the display pixel ratio used to size offscreen capture targets
    /// (`PushIsolation` and `PushShaderEffect`).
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
        true
    }

    /// Releases all pooled offscreen render targets and cached static clip/border
    /// paths (called on `Sleep` / reset).
    pub fn clear_target_pool(&mut self) {
        self.target_pool.clear();
        self.output_pool.clear();
        self.static_path_cache.clear();
    }

    /// Number of resident entries currently held in the bounded static path cache.
    #[cfg(test)]
    #[inline]
    pub fn static_path_cache_len(&self) -> usize {
        self.static_path_cache.len()
    }

    /// Inspects the offscreen capture target pool.
    #[inline]
    pub fn target_pool(&self) -> &OffscreenTargetPool {
        &self.target_pool
    }

    /// Mutable access to the offscreen capture target pool.
    #[cfg(test)]
    #[inline]
    pub(crate) fn target_pool_mut(&mut self) -> &mut OffscreenTargetPool {
        &mut self.target_pool
    }

    /// Inspects the offscreen ORE filter/shader output pool.
    #[inline]
    pub fn output_pool(&self) -> &OffscreenTargetPool {
        &self.output_pool
    }

    /// Mutable access to the offscreen ORE filter/shader output pool for
    /// recycling retired/asleep filter and shader outputs.
    #[inline]
    pub(crate) fn output_pool_mut(&mut self) -> &mut OffscreenTargetPool {
        &mut self.output_pool
    }

    /// Synchronizes both offscreen canvas pools (`target_pool` and `output_pool`)
    /// with `factory`'s active rendering domain.
    #[inline]
    pub(crate) fn sync_render_domains(&mut self, factory: &mut dyn Factory) {
        self.target_pool.sync_render_domain(factory);
        self.output_pool.sync_render_domain(factory);
    }

    #[inline]
    pub fn is_dirty(&self, ctx: StackingCtxId) -> bool {
        self.ctxs
            .get(ctx.as_usize())
            .is_some_and(|c| c.alive && c.dirty)
    }

    #[inline]
    pub(crate) fn has_above_ctxs(&self) -> bool {
        self.above_ctx_count > 0
    }

    /// Stacking isolation classification matching `rebuild_dirty` and
    /// `collect_interleaved_ops`, shared with `InputTable` hit testing.
    #[inline]
    pub(crate) fn node_isolation(
        &self,
        tree: &TreeTable,
        layout: &LayoutTable,
        shaders: &ShaderTable,
        node: NodeIdx,
    ) -> NodeIsolation {
        node_isolation_kind(
            tree,
            layout,
            shaders,
            &self.owner_to_clips,
            &self.clips,
            node,
        )
    }

    /// Compute the effective `(paint_layer, z_index)` with which `node` arrives at
    /// `row_root`'s boundary, walking intermediate ancestors up to (not including)
    /// `row_root` so a node trapped inside an intermediate stacking context inherits
    /// that context's boundary layer instead of falsely looking escaped.
    /// Walk `node`'s ancestor chain up to `row_root` to capture both:
    /// 1. `Some((paint_host, host_key))` when an intermediate ancestor strictly
    ///    below `row_root` collects `node`'s CSS paint layer (otherwise `None`).
    /// 2. `row_boundary_key`: the effective [`PaintLayerKey`] with which `node`
    ///    reaches `row_root`'s own boundary.
    pub(crate) fn effective_paint_host_and_row_boundary(
        &self,
        node: NodeIdx,
        row_root: NodeIdx,
        tree: &TreeTable,
        layout: &LayoutTable,
        shaders: &ShaderTable,
    ) -> (Option<(NodeIdx, PaintLayerKey)>, PaintLayerKey) {
        let mut parent = tree.parent(node);
        let parent_ctx = if parent.is_some() {
            tree.stacking_ctx(parent)
        } else {
            StackingCtxId::ROOT
        };
        let (mut layer, mut z_index, mut above_rank, _) =
            sibling_paint_key(tree, layout, &self.ctxs, parent_ctx, node, 0);
        let mut inner_paint_host: Option<(NodeIdx, PaintLayerKey)> = None;
        while parent.is_some() && parent != row_root && parent != NodeIdx::ROOT {
            let escapes_anc = if tree.flags(parent).contains(NodeFlags::IS_STACKING_CTX) {
                false
            } else {
                match node_isolation_kind(
                    tree,
                    layout,
                    shaders,
                    &self.owner_to_clips,
                    &self.clips,
                    parent,
                ) {
                    NodeIsolation::Full => false,
                    NodeIsolation::ClipAllowsAbove => layer == 3,
                    NodeIsolation::None if is_positioned_box(tree, layout, parent) => {
                        layer == 0 || layer == 3 || (layer == 2 && z_index > 0)
                    }
                    NodeIsolation::None => layer != 1,
                }
            };
            let grand = tree.parent(parent);
            if !escapes_anc {
                if inner_paint_host.is_none() {
                    inner_paint_host =
                        Some((parent, PaintLayerKey::new(layer, z_index, above_rank)));
                }
                let grand_ctx = if grand.is_some() {
                    tree.stacking_ctx(grand)
                } else {
                    StackingCtxId::ROOT
                };
                let (p_layer, p_z, p_above, _) =
                    sibling_paint_key(tree, layout, &self.ctxs, grand_ctx, parent, 0);
                layer = p_layer;
                z_index = p_z;
                above_rank = p_above;
            }
            parent = grand;
        }
        (
            inner_paint_host,
            PaintLayerKey::new(layer, z_index, above_rank),
        )
    }

    /// Compute `(collects_z0, collects_nonzero, collects_above)` for `row_root`
    /// given its current CSS stacking isolation (cached per row across move batches).
    pub(crate) fn row_collection_flags(
        &self,
        row_root: NodeIdx,
        tree: &TreeTable,
        layout: &LayoutTable,
        shaders: &ShaderTable,
    ) -> (bool, bool, bool) {
        if row_root == NodeIdx::ROOT || tree.flags(row_root).contains(NodeFlags::IS_STACKING_CTX) {
            return (true, true, true);
        }
        let iso = node_isolation_kind(
            tree,
            layout,
            shaders,
            &self.owner_to_clips,
            &self.clips,
            row_root,
        );
        let collects_z0 = iso != NodeIsolation::None || is_positioned_box(tree, layout, row_root);
        let collects_nonzero = iso != NodeIsolation::None;
        let collects_above = iso == NodeIsolation::Full;
        (collects_z0, collects_nonzero, collects_above)
    }

    /// Snapshot the full CSS paint order of `scope_root` in a single `O(N)` walk,
    /// retaining even descendants that currently escape an unisolated row so
    /// starting a row fade after `Move` still preserves their successor slots.
    pub(crate) fn snapshot_row_paint_order(
        &self,
        scope_root: NodeIdx,
        scope_root_id: NodeId,
        snapshot_gen: u32,
        tree: &TreeTable,
        layout: &LayoutTable,
        shaders: &ShaderTable,
    ) -> DepartedRowSnapshot {
        let mut ranks = NodeMap::new();
        let mut next_rank = 0usize;
        assign_css_paint_ranks(
            tree,
            layout,
            shaders,
            &self.owner_to_clips,
            &self.clips,
            &self.ctxs,
            scope_root,
            &mut next_rank,
            &mut ranks,
        );
        let mut slots: Vec<Option<NodeId>> = vec![None; next_rank];
        for (node, &rank) in ranks.iter() {
            if !is_paintable_sibling_kind(tree.kind(node)) {
                continue;
            }
            if let Some(id) = tree.node_id(node)
                && let Some(slot) = slots.get_mut(rank)
            {
                *slot = Some(id);
            }
        }
        let mut order = Vec::with_capacity(slots.len());
        let mut paint_keys = Vec::with_capacity(slots.len());
        let mut parents = Vec::with_capacity(slots.len());
        let mut isolations = Vec::with_capacity(slots.len());
        let mut rank_of =
            nux_render_api::compact_hash_map::CompactU64HashMap::with_capacity(slots.len());
        for id in slots.into_iter().flatten() {
            let idx = order.len();
            rank_of.insert(id.idx, idx);
            let parent = tree.parent(id.idx);
            let parent_ctx = if parent.is_some() {
                tree.stacking_ctx(parent)
            } else {
                StackingCtxId::ROOT
            };
            let (l, z, a, _) = sibling_paint_key(tree, layout, &self.ctxs, parent_ctx, id.idx, 0);
            paint_keys.push(PaintLayerKey::new(l, z, a));
            parents.push(parent);
            let snap_iso = if id.idx == NodeIdx::ROOT
                || tree.flags(id.idx).contains(NodeFlags::IS_STACKING_CTX)
            {
                SnapIsolation::Full
            } else {
                match node_isolation_kind(
                    tree,
                    layout,
                    shaders,
                    &self.owner_to_clips,
                    &self.clips,
                    id.idx,
                ) {
                    NodeIsolation::Full => SnapIsolation::Full,
                    NodeIsolation::ClipAllowsAbove => SnapIsolation::ClipAllowsAbove,
                    NodeIsolation::None if is_positioned_box(tree, layout, id.idx) => {
                        SnapIsolation::PositionedAuto
                    }
                    NodeIsolation::None => SnapIsolation::None,
                }
            };
            isolations.push(snap_iso);
            order.push(id);
        }
        DepartedRowSnapshot {
            scope_root_id,
            snapshot_gen,
            order,
            paint_keys,
            parents,
            isolations,
            rank_of,
        }
    }

    /// Allocate a dedicated stacking context for `owner` (e.g. CSS `z-index` or `fadeOutside`).
    pub fn alloc_ctx(
        &mut self,
        owner: NodeIdx,
        z_index: i32,
        fade_outside: u8,
        above_rank: f32,
    ) -> StackingCtxId {
        let id = if let Some(reused) = self.free_ctxs.pop() {
            if let Some(c) = self.ctxs.get_mut(reused.as_usize()) {
                c.alive = true;
                c.owner = owner;
                c.z_index = z_index;
                c.fade_outside = fade_outside;
                c.above_rank = above_rank;
                c.items.clear();
                c.dirty = false;
            }
            reused
        } else {
            let id = StackingCtxId(self.ctxs.len() as u32);
            self.ctxs.push(StackingCtx {
                alive: true,
                owner,
                z_index,
                fade_outside,
                above_rank,
                items: Vec::new(),
                dirty: false,
            });
            id
        };
        if fade_outside == 3 {
            self.above_ctx_count = self.above_ctx_count.saturating_add(1);
        }
        self.mark_dirty(id);
        id
    }

    /// Update z-index / fadeOutside / aboveRank ordering on an existing stacking context.
    pub fn set_ctx_order(
        &mut self,
        ctx: StackingCtxId,
        z_index: i32,
        fade_outside: u8,
        above_rank: f32,
    ) {
        if let Some(c) = self.ctxs.get_mut(ctx.as_usize())
            && c.alive
        {
            let was_above = c.fade_outside == 3;
            let is_above = fade_outside == 3;
            if was_above != is_above {
                if is_above {
                    self.above_ctx_count = self.above_ctx_count.saturating_add(1);
                } else {
                    self.above_ctx_count = self.above_ctx_count.saturating_sub(1);
                }
            }
            c.z_index = z_index;
            c.fade_outside = fade_outside;
            c.above_rank = above_rank;
        }
    }

    /// Retire a child stacking context when its owning node is dropped.
    pub fn retire_ctx(&mut self, ctx: StackingCtxId) {
        if ctx == StackingCtxId::ROOT {
            return;
        }
        if let Some(c) = self.ctxs.get_mut(ctx.as_usize())
            && c.alive
        {
            if c.fade_outside == 3 {
                self.above_ctx_count = self.above_ctx_count.saturating_sub(1);
            }
            c.alive = false;
            c.items.clear();
            c.dirty = false;
            self.free_ctxs.push(ctx);
        }
    }

    /// Allocate a `ClippingShape` entry attached to `owner_node`.
    pub fn alloc_clip(&mut self, node: NodeIdx, owner_node: NodeIdx) -> u32 {
        let entry = ClipEntry {
            alive: true,
            node,
            owner_node,
            source_node: None,
            fill_rule: FillRule::NonZero,
            is_visible: true,
        };
        let id = if let Some(reused) = self.free_clips.pop() {
            if let Some(slot) = self.clips.get_mut(reused as usize) {
                *slot = entry;
            }
            reused
        } else {
            let id = self.clips.len() as u32;
            self.clips.push(entry);
            id
        };
        push_node_bucket(&mut self.owner_to_clips, owner_node, id);
        id
    }

    fn detach_clip_source(&mut self, id: u32, src: NodeIdx) {
        if let Some(list) = self.source_to_clips.get_mut(&src) {
            list.retain(|&cid| cid != id);
            if list.is_empty() {
                self.source_to_clips.remove(&src);
            }
        }
    }

    pub fn retire_clip(&mut self, id: u32) {
        let detached = if let Some(c) = self.clips.get_mut(id as usize)
            && c.alive
        {
            c.alive = false;
            let owner = c.owner_node;
            let src = c.source_node.take();
            if let Some(list) = self.owner_to_clips.get_mut(&owner) {
                list.retain(|&cid| cid != id);
                if list.is_empty() {
                    self.owner_to_clips.remove(&owner);
                }
            }
            self.free_clips.push(id);
            src
        } else {
            None
        };
        if let Some(src) = detached {
            self.detach_clip_source(id, src);
        }
    }

    /// Clear direct clip-source references and dirty affected `ClippingShape`
    /// owners in O(1) when a node (or a shape child of a clip-source container)
    /// is retired, preventing stale slot reuse across `TreeTable` generations.
    pub fn mark_clip_owners_dirty_for_retired_node(&mut self, tree: &TreeTable, retired: NodeIdx) {
        if self.source_to_clips.is_empty() {
            return;
        }
        let mut to_dirty: Vec<StackingCtxId> = Vec::new();
        if let Some(clip_ids) = self.source_to_clips.remove(&retired) {
            for cid in clip_ids {
                if let Some(clip) = self.clips.get_mut(cid as usize)
                    && clip.alive
                {
                    clip.source_node = None;
                    let owner = clip.owner_node;
                    if tree.is_idx_alive(owner) {
                        to_dirty.push(tree.stacking_ctx(owner));
                        let owner_parent = tree.parent(owner);
                        if owner_parent.is_some() {
                            to_dirty.push(tree.stacking_ctx(owner_parent));
                        }
                    }
                }
            }
        }
        if tree.kind(retired) == NodeKind::Shape {
            let retired_parent = tree.parent(retired);
            if retired_parent.is_some()
                && let Some(clip_ids) = self.source_to_clips.get(&retired_parent)
            {
                for &cid in clip_ids {
                    if let Some(clip) = self.clips.get(cid as usize)
                        && clip.alive
                    {
                        let owner = clip.owner_node;
                        if tree.is_idx_alive(owner) {
                            to_dirty.push(tree.stacking_ctx(owner));
                            let owner_parent = tree.parent(owner);
                            if owner_parent.is_some() {
                                to_dirty.push(tree.stacking_ctx(owner_parent));
                            }
                        }
                    }
                }
            }
        }
        for ctx in to_dirty {
            self.mark_dirty(ctx);
        }
    }

    pub fn set_clip_property(
        &mut self,
        id: u32,
        property: u16,
        value: BorrowedValue<'_>,
        resolved_source: Option<NodeIdx>,
    ) -> bool {
        let Some(c) = self.clips.get_mut(id as usize) else {
            return false;
        };
        if !c.alive {
            return false;
        }
        match (property, value) {
            (PROP_CLIP_SOURCE_ID, _) => {
                if c.source_node != resolved_source {
                    let prev = c.source_node;
                    c.source_node = resolved_source;
                    if let Some(old_src) = prev {
                        self.detach_clip_source(id, old_src);
                    }
                    if let Some(new_src) = resolved_source {
                        push_node_bucket(&mut self.source_to_clips, new_src, id);
                    }
                    true
                } else {
                    false
                }
            }
            (PROP_CLIP_FILL_RULE, BorrowedValue::Unsigned(v)) => {
                let next = if v == 1 {
                    FillRule::EvenOdd
                } else {
                    FillRule::NonZero
                };
                if c.fill_rule != next {
                    c.fill_rule = next;
                    true
                } else {
                    false
                }
            }
            (PROP_CLIP_IS_VISIBLE, BorrowedValue::Bool(b)) => {
                if c.is_visible != b {
                    c.is_visible = b;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Mark a stacking context dirty in O(1) (deduped).
    pub fn mark_dirty(&mut self, ctx: StackingCtxId) {
        if let Some(entry) = self.ctxs.get_mut(ctx.as_usize())
            && entry.alive
            && !entry.dirty
        {
            entry.dirty = true;
            self.dirty_ctxs.push(ctx);
        }
    }

    /// Mark every alive stacking context dirty (used when surface flights begin
    /// or end so lifted subtrees move out of and back into ancestor clips).
    pub fn mark_all_dirty(&mut self) {
        for i in 0..self.ctxs.len() {
            let cid = StackingCtxId(i as u32);
            self.mark_dirty(cid);
        }
    }

    /// Rebuild only stacking contexts whose `dirty == true` by walking their
    /// local subtree down to child stacking-context boundaries, sorting child
    /// stacking contexts by `(fadeOutside == 3, z_index, above_rank)`.
    pub fn rebuild_dirty(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        flights: &FlightTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
    ) -> usize {
        let plan = if flights.has_active_surface_lifts() {
            LiftedFlightPlan::build(
                tree,
                transforms,
                layout,
                flights,
                shaders,
                filters,
                &self.owner_to_clips,
                &self.clips,
                &self.ctxs,
            )
        } else {
            LiftedFlightPlan::default()
        };
        if plan.signature != self.last_flight_signature {
            self.last_flight_signature = plan.signature.clone();
            self.mark_all_dirty();
        }
        if self.dirty_ctxs.is_empty() {
            return 0;
        }
        let mut rebuilt = 0usize;
        let mut idx = 0usize;
        while idx < self.dirty_ctxs.len() {
            let Some(&ctx_id) = self.dirty_ctxs.get(idx) else {
                break;
            };
            idx = idx.saturating_add(1);
            let ci = ctx_id.as_usize();
            let owner = match self.ctxs.get_mut(ci) {
                Some(ctx) if ctx.alive && ctx.dirty => {
                    ctx.dirty = false;
                    ctx.items.clear();
                    ctx.owner
                }
                _ => continue,
            };
            if !tree.is_idx_alive(owner) {
                continue;
            }
            let mut items = match self.ctxs.get_mut(ci) {
                Some(ctx) => std::mem::take(&mut ctx.items),
                None => continue,
            };
            self.scratch_neg.clear();
            self.scratch_z0.clear();
            self.scratch_pos.clear();
            self.scratch_above.clear();

            let owner_lifted = owner != NodeIdx::ROOT
                && (flights.is_surface_lifted(owner) || is_overlay_root(tree, layout, owner));
            let before_flights = plan.before(owner);
            let after_flights = plan.at_or_after(owner);
            let end_flights = plan.end_of_container(owner);

            if owner_lifted {
                for &el in before_flights {
                    items.push(DrawOp::LiftedFlight(el));
                }
                for &el in after_flights {
                    items.push(DrawOp::LiftedFlight(el));
                }
                for &el in end_flights {
                    items.push(DrawOp::LiftedFlight(el));
                }
                if let Some(ctx) = self.ctxs.get_mut(ci) {
                    ctx.items = items;
                }
                rebuilt = rebuilt.saturating_add(1);
                continue;
            }

            // If this stacking context is a non-root Box, emit its own BoxPaint / clip first.
            let mut pushed_owner_clip = false;
            let owner_is_full = owner != NodeIdx::ROOT
                && node_isolation_kind(
                    tree,
                    layout,
                    shaders,
                    &self.owner_to_clips,
                    &self.clips,
                    owner,
                ) == NodeIsolation::Full;
            if owner != NodeIdx::ROOT && tree.kind(owner) == NodeKind::Box {
                let box_id = BoxId(tree.payload(owner));
                let flags = tree.flags(owner);
                if flags.contains(NodeFlags::HAS_BOX_PAINT)
                    || filters.awake_filter_for_owner(owner, tree).is_some()
                {
                    items.push(DrawOp::BoxPaint {
                        node: owner,
                        box_id,
                    });
                }
                if flags.intersects(NodeFlags(NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0)) {
                    items.push(DrawOp::PushClipBox {
                        node: owner,
                        box_id,
                    });
                    pushed_owner_clip = true;
                }
            }
            let owner_shape_clips = if self.owner_to_clips.is_empty() {
                0
            } else {
                push_node_shape_clips(&self.owner_to_clips, &self.clips, tree, owner, &mut items)
            };
            // CSS 2.1 Appendix E: negative-z descendant stacking contexts paint
            // AFTER the context's own paint and content clip, BEFORE in-flow content.
            let owner_prefix_len = items.len();

            collect_subtree_ops(
                tree,
                layout,
                flights,
                shaders,
                &self.ctxs,
                &self.owner_to_clips,
                &self.clips,
                &plan,
                owner,
                ctx_id,
                &mut items,
                Some(&mut self.scratch_neg),
                &mut self.scratch_z0,
                Some(&mut self.scratch_pos),
                Some(&mut self.scratch_above),
            );

            // Assemble CSS paint order: negative z-index -> owner paint/clip -> in-flow
            // -> z-level 0 (positioned z:auto + z:0 / opacity<1 in tree order)
            // -> positive z-index -> pop clips (for non-viewport) -> end_flights -> above-list.
            let z0_entries = std::mem::take(&mut self.scratch_z0);
            for z0 in z0_entries {
                match z0 {
                    Z0Entry::Ctx(cid) => items.push(DrawOp::ChildCtx(cid)),
                    Z0Entry::PositionedAuto(node) => emit_positioned_auto_ops(
                        tree,
                        layout,
                        flights,
                        shaders,
                        &self.ctxs,
                        &self.owner_to_clips,
                        &self.clips,
                        &plan,
                        node,
                        ctx_id,
                        &mut items,
                    ),
                }
            }
            if !self.scratch_pos.is_empty() {
                crate::compact_sort::sort_by(&mut self.scratch_pos, |a, b| {
                    a.0.cmp(&b.0).then(a.1.cmp(&b.1))
                });
                items.reserve(self.scratch_pos.len());
                for &(_, _, cid) in &self.scratch_pos {
                    items.push(DrawOp::ChildCtx(cid));
                }
            }
            if !self.scratch_above.is_empty() {
                crate::compact_sort::sort_by(&mut self.scratch_above, |a, b| {
                    a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
                });
            }
            if owner_is_full {
                for &(_, _, _, cid) in &self.scratch_above {
                    items.push(DrawOp::ChildCtx(cid));
                }
            }
            for _ in 0..owner_shape_clips {
                items.push(DrawOp::PopClip);
            }
            if pushed_owner_clip {
                items.push(DrawOp::PopClip);
            }
            if owner == NodeIdx::ROOT {
                for &el in end_flights {
                    items.push(DrawOp::LiftedFlight(el));
                }
                for &(_, _, _, cid) in &self.scratch_above {
                    items.push(DrawOp::ChildCtx(cid));
                }
            }
            if !self.scratch_neg.is_empty() {
                crate::compact_sort::sort_by(&mut self.scratch_neg, |a, b| {
                    a.0.cmp(&b.0).then(a.1.cmp(&b.1))
                });
                self.scratch_flow.clear();
                self.scratch_flow
                    .reserve(self.scratch_neg.len().saturating_add(items.len()));
                // Keep negative-z children inside the owner's clip bracket when the
                // stacking context clips overflow; non-clipping stacking contexts keep
                // negative-z children behind the owner's paint to match `input.rs`.
                let split_at = if pushed_owner_clip || owner_shape_clips > 0 {
                    owner_prefix_len
                } else {
                    0
                };
                if let Some(prefix) = items.get(..split_at) {
                    self.scratch_flow.extend_from_slice(prefix);
                }
                for &(_, _, cid) in &self.scratch_neg {
                    self.scratch_flow.push(DrawOp::ChildCtx(cid));
                }
                if let Some(rest) = items.get(split_at..) {
                    self.scratch_flow.extend_from_slice(rest);
                }
                std::mem::swap(&mut items, &mut self.scratch_flow);
            }

            // Wrap the entire stacking context (including negative & positive child contexts)
            // when the owner has active ShaderEffect children, OR when it is a non-root
            // translucent CSS box (CSS group-opacity isolation) with no interleaved lifted
            // flights sandwiched inside its paint list or nested child contexts (a lifted
            // flight between `before` and `after` children cannot be flattened into one
            // offscreen group without breaking z-order or double-fading the lifted element).
            // For non-full isolators, `fade_outside == 3` above-list contexts and `end_flights`
            // paint OUTSIDE `PushIsolation`..`PopIsolation` so above-list overlays are never
            // faded by their ancestor's opacity group.
            let owner_effects = collect_direct_shader_effects(tree, shaders, owner);
            let owner_filter = filters.active_element_filter_for(
                owner,
                tree,
                flights.render_override(owner).and_then(|o| o.filter_blur),
            );
            let has_sandwiched_flight =
                items.iter().any(|op| matches!(op, DrawOp::LiftedFlight(_)))
                    || (flights.has_active()
                        && subtree_has_hosted_flight(tree, layout, &plan, owner, owner_is_full));
            let owner_isolates_opacity = owner_effects.is_empty()
                && owner_filter.is_none()
                && !has_sandwiched_flight
                && node_has_opacity_isolation(tree, layout, transforms, owner);
            if !owner_effects.is_empty() {
                let extra_filter = if owner_filter.is_some() { 2 } else { 0 };
                let mut wrapped = Vec::with_capacity(
                    items.len()
                        + owner_effects.len() * 2
                        + extra_filter
                        + before_flights.len()
                        + after_flights.len()
                        + end_flights.len()
                        + self.scratch_above.len(),
                );
                for &el in before_flights {
                    wrapped.push(DrawOp::LiftedFlight(el));
                }
                for &shader_id in owner_effects.iter().rev() {
                    wrapped.push(DrawOp::PushShaderEffect {
                        node: owner,
                        shader_id,
                    });
                }
                if let Some(filter_id) = owner_filter {
                    wrapped.push(DrawOp::PushFilter {
                        node: owner,
                        filter_id,
                    });
                }
                wrapped.extend_from_slice(&items);
                if let Some(filter_id) = owner_filter {
                    wrapped.push(DrawOp::PopFilter {
                        node: owner,
                        filter_id,
                    });
                }
                if owner != NodeIdx::ROOT {
                    if !owner_is_full {
                        for &(_, _, _, cid) in &self.scratch_above {
                            wrapped.push(DrawOp::ChildCtx(cid));
                        }
                    }
                    for &el in end_flights {
                        wrapped.push(DrawOp::LiftedFlight(el));
                    }
                }
                for &shader_id in &owner_effects {
                    wrapped.push(DrawOp::PopShaderEffect {
                        node: owner,
                        shader_id,
                    });
                }
                for &el in after_flights {
                    wrapped.push(DrawOp::LiftedFlight(el));
                }
                items = wrapped;
            } else if let Some(filter_id) = owner_filter {
                let mut wrapped = Vec::with_capacity(
                    items.len()
                        + 2
                        + before_flights.len()
                        + after_flights.len()
                        + end_flights.len()
                        + self.scratch_above.len(),
                );
                for &el in before_flights {
                    wrapped.push(DrawOp::LiftedFlight(el));
                }
                wrapped.push(DrawOp::PushFilter {
                    node: owner,
                    filter_id,
                });
                wrapped.extend_from_slice(&items);
                wrapped.push(DrawOp::PopFilter {
                    node: owner,
                    filter_id,
                });
                if owner != NodeIdx::ROOT {
                    if !owner_is_full {
                        for &(_, _, _, cid) in &self.scratch_above {
                            wrapped.push(DrawOp::ChildCtx(cid));
                        }
                    }
                    for &el in end_flights {
                        wrapped.push(DrawOp::LiftedFlight(el));
                    }
                }
                for &el in after_flights {
                    wrapped.push(DrawOp::LiftedFlight(el));
                }
                items = wrapped;
            } else if owner_isolates_opacity {
                let mut wrapped = Vec::with_capacity(
                    items.len()
                        + 2
                        + before_flights.len()
                        + after_flights.len()
                        + end_flights.len()
                        + self.scratch_above.len(),
                );
                for &el in before_flights {
                    wrapped.push(DrawOp::LiftedFlight(el));
                }
                wrapped.push(DrawOp::PushIsolation { node: owner });
                wrapped.extend_from_slice(&items);
                wrapped.push(DrawOp::PopIsolation { node: owner });
                if !owner_is_full {
                    for &(_, _, _, cid) in &self.scratch_above {
                        wrapped.push(DrawOp::ChildCtx(cid));
                    }
                }
                for &el in end_flights {
                    wrapped.push(DrawOp::LiftedFlight(el));
                }
                for &el in after_flights {
                    wrapped.push(DrawOp::LiftedFlight(el));
                }
                items = wrapped;
            } else {
                if owner != NodeIdx::ROOT {
                    if !owner_is_full {
                        for &(_, _, _, cid) in &self.scratch_above {
                            items.push(DrawOp::ChildCtx(cid));
                        }
                    }
                    for &el in end_flights {
                        items.push(DrawOp::LiftedFlight(el));
                    }
                }
                if !before_flights.is_empty() || !after_flights.is_empty() {
                    if !before_flights.is_empty() {
                        let mut prefixed = Vec::with_capacity(
                            before_flights.len() + items.len() + after_flights.len(),
                        );
                        for &el in before_flights {
                            prefixed.push(DrawOp::LiftedFlight(el));
                        }
                        prefixed.extend_from_slice(&items);
                        for &el in after_flights {
                            prefixed.push(DrawOp::LiftedFlight(el));
                        }
                        items = prefixed;
                    } else {
                        for &el in after_flights {
                            items.push(DrawOp::LiftedFlight(el));
                        }
                    }
                }
            }

            if let Some(ctx) = self.ctxs.get_mut(ci) {
                ctx.items = items;
            }
            rebuilt = rebuilt.saturating_add(1);
        }
        self.dirty_ctxs.clear();
        rebuilt
    }

    /// Collect a flattened CSS paint-order stream with explicit container brackets
    /// (`EnterContainer`/`LeaveContainer`) and `Marker` entries for `marker_nodes`.
    /// Collect a flattened CSS paint-order op stream with container brackets and
    /// explicit `Marker` entries for interleaved host rendering.
    ///
    /// Any `ShaderEffect` whose subtree contains a `marker_nodes` entry is
    /// omitted from capture bracketing so interleaved native islands and
    /// recording callbacks draw in exact z-order without offscreen hijacking.
    /// Any unclosed capture from an abandoned prior pass is unwound in LIFO order.
    pub fn collect_interleaved_ops(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        flights: &FlightTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        marker_nodes: &[NodeIdx],
    ) -> Vec<InterleavedDrawOp> {
        self.target_pool.begin_frame();
        self.output_pool.begin_frame();
        let _ = self.rebuild_dirty(tree, transforms, layout, flights, shaders, filters);
        unwind_effect_stack(&mut self.interleaved_effect_stack);
        self.interleaved_clip_stack.clear();
        self.interleaved_backdrop_splits = 0;
        let plan = if flights.has_active_surface_lifts() {
            LiftedFlightPlan::build(
                tree,
                transforms,
                layout,
                flights,
                shaders,
                filters,
                &self.owner_to_clips,
                &self.clips,
                &self.ctxs,
            )
        } else {
            LiftedFlightPlan::default()
        };
        let marker_ancestors = build_marker_ancestors(tree, marker_nodes);
        let mut out = Vec::new();
        let promote_interleaved_root =
            marker_nodes.is_empty() && filters.has_any_active_backdrop_filter(tree, flights);
        if promote_interleaved_root {
            out.push(InterleavedDrawOp::Op(DrawOp::PushBackdropRoot {
                node: NodeIdx::ROOT,
            }));
        }
        self.collect_interleaved_ctx(
            StackingCtxId::ROOT,
            tree,
            transforms,
            layout,
            flights,
            shaders,
            filters,
            &plan,
            marker_nodes,
            &marker_ancestors,
            &mut out,
        );
        if promote_interleaved_root {
            out.push(InterleavedDrawOp::Op(DrawOp::PopBackdropRoot {
                node: NodeIdx::ROOT,
            }));
        }
        out
    }

    /// Execute one single [`DrawOp`] into `renderer`, carrying active
    /// `ShaderEffect` capture scopes across sequential interleaved calls.
    ///
    /// When `factory.ore()` is `None` (non-direct recording or callback
    /// renderers without an ORE GPU device), `PushShaderEffect` cleanly bypasses
    /// offscreen capture so all subtree draw callbacks fire directly into
    /// `renderer` without corruption or hijacking.
    #[allow(clippy::too_many_arguments)]
    pub fn execute_single_op(
        &mut self,
        op: DrawOp,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &mut LayoutTable,
        shapes: &mut ShapeTable,
        texts: &mut TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        scripts: &mut ScriptTable,
        shaders: &mut ShaderTable,
        filters: &mut FilterTable,
        models: &mut Model3dTable,
        scene3d: &mut Scene3dTable,
        input: &InputTable,
        flights: &FlightTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) {
        self.static_path_cache.in_draw_pass = false;
        let mut stats = DrawStats {
            backdrop_splits: self.interleaved_backdrop_splits,
            ..DrawStats::default()
        };
        let mut effect_stack = std::mem::take(&mut self.interleaved_effect_stack);
        let mut clip_stack = std::mem::take(&mut self.interleaved_clip_stack);
        self.execute_op(
            op,
            tree,
            transforms,
            layout,
            shapes,
            texts,
            media,
            videos,
            scripts,
            shaders,
            filters,
            models,
            scene3d,
            input,
            flights,
            renderer,
            factory,
            &mut effect_stack,
            &mut clip_stack,
            &mut stats,
            true,
            None,
        );
        self.interleaved_backdrop_splits = stats.backdrop_splits;
        self.interleaved_effect_stack = effect_stack;
        self.interleaved_clip_stack = clip_stack;
        self.static_path_cache.end_draw_pass();
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_interleaved_ctx(
        &self,
        ctx_id: StackingCtxId,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        flights: &FlightTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        plan: &LiftedFlightPlan,
        marker_nodes: &[NodeIdx],
        marker_ancestors: &NodeSet,
        out: &mut Vec<InterleavedDrawOp>,
    ) {
        let Some(owner) = self
            .ctxs
            .get(ctx_id.as_usize())
            .filter(|c| c.alive)
            .map(|c| c.owner)
        else {
            return;
        };
        if !tree.is_idx_alive(owner) {
            return;
        }
        let owner_lifted = owner != NodeIdx::ROOT && flights.is_surface_lifted(owner);
        let before_flights = plan.before(owner);
        let after_flights = plan.at_or_after(owner);
        let end_flights = plan.end_of_container(owner);

        if owner_lifted {
            for &el in before_flights {
                out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
            }
            for &el in after_flights {
                out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
            }
            for &el in end_flights {
                out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
            }
            return;
        }

        let mut neg_ctxs: Vec<(i32, usize, StackingCtxId)> = Vec::new();
        let mut pos_z0: Vec<Z0Entry> = Vec::new();
        let mut pos_gt0: Vec<(i32, usize, StackingCtxId)> = Vec::new();
        let mut pos_above: Vec<(i32, f32, usize, StackingCtxId)> = Vec::new();

        let is_non_root_box = owner != NodeIdx::ROOT && tree.kind(owner) == NodeKind::Box;
        let owner_is_full = owner != NodeIdx::ROOT
            && node_isolation_kind(
                tree,
                layout,
                shaders,
                &self.owner_to_clips,
                &self.clips,
                owner,
            ) == NodeIsolation::Full;

        for &el in before_flights {
            out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
        }
        let owner_effects = if marker_ancestors.contains(&owner) {
            Vec::new()
        } else {
            collect_direct_shader_effects(tree, shaders, owner)
        };
        let owner_filter = if marker_ancestors.contains(&owner) {
            None
        } else {
            filters.active_element_filter_for(
                owner,
                tree,
                flights.render_override(owner).and_then(|o| o.filter_blur),
            )
        };
        let owner_isolates_opacity = owner_effects.is_empty()
            && owner_filter.is_none()
            && !marker_ancestors.contains(&owner)
            && node_has_opacity_isolation(tree, layout, transforms, owner);
        let owner_backdrop_root = owner != NodeIdx::ROOT
            && owner_effects.is_empty()
            && owner_filter.is_none()
            && !owner_isolates_opacity
            && !marker_ancestors.contains(&owner)
            && filters
                .active_backdrop_filter_for(
                    owner,
                    tree,
                    flights.render_override(owner).and_then(|o| o.backdrop_blur),
                )
                .is_some()
            && filters.subtree_has_active_backdrop_filter(owner, tree, flights);
        for &shader_id in owner_effects.iter().rev() {
            out.push(InterleavedDrawOp::Op(DrawOp::PushShaderEffect {
                node: owner,
                shader_id,
            }));
        }
        if let Some(filter_id) = owner_filter {
            out.push(InterleavedDrawOp::Op(DrawOp::PushFilter {
                node: owner,
                filter_id,
            }));
        }
        let push_iso_idx = if owner_isolates_opacity {
            let pos = out.len();
            out.push(InterleavedDrawOp::Op(DrawOp::PushIsolation { node: owner }));
            Some(pos)
        } else {
            None
        };
        if owner_backdrop_root {
            out.push(InterleavedDrawOp::Op(DrawOp::PushBackdropRoot {
                node: owner,
            }));
        }
        if is_non_root_box {
            out.push(InterleavedDrawOp::EnterContainer(owner));
        }

        let owner_clips = is_non_root_box
            && tree
                .flags(owner)
                .intersects(NodeFlags(NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0));
        let owner_has_shape_clips = !self.owner_to_clips.is_empty()
            && self
                .owner_to_clips
                .get(&owner)
                .is_some_and(|ids| !ids.is_empty());
        let neg_inside_owner_clip = owner_clips || owner_has_shape_clips;

        hoist_escaped_ctxs(
            tree,
            layout,
            flights,
            shaders,
            &self.ctxs,
            &self.owner_to_clips,
            &self.clips,
            plan,
            owner,
            ctx_id,
            Some(&mut neg_ctxs),
            None,
            None,
        );
        if !neg_ctxs.is_empty() {
            crate::compact_sort::sort_by(&mut neg_ctxs, |a, b| {
                a.0.cmp(&b.0).then(a.1.cmp(&b.1))
            });
        }
        if !neg_inside_owner_clip {
            for &(_, _, cid) in &neg_ctxs {
                self.collect_interleaved_ctx(
                    cid,
                    tree,
                    transforms,
                    layout,
                    flights,
                    shaders,
                    filters,
                    plan,
                    marker_nodes,
                    marker_ancestors,
                    out,
                );
            }
        }

        let mut pushed_owner_clip = false;
        if is_non_root_box {
            let box_id = BoxId(tree.payload(owner));
            let flags = tree.flags(owner);
            if flags.contains(NodeFlags::HAS_BOX_PAINT)
                || filters.awake_filter_for_owner(owner, tree).is_some()
            {
                out.push(InterleavedDrawOp::Op(DrawOp::BoxPaint {
                    node: owner,
                    box_id,
                }));
            }
            if flags.intersects(NodeFlags(NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0)) {
                out.push(InterleavedDrawOp::Op(DrawOp::PushClipBox {
                    node: owner,
                    box_id,
                }));
                pushed_owner_clip = true;
            }
        }
        let mut owner_shape_clips = 0usize;
        if !self.owner_to_clips.is_empty() {
            let mut clip_ops = Vec::new();
            owner_shape_clips = push_node_shape_clips(
                &self.owner_to_clips,
                &self.clips,
                tree,
                owner,
                &mut clip_ops,
            );
            for op in clip_ops {
                out.push(InterleavedDrawOp::Op(op));
            }
        }
        if marker_nodes.contains(&owner) {
            out.push(InterleavedDrawOp::Marker(owner));
        }
        if neg_inside_owner_clip {
            for &(_, _, cid) in &neg_ctxs {
                self.collect_interleaved_ctx(
                    cid,
                    tree,
                    transforms,
                    layout,
                    flights,
                    shaders,
                    filters,
                    plan,
                    marker_nodes,
                    marker_ancestors,
                    out,
                );
            }
        }

        self.collect_interleaved_subtree(
            tree,
            transforms,
            layout,
            flights,
            shaders,
            filters,
            plan,
            owner,
            ctx_id,
            marker_nodes,
            marker_ancestors,
            out,
            None,
            &mut pos_z0,
            Some(&mut pos_gt0),
            Some(&mut pos_above),
        );

        for z0 in pos_z0 {
            match z0 {
                Z0Entry::Ctx(cid) => {
                    self.collect_interleaved_ctx(
                        cid,
                        tree,
                        transforms,
                        layout,
                        flights,
                        shaders,
                        filters,
                        plan,
                        marker_nodes,
                        marker_ancestors,
                        out,
                    );
                }
                Z0Entry::PositionedAuto(node) => {
                    self.emit_interleaved_positioned_auto(
                        tree,
                        transforms,
                        layout,
                        flights,
                        shaders,
                        filters,
                        plan,
                        node,
                        ctx_id,
                        marker_nodes,
                        marker_ancestors,
                        out,
                    );
                }
            }
        }
        if !pos_gt0.is_empty() {
            crate::compact_sort::sort_by(&mut pos_gt0, |a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            for &(_, _, cid) in &pos_gt0 {
                self.collect_interleaved_ctx(
                    cid,
                    tree,
                    transforms,
                    layout,
                    flights,
                    shaders,
                    filters,
                    plan,
                    marker_nodes,
                    marker_ancestors,
                    out,
                );
            }
        }
        if !pos_above.is_empty() {
            crate::compact_sort::sort_by(&mut pos_above, |a, b| {
                a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
            });
        }
        if owner_is_full {
            for &(_, _, _, cid) in &pos_above {
                self.collect_interleaved_ctx(
                    cid,
                    tree,
                    transforms,
                    layout,
                    flights,
                    shaders,
                    filters,
                    plan,
                    marker_nodes,
                    marker_ancestors,
                    out,
                );
            }
        }
        for _ in 0..owner_shape_clips {
            out.push(InterleavedDrawOp::Op(DrawOp::PopClip));
        }
        if pushed_owner_clip {
            out.push(InterleavedDrawOp::Op(DrawOp::PopClip));
        }
        if owner_backdrop_root {
            out.push(InterleavedDrawOp::Op(DrawOp::PopBackdropRoot {
                node: owner,
            }));
        }
        if owner != NodeIdx::ROOT
            && let Some(filter_id) = owner_filter
        {
            out.push(InterleavedDrawOp::Op(DrawOp::PopFilter {
                node: owner,
                filter_id,
            }));
        }
        if let Some(pos) = push_iso_idx {
            let has_sandwiched_flight = out.get(pos.saturating_add(1)..).is_some_and(|slice| {
                slice
                    .iter()
                    .any(|op| matches!(op, InterleavedDrawOp::Op(DrawOp::LiftedFlight(_))))
            });
            if has_sandwiched_flight {
                out.remove(pos);
            } else {
                out.push(InterleavedDrawOp::Op(DrawOp::PopIsolation { node: owner }));
            }
        }
        if owner == NodeIdx::ROOT {
            for &el in end_flights {
                out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
            }
            for &(_, _, _, cid) in &pos_above {
                self.collect_interleaved_ctx(
                    cid,
                    tree,
                    transforms,
                    layout,
                    flights,
                    shaders,
                    filters,
                    plan,
                    marker_nodes,
                    marker_ancestors,
                    out,
                );
            }
            if let Some(filter_id) = owner_filter {
                out.push(InterleavedDrawOp::Op(DrawOp::PopFilter {
                    node: owner,
                    filter_id,
                }));
            }
        } else {
            if !owner_is_full {
                for &(_, _, _, cid) in &pos_above {
                    self.collect_interleaved_ctx(
                        cid,
                        tree,
                        transforms,
                        layout,
                        flights,
                        shaders,
                        filters,
                        plan,
                        marker_nodes,
                        marker_ancestors,
                        out,
                    );
                }
            }
            for &el in end_flights {
                out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
            }
        }
        if is_non_root_box {
            out.push(InterleavedDrawOp::LeaveContainer(owner));
        }
        for &shader_id in &owner_effects {
            out.push(InterleavedDrawOp::Op(DrawOp::PopShaderEffect {
                node: owner,
                shader_id,
            }));
        }
        for &el in after_flights {
            out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_interleaved_node(
        &self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        flights: &FlightTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        plan: &LiftedFlightPlan,
        child: NodeIdx,
        current_ctx: StackingCtxId,
        marker_nodes: &[NodeIdx],
        marker_ancestors: &NodeSet,
        out: &mut Vec<InterleavedDrawOp>,
        neg_ctxs: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
        pos_z0: &mut Vec<Z0Entry>,
        pos_gt0: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
        pos_above: Option<&mut Vec<(i32, f32, usize, StackingCtxId)>>,
        is_positioned_auto: bool,
    ) {
        let flags = tree.flags(child);
        let child_lifted = flights.is_surface_lifted(child) || is_overlay_root(tree, layout, child);
        for &el in plan.before(child) {
            out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
        }
        if !child_lifted {
            let kind = tree.kind(child);
            let child_effects = if marker_ancestors.contains(&child) {
                Vec::new()
            } else {
                collect_direct_shader_effects(tree, shaders, child)
            };
            for &shader_id in child_effects.iter().rev() {
                out.push(InterleavedDrawOp::Op(DrawOp::PushShaderEffect {
                    node: child,
                    shader_id,
                }));
            }
            let is_box = kind == NodeKind::Box;
            if is_box {
                out.push(InterleavedDrawOp::EnterContainer(child));
            }
            let pushed_clip = is_box
                && flags.intersects(NodeFlags(NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0));
            if is_box
                && (flags.contains(NodeFlags::HAS_BOX_PAINT)
                    || filters.awake_filter_for_owner(child, tree).is_some())
            {
                out.push(InterleavedDrawOp::Op(DrawOp::BoxPaint {
                    node: child,
                    box_id: BoxId(tree.payload(child)),
                }));
            }
            if pushed_clip {
                out.push(InterleavedDrawOp::Op(DrawOp::PushClipBox {
                    node: child,
                    box_id: BoxId(tree.payload(child)),
                }));
            }
            let mut shape_clips = 0usize;
            if !self.owner_to_clips.is_empty() {
                let mut clip_ops = Vec::new();
                shape_clips = push_node_shape_clips(
                    &self.owner_to_clips,
                    &self.clips,
                    tree,
                    child,
                    &mut clip_ops,
                );
                for op in clip_ops {
                    out.push(InterleavedDrawOp::Op(op));
                }
            }
            if marker_nodes.contains(&child) {
                out.push(InterleavedDrawOp::Marker(child));
            }
            match kind {
                NodeKind::Shape => {
                    out.push(InterleavedDrawOp::Op(DrawOp::Shape {
                        node: child,
                        shape_id: ShapeId(tree.payload(child)),
                    }));
                }
                NodeKind::Text => {
                    out.push(InterleavedDrawOp::Op(DrawOp::Text {
                        node: child,
                        text_id: TextId(tree.payload(child)),
                    }));
                }
                NodeKind::TextInput => {
                    out.push(InterleavedDrawOp::Op(DrawOp::TextInput {
                        node: child,
                        text_input_id: TextInputId(tree.payload(child)),
                    }));
                }
                NodeKind::Image => {
                    out.push(InterleavedDrawOp::Op(DrawOp::Image {
                        node: child,
                        image_id: ImageId(tree.payload(child)),
                    }));
                }
                NodeKind::Video => {
                    out.push(InterleavedDrawOp::Op(DrawOp::Video {
                        node: child,
                        video_id: VideoId(tree.payload(child)),
                    }));
                }
                NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout => {
                    out.push(InterleavedDrawOp::Op(DrawOp::Scripted {
                        node: child,
                        script_id: ScriptId(tree.payload(child)),
                    }));
                }
                NodeKind::ShaderDrawable => {
                    out.push(InterleavedDrawOp::Op(DrawOp::Shader {
                        node: child,
                        shader_id: ShaderId(tree.payload(child)),
                    }));
                }
                NodeKind::Model3d => {
                    out.push(InterleavedDrawOp::Op(DrawOp::Model3d {
                        node: child,
                        model_id: Model3dId(tree.payload(child)),
                    }));
                }
                NodeKind::Scene3d => {
                    out.push(InterleavedDrawOp::Op(DrawOp::Scene3d {
                        node: child,
                        scene3d_id: Scene3dId(tree.payload(child)),
                    }));
                }
                _ => {}
            }
            if !is_leaf_draw_kind(kind) {
                let iso = node_isolation_kind(
                    tree,
                    layout,
                    shaders,
                    &self.owner_to_clips,
                    &self.clips,
                    child,
                );
                if iso != NodeIsolation::None {
                    let mut local_neg = Vec::new();
                    let mut local_z0 = Vec::new();
                    let mut local_gt0 = Vec::new();
                    let mut local_above = Vec::new();
                    hoist_escaped_ctxs(
                        tree,
                        layout,
                        flights,
                        shaders,
                        &self.ctxs,
                        &self.owner_to_clips,
                        &self.clips,
                        plan,
                        child,
                        current_ctx,
                        Some(&mut local_neg),
                        None,
                        None,
                    );
                    if !local_neg.is_empty() {
                        crate::compact_sort::sort_by(&mut local_neg, |a, b| {
                        a.0.cmp(&b.0).then(a.1.cmp(&b.1))
                    });
                        for &(_, _, cid) in &local_neg {
                            self.collect_interleaved_ctx(
                                cid,
                                tree,
                                transforms,
                                layout,
                                flights,
                                shaders,
                                filters,
                                plan,
                                marker_nodes,
                                marker_ancestors,
                                out,
                            );
                        }
                    }
                    let above_target = if iso == NodeIsolation::Full {
                        Some(&mut local_above)
                    } else {
                        pos_above
                    };
                    self.collect_interleaved_subtree(
                        tree,
                        transforms,
                        layout,
                        flights,
                        shaders,
                        filters,
                        plan,
                        child,
                        current_ctx,
                        marker_nodes,
                        marker_ancestors,
                        out,
                        None,
                        &mut local_z0,
                        Some(&mut local_gt0),
                        above_target,
                    );
                    for z0 in local_z0 {
                        match z0 {
                            Z0Entry::Ctx(cid) => {
                                self.collect_interleaved_ctx(
                                    cid,
                                    tree,
                                    transforms,
                                    layout,
                                    flights,
                                    shaders,
                                    filters,
                                    plan,
                                    marker_nodes,
                                    marker_ancestors,
                                    out,
                                );
                            }
                            Z0Entry::PositionedAuto(node) => {
                                self.emit_interleaved_positioned_auto(
                                    tree,
                                    transforms,
                                    layout,
                                    flights,
                                    shaders,
                                    filters,
                                    plan,
                                    node,
                                    current_ctx,
                                    marker_nodes,
                                    marker_ancestors,
                                    out,
                                );
                            }
                        }
                    }
                    if !local_gt0.is_empty() {
                        crate::compact_sort::sort_by(&mut local_gt0, |a, b| {
                        a.0.cmp(&b.0).then(a.1.cmp(&b.1))
                    });
                        for &(_, _, cid) in &local_gt0 {
                            self.collect_interleaved_ctx(
                                cid,
                                tree,
                                transforms,
                                layout,
                                flights,
                                shaders,
                                filters,
                                plan,
                                marker_nodes,
                                marker_ancestors,
                                out,
                            );
                        }
                    }
                    if iso == NodeIsolation::Full && !local_above.is_empty() {
                        crate::compact_sort::sort_by(&mut local_above, |a, b| {
                            a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
                        });
                        for &(_, _, _, cid) in &local_above {
                            self.collect_interleaved_ctx(
                                cid,
                                tree,
                                transforms,
                                layout,
                                flights,
                                shaders,
                                filters,
                                plan,
                                marker_nodes,
                                marker_ancestors,
                                out,
                            );
                        }
                    }
                } else if is_positioned_auto {
                    let mut local_z0 = Vec::new();
                    self.collect_interleaved_subtree(
                        tree,
                        transforms,
                        layout,
                        flights,
                        shaders,
                        filters,
                        plan,
                        child,
                        current_ctx,
                        marker_nodes,
                        marker_ancestors,
                        out,
                        None,
                        &mut local_z0,
                        None,
                        None,
                    );
                    for z0 in local_z0 {
                        match z0 {
                            Z0Entry::Ctx(cid) => {
                                self.collect_interleaved_ctx(
                                    cid,
                                    tree,
                                    transforms,
                                    layout,
                                    flights,
                                    shaders,
                                    filters,
                                    plan,
                                    marker_nodes,
                                    marker_ancestors,
                                    out,
                                );
                            }
                            Z0Entry::PositionedAuto(node) => {
                                self.emit_interleaved_positioned_auto(
                                    tree,
                                    transforms,
                                    layout,
                                    flights,
                                    shaders,
                                    filters,
                                    plan,
                                    node,
                                    current_ctx,
                                    marker_nodes,
                                    marker_ancestors,
                                    out,
                                );
                            }
                        }
                    }
                } else {
                    self.collect_interleaved_subtree(
                        tree,
                        transforms,
                        layout,
                        flights,
                        shaders,
                        filters,
                        plan,
                        child,
                        current_ctx,
                        marker_nodes,
                        marker_ancestors,
                        out,
                        neg_ctxs,
                        pos_z0,
                        pos_gt0,
                        pos_above,
                    );
                }
            }
            for _ in 0..shape_clips {
                out.push(InterleavedDrawOp::Op(DrawOp::PopClip));
            }
            if pushed_clip {
                out.push(InterleavedDrawOp::Op(DrawOp::PopClip));
            }
            if is_box {
                out.push(InterleavedDrawOp::LeaveContainer(child));
            }
            for &shader_id in &child_effects {
                out.push(InterleavedDrawOp::Op(DrawOp::PopShaderEffect {
                    node: child,
                    shader_id,
                }));
            }
        }
        for &el in plan.at_or_after(child) {
            out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
        }
        for &el in plan.end_of_container(child) {
            out.push(InterleavedDrawOp::Op(DrawOp::LiftedFlight(el)));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_interleaved_positioned_auto(
        &self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        flights: &FlightTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        plan: &LiftedFlightPlan,
        node: NodeIdx,
        current_ctx: StackingCtxId,
        marker_nodes: &[NodeIdx],
        marker_ancestors: &NodeSet,
        out: &mut Vec<InterleavedDrawOp>,
    ) {
        let mut unused_z0 = Vec::new();
        self.emit_interleaved_node(
            tree,
            transforms,
            layout,
            flights,
            shaders,
            filters,
            plan,
            node,
            current_ctx,
            marker_nodes,
            marker_ancestors,
            out,
            None,
            &mut unused_z0,
            None,
            None,
            true,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_interleaved_subtree(
        &self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        flights: &FlightTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        plan: &LiftedFlightPlan,
        parent: NodeIdx,
        current_ctx: StackingCtxId,
        marker_nodes: &[NodeIdx],
        marker_ancestors: &NodeSet,
        out: &mut Vec<InterleavedDrawOp>,
        mut neg_ctxs: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
        pos_z0: &mut Vec<Z0Entry>,
        mut pos_gt0: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
        mut pos_above: Option<&mut Vec<(i32, f32, usize, StackingCtxId)>>,
    ) {
        let mut child = tree.first_child(parent);
        while child.is_some() {
            let flags = tree.flags(child);
            if !flags.intersects(NodeFlags::ASLEEP) && !flags.intersects(NodeFlags::COLLAPSED) {
                let child_lifted =
                    flights.is_surface_lifted(child) || is_overlay_root(tree, layout, child);
                let child_ctx = tree.stacking_ctx(child);
                if flags.contains(NodeFlags::IS_STACKING_CTX) && child_ctx != current_ctx {
                    if (!child_lifted || plan.has_hosted_at(child))
                        && let Some(c) = self.ctxs.get(child_ctx.as_usize()).filter(|c| c.alive)
                    {
                        if c.fade_outside == 3 {
                            if let Some(buf) = pos_above.as_deref_mut() {
                                buf.push((c.z_index, c.above_rank, buf.len(), child_ctx));
                            }
                        } else if c.z_index < 0 {
                            if let Some(buf) = neg_ctxs.as_deref_mut() {
                                buf.push((c.z_index, buf.len(), child_ctx));
                            }
                        } else if c.z_index > 0 {
                            if let Some(buf) = pos_gt0.as_deref_mut() {
                                buf.push((c.z_index, buf.len(), child_ctx));
                            }
                        } else {
                            // CSS 2.1 Appendix E Step 8: z-index: 0 and opacity < 1
                            // stacking contexts interleave in tree order with positioned
                            // `z-index: auto` boxes after in-flow non-positioned blocks.
                            pos_z0.push(Z0Entry::Ctx(child_ctx));
                        }
                    }
                } else if is_positioned_box(tree, layout, child) {
                    if !child_lifted || plan.has_hosted_at(child) {
                        pos_z0.push(Z0Entry::PositionedAuto(child));
                    }
                    if !child_lifted && !is_leaf_draw_kind(tree.kind(child)) {
                        match node_isolation_kind(
                            tree,
                            layout,
                            shaders,
                            &self.owner_to_clips,
                            &self.clips,
                            child,
                        ) {
                            NodeIsolation::Full => {}
                            NodeIsolation::ClipAllowsAbove => {
                                if pos_above.is_some() {
                                    hoist_escaped_ctxs(
                                        tree,
                                        layout,
                                        flights,
                                        shaders,
                                        &self.ctxs,
                                        &self.owner_to_clips,
                                        &self.clips,
                                        plan,
                                        child,
                                        current_ctx,
                                        None,
                                        None,
                                        pos_above.as_deref_mut(),
                                    );
                                }
                            }
                            NodeIsolation::None => {
                                if neg_ctxs.is_some() || pos_gt0.is_some() || pos_above.is_some() {
                                    hoist_escaped_ctxs(
                                        tree,
                                        layout,
                                        flights,
                                        shaders,
                                        &self.ctxs,
                                        &self.owner_to_clips,
                                        &self.clips,
                                        plan,
                                        child,
                                        current_ctx,
                                        neg_ctxs.as_deref_mut(),
                                        pos_gt0.as_deref_mut(),
                                        pos_above.as_deref_mut(),
                                    );
                                }
                            }
                        }
                    }
                } else {
                    self.emit_interleaved_node(
                        tree,
                        transforms,
                        layout,
                        flights,
                        shaders,
                        filters,
                        plan,
                        child,
                        current_ctx,
                        marker_nodes,
                        marker_ancestors,
                        out,
                        neg_ctxs.as_deref_mut(),
                        pos_z0,
                        pos_gt0.as_deref_mut(),
                        pos_above.as_deref_mut(),
                        false,
                    );
                }
            }
            child = tree.next_sibling(child);
        }
    }

    /// Rebuild dirty contexts and emit draw calls directly into `renderer`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &mut LayoutTable,
        shapes: &mut ShapeTable,
        texts: &mut TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        scripts: &mut ScriptTable,
        shaders: &mut ShaderTable,
        filters: &mut FilterTable,
        models: &mut Model3dTable,
        scene3d: &mut Scene3dTable,
        input: &InputTable,
        flights: &FlightTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) -> DrawStats {
        self.target_pool.sync_render_domain(factory);
        self.output_pool.sync_render_domain(factory);
        self.target_pool.begin_frame();
        self.output_pool.begin_frame();
        self.static_path_cache.begin_draw_pass(factory);
        shaders.begin_frame(factory);
        filters.begin_frame_with_pool(Some(&mut self.output_pool));
        self.direct_screen_rendered_shaders.clear();
        self.precomputed_occluders.clear();
        let screen_target_ctx = self.screen_target_context.take();
        shaders.prewarm_mounted_assets(factory);
        scene3d.prewarm_builtin_shaders(factory);
        scene3d.prewarm_registered_materials(factory);
        filters.prewarm_pipelines(factory);
        shaders.prewarm_deferred_assets(factory);
        let ctxs_rebuilt = self.rebuild_dirty(tree, transforms, layout, flights, shaders, filters);
        let mut stats = DrawStats {
            ctxs_rebuilt,
            ..DrawStats::default()
        };
        let mut effect_stack = Vec::new();
        let mut clip_stack = Vec::new();
        // Auto-promote the root Backdrop Root into a pooled full-viewport `SceneTex`
        // ONLY on frames with >= 1 active `backdrop-filter:` (zero overhead otherwise),
        // eliding `SceneTex` entirely when every active visible `backdrop-filter:` can
        // sample directly from an already-rendered retained ORE texture with provable
        // pixel equivalence.
        let needs_scene_tex = filters.has_any_active_backdrop_filter(tree, flights);
        let mut direct_backdrop = None;
        if needs_scene_tex
            && factory.ore().is_some()
            && let Some(host) = factory.canvas_content_host()
            && host.borrow().supports_interleaved_ore()
        {
            let vw = transforms
                .width
                .get(NodeIdx::ROOT.as_usize())
                .copied()
                .unwrap_or(0.0);
            let vh = transforms
                .height
                .get(NodeIdx::ROOT.as_usize())
                .copied()
                .unwrap_or(0.0);
            if vw > 0.0 && vh > 0.0 {
                direct_backdrop = self.plan_direct_ore_backdrop(
                    tree,
                    transforms,
                    layout,
                    shapes,
                    texts,
                    media,
                    videos,
                    shaders,
                    filters,
                    models,
                    scene3d,
                    input,
                    flights,
                    &host,
                    renderer,
                    factory,
                    vw,
                    vh,
                );
                if direct_backdrop.is_none()
                    && let Some((cap, bucket_clip_px)) = self
                        .begin_bucketed_clamped_offscreen_capture(
                            host,
                            factory,
                            vw,
                            vh,
                            Mat2D::default(),
                            crate::target_pool::MAX_POOL_TARGET_BYTES,
                        )
                {
                    push_offscreen_capture(
                        &mut effect_stack,
                        CaptureKind::BackdropRoot {
                            node: NodeIdx::ROOT,
                        },
                        Some(cap),
                        vw,
                        vh,
                        None,
                        0,
                        0,
                        Mat2D::default(),
                        1.0,
                        1.0,
                    );
                    if let Some(pushed) = effect_stack.last_mut() {
                        pushed.bucket_clip_px = bucket_clip_px;
                    }
                }
            }
        }
        // When eliding `SceneTex`, preserve its implicit `[0..vw, 0..vh]` root
        // viewport clip so oversized producers/draws stay clipped identically.
        let pushed_direct_viewport_clip = direct_backdrop.is_some();
        if pushed_direct_viewport_clip {
            let vw = transforms
                .width
                .get(NodeIdx::ROOT.as_usize())
                .copied()
                .unwrap_or(0.0);
            let vh = transforms
                .height
                .get(NodeIdx::ROOT.as_usize())
                .copied()
                .unwrap_or(0.0);
            renderer.save();
            if let Some(clip_rp) = self
                .static_path_cache
                .get_or_build_origin_rect(factory, vw, vh)
            {
                renderer.clip_path(clip_rp);
            }
        }
        self.allow_occlusion_culling = !needs_scene_tex && factory.ore().is_some();
        // Fast path: merge leading root-level time-animated `Surface` `<shader>`
        // layers (before any Rive draw, rounded clip, isolation, or filter) into
        // ONE direct `targetView()` ORE render pass — zero offscreen full-screen
        // `RenderCanvas` allocations, zero DRAM write/read round-trips, and zero
        // full-screen Rive atomic/PLS image-mesh compositing.
        if let Some(screen_ctx) = screen_target_ctx
            && !needs_scene_tex
            && direct_backdrop.is_none()
            && effect_stack.is_empty()
            && screen_ctx.width_px > 0
            && screen_ctx.height_px > 0
            && shaders.has_any_surface_shader()
            && !scripts.has_any_awake_script(tree)
            && factory.ore().is_some()
        {
            let mut direct_requests = Vec::new();
            let mut visited_ctxs = Vec::new();
            let mut direct_clip_stack = vec![[
                0.0f32,
                0.0f32,
                screen_ctx.width_px as f32,
                screen_ctx.height_px as f32,
            ]];
            let mut keep_scanning = true;
            collect_leading_direct_screen_shaders(
                &self.ctxs,
                StackingCtxId::ROOT,
                &screen_ctx,
                tree,
                transforms,
                layout,
                shaders,
                filters,
                input,
                flights,
                &mut direct_clip_stack,
                &mut visited_ctxs,
                &mut direct_requests,
                &mut keep_scanning,
            );
            if !direct_requests.is_empty() {
                let mut any_occluded = false;
                if self.allow_occlusion_culling {
                    self.precomputed_occluders.resize(self.ctxs.len(), None);
                    for &cid in &visited_ctxs {
                        let slot = cid.as_usize();
                        let occ = if let Some(cached) =
                            self.precomputed_occluders.get(slot).copied().flatten()
                        {
                            cached
                        } else {
                            let v = find_ctx_full_viewport_occluder(
                                &self.ctxs,
                                cid,
                                tree,
                                transforms,
                                layout,
                                shapes,
                                flights,
                            );
                            if let Some(entry) = self.precomputed_occluders.get_mut(slot) {
                                *entry = Some(v);
                            }
                            v
                        };
                        if occ > 0 {
                            any_occluded = true;
                            break;
                        }
                    }
                }
                if !any_occluded
                    && shaders.execute_direct_screen_batch(
                        &direct_requests,
                        (screen_ctx.width_px, screen_ctx.height_px),
                        screen_ctx.clear_color,
                        media,
                        videos,
                        Some(&mut self.output_pool),
                        factory,
                    )
                {
                    for req in &direct_requests {
                        self.direct_screen_rendered_shaders.push(req.shader_id);
                    }
                    stats.shaders_drawn = stats.shaders_drawn.saturating_add(direct_requests.len());
                }
            }
        }
        self.draw_ctx(
            StackingCtxId::ROOT,
            tree,
            transforms,
            layout,
            shapes,
            texts,
            media,
            videos,
            scripts,
            shaders,
            filters,
            models,
            scene3d,
            input,
            flights,
            renderer,
            factory,
            &mut effect_stack,
            &mut clip_stack,
            &mut stats,
            direct_backdrop.as_mut(),
        );
        self.draw_top_layer_overlays(
            tree,
            transforms,
            layout,
            shapes,
            texts,
            media,
            videos,
            scripts,
            shaders,
            filters,
            models,
            scene3d,
            input,
            flights,
            renderer,
            factory,
            &mut effect_stack,
            &mut stats,
        );
        self.allow_occlusion_culling = false;
        self.direct_screen_rendered_shaders.clear();
        self.precomputed_occluders.clear();
        if pushed_direct_viewport_clip {
            renderer.restore();
        }
        if effect_stack.last().is_some_and(|c| {
            c.kind
                == CaptureKind::BackdropRoot {
                    node: NodeIdx::ROOT,
                }
        }) && let Some(mut scene_capture) = effect_stack.pop()
        {
            scene_capture.finish_content();
            if !scene_capture.borrowed
                && let Some(scene_canvas) = scene_capture.canvas.as_ref()
            {
                composite_captured_canvas(
                    &scene_capture,
                    scene_canvas,
                    renderer,
                    factory,
                    &mut self.static_path_cache,
                );
            }
        }
        unwind_effect_stack(&mut effect_stack);
        self.static_path_cache.end_draw_pass();
        stats
    }

    /// Rebuild dirty contexts and emit draw calls into a host-owned, already-populated
    /// [`ExternalBackdropRoot`] canvas.
    ///
    /// Any `backdrop-filter:` boxes in this scene sample and blur the pixels already
    /// present in `backdrop.canvas` (as well as earlier siblings of this scene). The
    /// resumed canvas content pass is closed before returning, and the caller retains
    /// ownership of `backdrop.canvas` for further layer draws or final compositing.
    ///
    /// Returns `Err(BackdropRootDrawError::NotStarted)` without modifying
    /// `backdrop.canvas` if `backdrop` has invalid dimensions/transforms or the
    /// initial `resume_canvas_content` returns `None`. Returns
    /// `Err(BackdropRootDrawError::InterruptedMidFrame)` if a mid-frame resume fails
    /// after a backdrop blur split (leaving `backdrop.canvas` closed and potentially
    /// partially written).
    #[allow(clippy::too_many_arguments)]
    pub fn draw_into_backdrop_root(
        &mut self,
        backdrop: ExternalBackdropRoot,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &mut LayoutTable,
        shapes: &mut ShapeTable,
        texts: &mut TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        scripts: &mut ScriptTable,
        shaders: &mut ShaderTable,
        filters: &mut FilterTable,
        models: &mut Model3dTable,
        scene3d: &mut Scene3dTable,
        input: &InputTable,
        flights: &FlightTable,
        factory: &mut dyn Factory,
    ) -> Result<DrawStats, BackdropRootDrawError> {
        if !backdrop.is_valid() {
            return Err(BackdropRootDrawError::NotStarted);
        }
        let Some(mut resumed) = backdrop
            .host
            .borrow_mut()
            .resume_canvas_content(backdrop.canvas.clone())
        else {
            return Err(BackdropRootDrawError::NotStarted);
        };
        resumed.transform(RenderMat2D(*backdrop.capture_xform.values()));

        self.target_pool.sync_render_domain(factory);
        self.output_pool.sync_render_domain(factory);
        self.target_pool.begin_frame();
        self.output_pool.begin_frame();
        self.static_path_cache.begin_draw_pass(factory);
        shaders.begin_frame(factory);
        filters.begin_frame_with_pool(Some(&mut self.output_pool));
        self.direct_screen_rendered_shaders.clear();
        self.precomputed_occluders.clear();
        let _ = self.screen_target_context.take();
        shaders.prewarm_mounted_assets(factory);
        scene3d.prewarm_builtin_shaders(factory);
        scene3d.prewarm_registered_materials(factory);
        filters.prewarm_pipelines(factory);
        shaders.prewarm_deferred_assets(factory);
        let ctxs_rebuilt = self.rebuild_dirty(tree, transforms, layout, flights, shaders, filters);
        let mut stats = DrawStats {
            ctxs_rebuilt,
            ..DrawStats::default()
        };
        let mut effect_stack = Vec::new();
        let mut clip_stack = Vec::new();
        effect_stack.push(ActiveOffscreenCapture {
            kind: CaptureKind::BackdropRoot {
                node: NodeIdx::ROOT,
            },
            host: Some(backdrop.host),
            canvas: Some(backdrop.canvas),
            renderer: Some(resumed),
            width: backdrop.width,
            height: backdrop.height,
            capture_scale_x: backdrop.scale_x,
            capture_scale_y: backdrop.scale_y,
            capture_xform: backdrop.capture_xform,
            bucket_clip_px: None,
            clip_base_len: 0,
            backdrop_depth: 0,
            coalesced_backdrops: NodeMap::new(),
            world: Mat2D::default(),
            opacity: 1.0,
            world_opacity: 1.0,
            finished: false,
            borrowed: true,
            resume_failed: false,
            fallback_unshaded: false,
        });

        let mut null_renderer = NullRenderer::new();
        self.draw_ctx(
            StackingCtxId::ROOT,
            tree,
            transforms,
            layout,
            shapes,
            texts,
            media,
            videos,
            scripts,
            shaders,
            filters,
            models,
            scene3d,
            input,
            flights,
            &mut null_renderer,
            factory,
            &mut effect_stack,
            &mut clip_stack,
            &mut stats,
            None,
        );
        self.draw_top_layer_overlays(
            tree,
            transforms,
            layout,
            shapes,
            texts,
            media,
            videos,
            scripts,
            shaders,
            filters,
            models,
            scene3d,
            input,
            flights,
            &mut null_renderer,
            factory,
            &mut effect_stack,
            &mut stats,
        );
        let resume_failed = effect_stack
            .first()
            .is_some_and(|c| c.borrowed && c.resume_failed);
        if effect_stack.last().is_some_and(|c| {
            c.kind
                == CaptureKind::BackdropRoot {
                    node: NodeIdx::ROOT,
                }
        }) && let Some(mut scene_capture) = effect_stack.pop()
        {
            scene_capture.finish_content();
        }
        unwind_effect_stack(&mut effect_stack);
        self.static_path_cache.end_draw_pass();
        if resume_failed {
            Err(BackdropRootDrawError::InterruptedMidFrame)
        } else {
            Ok(stats)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_top_layer_overlays(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &mut LayoutTable,
        shapes: &mut ShapeTable,
        texts: &mut TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        scripts: &mut ScriptTable,
        shaders: &mut ShaderTable,
        filters: &mut FilterTable,
        models: &mut Model3dTable,
        scene3d: &mut Scene3dTable,
        input: &InputTable,
        flights: &FlightTable,
        root_renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
        effect_stack: &mut Vec<ActiveOffscreenCapture>,
        stats: &mut DrawStats,
    ) {
        if self.top_layer_overlays.is_empty() {
            return;
        }
        let overlays = self.top_layer_overlays.clone();
        for ov_node in overlays {
            if !tree.is_idx_alive(ov_node) || transforms.render_opacity(ov_node) <= 0.0 {
                continue;
            }
            let mut ops = Vec::new();
            collect_lifted_node_ops(
                tree,
                transforms,
                layout,
                flights,
                shaders,
                filters,
                &self.ctxs,
                &self.owner_to_clips,
                &self.clips,
                ov_node,
                &mut ops,
            );
            let mut ov_clips = Vec::new();
            self.execute_ops(
                &ops,
                tree,
                transforms,
                layout,
                shapes,
                texts,
                media,
                videos,
                scripts,
                shaders,
                filters,
                models,
                scene3d,
                input,
                flights,
                root_renderer,
                factory,
                effect_stack,
                &mut ov_clips,
                stats,
            );
            let active_r = active_renderer(effect_stack, root_renderer);
            for _ in 0..ov_clips.len() {
                active_r.restore();
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_ops(
        &mut self,
        ops: &[DrawOp],
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &mut LayoutTable,
        shapes: &mut ShapeTable,
        texts: &mut TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        scripts: &mut ScriptTable,
        shaders: &mut ShaderTable,
        filters: &mut FilterTable,
        models: &mut Model3dTable,
        scene3d: &mut Scene3dTable,
        input: &InputTable,
        flights: &FlightTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
        effect_stack: &mut Vec<ActiveOffscreenCapture>,
        clip_stack: &mut Vec<ActiveClip>,
        stats: &mut DrawStats,
    ) {
        let mut op_idx = 0usize;
        while op_idx < ops.len() {
            if effect_stack.first().is_some_and(|c| c.borrowed && c.resume_failed) {
                break;
            }
            let Some(&op) = ops.get(op_idx) else {
                break;
            };
            if let DrawOp::PushFilter { node, filter_id } = op
                && let Some(pop_idx) = find_matching_pop_filter(ops, op_idx, node, filter_id)
                && let Some(inner_ops) = ops.get(op_idx.saturating_add(1)..pop_idx)
            {
                match try_resolve_static_leaf_image_filter(
                    self.pixel_ratio,
                    node,
                    filter_id,
                    inner_ops,
                    tree,
                    transforms,
                    layout,
                    shapes,
                    media,
                    shaders,
                    filters,
                    input,
                    flights,
                    effect_stack,
                    Some(&mut self.output_pool),
                    factory,
                ) {
                    StaticLeafImageCacheOutcome::Hit(hit) => {
                        composite_cached_static_image_filter(
                            &hit,
                            effect_stack,
                            renderer,
                            factory,
                            &mut self.static_path_cache,
                            stats,
                        );
                        op_idx = pop_idx.saturating_add(1);
                        continue;
                    }
                    StaticLeafImageCacheOutcome::MissEligible(plan) => {
                        if self.capture_and_cache_static_leaf_image_filter(
                            filter_id,
                            &plan,
                            filters,
                            effect_stack,
                            renderer,
                            factory,
                            stats,
                        ) {
                            op_idx = pop_idx.saturating_add(1);
                            continue;
                        }
                    }
                    StaticLeafImageCacheOutcome::Ineligible { invalidate } => {
                        match try_resolve_static_leaf_box_filter(
                            self.pixel_ratio,
                            node,
                            filter_id,
                            inner_ops,
                            tree,
                            transforms,
                            layout,
                            shapes,
                            shaders,
                            filters,
                            input,
                            flights,
                            effect_stack,
                            Some(&mut self.output_pool),
                            factory,
                        ) {
                            StaticLeafBoxCacheOutcome::Hit(hit) => {
                                composite_cached_static_image_filter(
                                    &hit,
                                    effect_stack,
                                    renderer,
                                    factory,
                                    &mut self.static_path_cache,
                                    stats,
                                );
                                op_idx = pop_idx.saturating_add(1);
                                continue;
                            }
                            StaticLeafBoxCacheOutcome::MissEligible(plan) => {
                                if self.capture_and_cache_static_leaf_box_filter(
                                    filter_id,
                                    &plan,
                                    layout,
                                    filters,
                                    effect_stack,
                                    renderer,
                                    factory,
                                    stats,
                                ) {
                                    op_idx = pop_idx.saturating_add(1);
                                    continue;
                                }
                            }
                            StaticLeafBoxCacheOutcome::Ineligible {
                                invalidate: box_invalidate,
                            } => {
                                if invalidate && box_invalidate {
                                    filters.invalidate_static_image_cache(filter_id);
                                }
                            }
                        }
                    }
                }
            }
            // Coalesce consecutive non-overlapping sibling `backdrop-filter` contexts
            // into one mid-canvas Backdrop Root split (`UNIV-5890`).
            if let DrawOp::ChildCtx(cid) = op
                && let Some(batch) = collect_coalesced_backdrop_batch(
                    &self.ctxs,
                    cid,
                    ops.get(op_idx + 1..).unwrap_or(&[]),
                    tree,
                    transforms,
                    layout,
                    shapes,
                    texts,
                    media,
                    videos,
                    shaders,
                    filters,
                    input,
                    flights,
                    factory,
                    effect_stack,
                    stats,
                )
            {
                self.run_backdrop_split_batch(
                    &batch,
                    transforms,
                    layout,
                    shapes,
                    filters,
                    flights,
                    factory,
                    effect_stack,
                    clip_stack,
                    stats,
                );
            }
            self.execute_op(
                op,
                tree,
                transforms,
                layout,
                shapes,
                texts,
                media,
                videos,
                scripts,
                shaders,
                filters,
                models,
                scene3d,
                input,
                flights,
                renderer,
                factory,
                effect_stack,
                clip_stack,
                stats,
                false,
                None,
            );
            op_idx = op_idx.saturating_add(1);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_backdrop_split_batch(
        &mut self,
        batch: &[(NodeIdx, BoxId, FilterId)],
        transforms: &TransformTable,
        layout: &LayoutTable,
        shapes: &ShapeTable,
        filters: &mut FilterTable,
        flights: &FlightTable,
        factory: &mut dyn Factory,
        effect_stack: &mut [ActiveOffscreenCapture],
        clip_stack: &[ActiveClip],
        stats: &mut DrawStats,
    ) {
        if batch.is_empty() || stats.backdrop_splits >= MAX_BACKDROP_SPLITS_PER_FRAME {
            return;
        }
        let first_owner = batch[0].0;
        let Some(top_idx) = effect_stack.iter().rposition(|c| c.canvas.is_some()) else {
            return;
        };
        let Some(root_idx) = find_backdrop_root_index(effect_stack, first_owner) else {
            return;
        };
        if effect_stack[root_idx].finished
            || effect_stack[root_idx].resume_failed
            || effect_stack[top_idx].finished
            || effect_stack[top_idx].resume_failed
        {
            return;
        }
        if effective_backdrop_depth(effect_stack, first_owner) >= MAX_BACKDROP_NESTING_DEPTH {
            return;
        }
        let Some(root_canvas) = effect_stack[root_idx].canvas.clone() else {
            return;
        };
        let Some(root_host) = effect_stack[root_idx].host.clone() else {
            return;
        };
        if !root_host.borrow().supports_interleaved_ore() {
            return;
        }
        let (cap_w, cap_h) = {
            let c = root_canvas.borrow();
            (c.width(), c.height())
        };
        if cap_w == 0 || cap_h == 0 {
            return;
        }
        let (act_w, act_h) = effect_stack
            .get(root_idx)
            .and_then(|c| c.bucket_clip_px)
            .map_or((cap_w, cap_h), |(aw, ah)| (aw.min(cap_w), ah.min(cap_h)));
        let root_xform = effect_stack[root_idx].capture_xform;
        let root_scale =
            (effect_stack[root_idx].capture_scale_x + effect_stack[root_idx].capture_scale_y) * 0.5;
        let is_vulkan = factory.gpu_canvas_shader_profile()
            == nux_render_api::GpuCanvasShaderProfile::TrustedVulkanSpirV;
        let min_decimation_k = if is_vulkan { 2 } else { 0 };

        let mut jobs: Vec<(NodeIdx, FilterId, [f32; 4], [f32; 4], u32, u32, Option<f32>)> =
            Vec::with_capacity(batch.len());
        for &(bnode, bbox_id, bfid) in batch {
            let Some(entry) = filters.entry(bfid) else {
                continue;
            };
            let flight_bb = flights.render_override(bnode).and_then(|o| o.backdrop_blur);
            let blur_pt = crate::filter::clamp_blur_pt(flight_bb.unwrap_or(entry.backdrop_blur));
            if let Some((px_rect, roi_uv, out_w, out_h)) = compute_backdrop_capture_roi(
                transforms,
                layout,
                bnode,
                bbox_id,
                blur_pt,
                min_decimation_k,
                root_xform,
                act_w,
                act_h,
                cap_w,
                cap_h,
                root_scale,
            ) {
                jobs.push((bnode, bfid, px_rect, roi_uv, out_w, out_h, flight_bb));
            }
        }
        if jobs.is_empty() {
            return;
        }

        let same_target = root_idx == top_idx;
        if same_target {
            let clip_base = effect_stack[top_idx].clip_base_len;
            if let Some(r) = effect_stack[top_idx].renderer.as_deref_mut() {
                for _ in clip_base..clip_stack.len() {
                    r.restore();
                }
            }
            drop(effect_stack[top_idx].renderer.take());
            effect_stack[top_idx].finished = true;
            root_host.borrow_mut().end_canvas_content(&root_canvas);
        }

        let mut produced: Vec<(NodeIdx, CoalescedBackdrop)> = Vec::with_capacity(jobs.len());
        for (bnode, bfid, px_rect, roi_uv, out_w, out_h, flight_bb) in jobs {
            if let Some(blur_out) = filters.execute_backdrop_filter_with_pool(
                bfid,
                &root_canvas,
                out_w,
                out_h,
                roi_uv,
                root_scale,
                min_decimation_k,
                flight_bb,
                Some(&mut self.output_pool),
                factory,
            ) {
                produced.push((
                    bnode,
                    CoalescedBackdrop {
                        canvas: blur_out.canvas,
                        active_dims: (blur_out.active_width, blur_out.active_height),
                        capture_px_rect: px_rect,
                        source_capture_xform: root_xform,
                    },
                ));
            }
        }

        let flush_host = effect_stack[top_idx].host.clone().unwrap_or(root_host);
        if !produced.is_empty() {
            flush_host.borrow_mut().flush_interleaved_ore();
        }
        stats.backdrop_splits = stats.backdrop_splits.saturating_add(1);

        if same_target {
            let clip_base = effect_stack[top_idx].clip_base_len;
            let cap_xform = effect_stack[top_idx].capture_xform;
            let bucket_clip_px = effect_stack
                .get(top_idx)
                .and_then(|entry| entry.bucket_clip_px);
            if let Some(mut resumed) = flush_host
                .borrow_mut()
                .resume_canvas_content(root_canvas.clone())
            {
                if let Some((clip_w, clip_h)) = bucket_clip_px
                    && let Some(clip_rp) = self.static_path_cache.get_or_build_origin_rect(
                        factory,
                        clip_w as f32,
                        clip_h as f32,
                    )
                {
                    resumed.clip_path(clip_rp);
                }
                resumed.transform(RenderMat2D(*cap_xform.values()));
                for clip in clip_stack.get(clip_base..).unwrap_or(&[]) {
                    match *clip {
                        ActiveClip::Box { node, box_id } => {
                            self.apply_clip_box(
                                node,
                                box_id,
                                transforms,
                                layout,
                                &mut *resumed,
                                factory,
                            );
                        }
                        ActiveClip::Shape {
                            source_node,
                            source_shape_id,
                        } => {
                            self.apply_shape_clip(
                                source_node,
                                source_shape_id,
                                transforms,
                                shapes,
                                &mut *resumed,
                            );
                        }
                    }
                }
                effect_stack[top_idx].renderer = Some(resumed);
                effect_stack[top_idx].finished = false;
            } else {
                effect_stack[top_idx].resume_failed = true;
                if let Some(root) = effect_stack.first_mut()
                    && root.borrowed
                {
                    root.resume_failed = true;
                }
                return;
            }
        }

        for (bnode, entry) in produced {
            effect_stack[top_idx]
                .coalesced_backdrops
                .insert(bnode, entry);
        }
    }

    /// Analyzes the root paint-order stream before allocating full-viewport
    /// `SceneTex` to determine whether every active visible `backdrop-filter:`
    /// element can sample directly from an already-rendered retained ORE texture
    /// (`<shader>`, `<shader-effect>`, `<scene3d>`, `<model3d>`) with provable
    /// pixel equivalence.
    ///
    /// Returns `None` (falling back seamlessly to standard `SceneTex` promotion)
    /// whenever ANY strict correctness invariant cannot be guaranteed.
    #[allow(clippy::too_many_arguments)]
    fn plan_direct_ore_backdrop(
        &mut self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        shapes: &ShapeTable,
        texts: &TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        models: &Model3dTable,
        scene3d: &mut Scene3dTable,
        input: &InputTable,
        flights: &FlightTable,
        host: &DeferredCanvasHostHandle,
        renderer: &dyn Renderer,
        factory: &mut dyn Factory,
        vw: f32,
        vh: f32,
    ) -> Option<DirectOreBackdropState> {
        if filters.reduce_transparency() {
            return None;
        }
        // Require a host that explicitly reports Screen recording state
        // (`Some(false)`) and a renderer that explicitly tracks clip, opacity,
        // and transform state with no inherited clip and full opacity.
        if host.borrow().is_recording_canvas_content() != Some(false) {
            return None;
        }
        if renderer.has_active_clip() != Some(false) {
            return None;
        }
        let mod_opacity = renderer.current_modulated_opacity()?;
        if !mod_opacity.is_finite() || mod_opacity < 1.0 - (0.5 / 255.0) {
            return None;
        }
        let dest_xform = renderer.current_transform()?;
        let max_dim = host.borrow().max_canvas_dim().max(1);
        let dpi = self.pixel_ratio.max(1.0);
        let mut req_w = (vw * dpi).ceil();
        let mut req_h = (vh * dpi).ceil();
        let longest = req_w.max(req_h);
        if longest > max_dim as f32 {
            let fit = max_dim as f32 / longest;
            req_w = (req_w * fit).floor();
            req_h = (req_h * fit).floor();
        }
        let scene_w = req_w.max(1.0).min(max_dim as f32) as u32;
        let scene_h = req_h.max(1.0).min(max_dim as f32) as u32;
        let scene_sx = scene_w as f32 / vw;
        let scene_sy = scene_h as f32 / vh;
        if !scene_sx.is_finite() || !scene_sy.is_finite() || scene_sx <= 0.0 || scene_sy <= 0.0 {
            return None;
        }
        // Destination pixel grid must match `SceneTex`'s scale up to an integer
        // pixel translation (no rotation/skew, no scale mismatch, no half-pixel
        // centering offset such as `centered_contain_transform` on odd dimensions).
        let dm = dest_xform.0;
        if !dm.iter().all(|v| v.is_finite())
            || dm[1].abs() > 1e-5
            || dm[2].abs() > 1e-5
            || dm[0] <= 1e-5
            || dm[3] <= 1e-5
            || (dm[0] * vw - scene_w as f32).abs() > 1e-2
            || (dm[3] * vh - scene_h as f32).abs() > 1e-2
            || (dm[4] - dm[4].round()).abs() > 1e-2
            || (dm[5] - dm[5].round()).abs() > 1e-2
        {
            return None;
        }
        let scene_xform = Mat2D::from_scale(scene_sx, scene_sy);
        let scene_scale = (scene_sx + scene_sy) * 0.5;
        let min_decimation_k = if factory.gpu_canvas_shader_profile()
            == nux_render_api::GpuCanvasShaderProfile::TrustedVulkanSpirV
        {
            2
        } else {
            0
        };

        let (planned_candidates, planned_jobs) = {
            let mut planner = DirectOreBackdropPlanner {
                ctxs: &self.ctxs,
                tree,
                transforms,
                layout,
                shapes,
                texts,
                media,
                videos,
                shaders,
                filters,
                models,
                scene3d,
                input,
                flights,
                dpi,
                max_dim,
                scene_w,
                scene_h,
                scene_sx,
                scene_sy,
                scene_xform,
                scene_scale,
                min_decimation_k,
                active_clips: Vec::new(),
                painted_draws: Vec::new(),
                candidates: Vec::new(),
                jobs: Vec::new(),
                seen_shaders: Vec::new(),
                seen_scene3ds: Vec::new(),
                seen_models: Vec::new(),
                isolation_stack: Vec::new(),
            };
            if !planner.walk_ctx(StackingCtxId::ROOT, 0) {
                return None;
            }
            if planner.jobs.is_empty() {
                return None;
            }
            (planner.candidates, planner.jobs)
        };

        // Compact only referenced producers into the runtime state, pre-reserving
        // any required `ShaderEffect` captures and pre-rendering opaque `Scene3d`
        // producers that rely on occluding earlier overlapping paint before
        // committing to elide `SceneTex`.
        let mut used_map: Vec<Option<usize>> = vec![None; planned_candidates.len()];
        let mut producers: Vec<DirectOreProducerSpec> = Vec::new();
        let mut opaque_scene3d_prechecks: Vec<(usize, Scene3dId, f32, f32)> = Vec::new();
        let mut remapped_jobs: NodeMap<DirectOreBackdropJob> = NodeMap::new();
        for (node, mut job) in planned_jobs {
            let new_idx = if let Some(existing) = used_map.get(job.producer_idx).copied().flatten()
            {
                existing
            } else {
                let cand = planned_candidates.get(job.producer_idx)?;
                let reserved_capture = if let Some((tw, th)) = cand.capture_target_px {
                    let acquired = if let Some(bucket_cap) = cand.capture_bucket_cap {
                        self.target_pool
                            .acquire_bucketed_with_cap(
                                &mut *host.borrow_mut(),
                                tw,
                                th,
                                max_dim,
                                bucket_cap,
                            )
                            .map(|(c, bw, bh)| (c, (bw > tw || bh > th).then_some((tw, th))))
                    } else {
                        self.target_pool
                            .acquire(&mut *host.borrow_mut(), tw, th)
                            .map(|c| (c, None))
                    };
                    let Some((canvas, clip_px)) = acquired else {
                        for spec in &producers {
                            if let Some((_, _, h, _)) = spec.reserved_capture.as_ref() {
                                self.target_pool.release_unused(h);
                            }
                        }
                        return None;
                    };
                    Some((tw, th, canvas, clip_px))
                } else {
                    None
                };
                let idx = producers.len();
                if cand.needs_opaque_precheck
                    && let Some((scene3d_id, w, h)) = cand.scene3d_dims
                {
                    opaque_scene3d_prechecks.push((idx, scene3d_id, w, h));
                }
                producers.push(DirectOreProducerSpec {
                    key: cand.key,
                    reserved_capture,
                    rendered: None,
                    pre_rendered: false,
                    use_scene_px_origin: false,
                });
                if let Some(slot) = used_map.get_mut(job.producer_idx) {
                    *slot = Some(idx);
                }
                idx
            };
            job.producer_idx = new_idx;
            remapped_jobs.insert(node, job);
        }

        // Pre-render opaque `Scene3d` producers that cover earlier overlapping paint
        // so any runtime budget failure (aggregate GPU or submitted-index cap) aborts
        // elision cleanly and falls back to `SceneTex` to blur the visible background.
        if !opaque_scene3d_prechecks.is_empty() {
            scene3d.flush_ore_before_draw = false;
            let mut any_prerendered = false;
            for (prod_idx, scene3d_id, w, h) in opaque_scene3d_prechecks {
                if let Some(output) = scene3d.render_scene3d_to_canvas(
                    scene3d_id, w, h, models, shaders, videos, factory,
                ) {
                    if let Some(spec) = producers.get_mut(prod_idx) {
                        spec.rendered = Some(output);
                        spec.pre_rendered = true;
                        any_prerendered = true;
                    }
                } else {
                    for spec in &producers {
                        if let Some((_, _, h, _)) = spec.reserved_capture.as_ref() {
                            self.target_pool.release_unused(h);
                        }
                    }
                    if any_prerendered && host.borrow().supports_interleaved_ore() {
                        host.borrow_mut().flush_interleaved_ore();
                    }
                    return None;
                }
            }
        }

        Some(DirectOreBackdropState {
            scene_xform,
            scene_scale,
            min_decimation_k,
            producers,
            jobs: remapped_jobs,
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_ctx(
        &mut self,
        ctx_id: StackingCtxId,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &mut LayoutTable,
        shapes: &mut ShapeTable,
        texts: &mut TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        scripts: &mut ScriptTable,
        shaders: &mut ShaderTable,
        filters: &mut FilterTable,
        models: &mut Model3dTable,
        scene3d: &mut Scene3dTable,
        input: &InputTable,
        flights: &FlightTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
        effect_stack: &mut Vec<ActiveOffscreenCapture>,
        clip_stack: &mut Vec<ActiveClip>,
        stats: &mut DrawStats,
        mut direct_backdrop: Option<&mut DirectOreBackdropState>,
    ) {
        let len = self
            .ctxs
            .get(ctx_id.as_usize())
            .filter(|c| c.alive)
            .map_or(0, |c| c.items.len());
        let occluded_before = if self.allow_occlusion_culling
            && len >= 2
            && !effect_stack
                .iter()
                .any(|c| c.canvas.is_some() || c.world_opacity < 1.0 - (0.5 / 255.0))
        {
            if let Some(cached) = self
                .precomputed_occluders
                .get(ctx_id.as_usize())
                .copied()
                .flatten()
            {
                cached
            } else {
                find_ctx_full_viewport_occluder(
                    &self.ctxs,
                    ctx_id,
                    tree,
                    transforms,
                    layout,
                    shapes,
                    flights,
                )
            }
        } else {
            0
        };
        let mut root_bracket_depth = 0usize;
        let mut i = 0usize;
        while i < len {
            if effect_stack.first().is_some_and(|c| c.borrowed && c.resume_failed) {
                break;
            }
            let Some(op) = self
                .ctxs
                .get(ctx_id.as_usize())
                .and_then(|c| c.items.get(i).copied())
            else {
                break;
            };
            if let DrawOp::PushFilter { node, filter_id } = op
                && let Some((pop_idx, outcome)) = self.ctxs.get(ctx_id.as_usize()).and_then(|c| {
                    let pop_idx = find_matching_pop_filter(&c.items, i, node, filter_id)?;
                    let inner_ops = c.items.get(i.saturating_add(1)..pop_idx)?;
                    let outcome = try_resolve_static_leaf_image_filter(
                        self.pixel_ratio,
                        node,
                        filter_id,
                        inner_ops,
                        tree,
                        transforms,
                        layout,
                        shapes,
                        media,
                        shaders,
                        filters,
                        input,
                        flights,
                        effect_stack,
                        Some(&mut self.output_pool),
                        factory,
                    );
                    Some((pop_idx, outcome))
                })
            {
                match outcome {
                    StaticLeafImageCacheOutcome::Hit(hit) => {
                        composite_cached_static_image_filter(
                            &hit,
                            effect_stack,
                            renderer,
                            factory,
                            &mut self.static_path_cache,
                            stats,
                        );
                        i = pop_idx.saturating_add(1);
                        continue;
                    }
                    StaticLeafImageCacheOutcome::MissEligible(plan) => {
                        if self.capture_and_cache_static_leaf_image_filter(
                            filter_id,
                            &plan,
                            filters,
                            effect_stack,
                            renderer,
                            factory,
                            stats,
                        ) {
                            i = pop_idx.saturating_add(1);
                            continue;
                        }
                    }
                    StaticLeafImageCacheOutcome::Ineligible { invalidate } => {
                        let box_outcome = self.ctxs.get(ctx_id.as_usize()).and_then(|c| {
                            let inner_ops = c.items.get(i.saturating_add(1)..pop_idx)?;
                            Some(try_resolve_static_leaf_box_filter(
                                self.pixel_ratio,
                                node,
                                filter_id,
                                inner_ops,
                                tree,
                                transforms,
                                layout,
                                shapes,
                                shaders,
                                filters,
                                input,
                                flights,
                                effect_stack,
                                Some(&mut self.output_pool),
                                factory,
                            ))
                        });
                        match box_outcome {
                            Some(StaticLeafBoxCacheOutcome::Hit(hit)) => {
                                composite_cached_static_image_filter(
                                    &hit,
                                    effect_stack,
                                    renderer,
                                    factory,
                                    &mut self.static_path_cache,
                                    stats,
                                );
                                i = pop_idx.saturating_add(1);
                                continue;
                            }
                            Some(StaticLeafBoxCacheOutcome::MissEligible(plan)) => {
                                if self.capture_and_cache_static_leaf_box_filter(
                                    filter_id,
                                    &plan,
                                    layout,
                                    filters,
                                    effect_stack,
                                    renderer,
                                    factory,
                                    stats,
                                ) {
                                    i = pop_idx.saturating_add(1);
                                    continue;
                                }
                            }
                            Some(StaticLeafBoxCacheOutcome::Ineligible {
                                invalidate: box_invalidate,
                            }) => {
                                if invalidate && box_invalidate {
                                    filters.invalidate_static_image_cache(filter_id);
                                }
                            }
                            None => {
                                if invalidate {
                                    filters.invalidate_static_image_cache(filter_id);
                                }
                            }
                        }
                    }
                }
            }
            if i < occluded_before {
                match op {
                    DrawOp::PushClipBox { .. } | DrawOp::PushShapeClip { .. }
                        if root_bracket_depth == 0 =>
                    {
                        if let Some(pop_idx) = self
                            .ctxs
                            .get(ctx_id.as_usize())
                            .and_then(|c| {
                                find_occludable_clip_span_end(
                                    &self.ctxs,
                                    &c.items,
                                    i,
                                    occluded_before,
                                    shaders,
                                )
                            })
                        {
                            i = pop_idx.saturating_add(1);
                            continue;
                        }
                        root_bracket_depth = root_bracket_depth.saturating_add(1);
                    }
                    DrawOp::PushClipBox { .. }
                    | DrawOp::PushShapeClip { .. }
                    | DrawOp::PushIsolation { .. }
                    | DrawOp::PushFilter { .. }
                    | DrawOp::PushShaderEffect { .. }
                    | DrawOp::PushBackdropRoot { .. } => {
                        root_bracket_depth = root_bracket_depth.saturating_add(1);
                    }
                    DrawOp::PopClip
                    | DrawOp::PopIsolation { .. }
                    | DrawOp::PopFilter { .. }
                    | DrawOp::PopShaderEffect { .. }
                    | DrawOp::PopBackdropRoot { .. } => {
                        root_bracket_depth = root_bracket_depth.saturating_sub(1);
                    }
                    _ if root_bracket_depth == 0
                        && op_safe_to_occlude(&self.ctxs, op, shaders) =>
                    {
                        i = i.saturating_add(1);
                        continue;
                    }
                    _ => {}
                }
            }
            // Coalesce consecutive non-overlapping sibling `backdrop-filter` contexts
            // into one mid-canvas Backdrop Root split (`UNIV-5890`).
            if direct_backdrop.is_none()
                && let DrawOp::ChildCtx(cid) = op
                && let Some(batch) = self
                    .ctxs
                    .get(ctx_id.as_usize())
                    .and_then(|c| c.items.get(i + 1..))
                    .and_then(|rest| {
                        collect_coalesced_backdrop_batch(
                            &self.ctxs,
                            cid,
                            rest,
                            tree,
                            transforms,
                            layout,
                            shapes,
                            texts,
                            media,
                            videos,
                            shaders,
                            filters,
                            input,
                            flights,
                            factory,
                            effect_stack,
                            stats,
                        )
                    })
            {
                self.run_backdrop_split_batch(
                    &batch,
                    transforms,
                    layout,
                    shapes,
                    filters,
                    flights,
                    factory,
                    effect_stack,
                    clip_stack,
                    stats,
                );
            }
            self.execute_op(
                op,
                tree,
                transforms,
                layout,
                shapes,
                texts,
                media,
                videos,
                scripts,
                shaders,
                filters,
                models,
                scene3d,
                input,
                flights,
                renderer,
                factory,
                effect_stack,
                clip_stack,
                stats,
                false,
                direct_backdrop.as_deref_mut(),
            );
            i = i.saturating_add(1);
        }
    }

    /// Captures a pure static leaf `<image filter="...">` directly in exact
    /// owner-local coordinates (`S(sx, sy) * T(-min_x, -min_y)`) without
    /// round-tripping through `inv(owner_world) * owner_world`, runs its ORE
    /// filter pass, stores the result in [`FilterTable`], and composites onto
    /// the active target.
    ///
    /// Rendering directly in owner-local coordinates eliminates `f32` matrix
    /// inversion cancellation residuals (`~1e-7` off-diagonals on rotated
    /// boxes) that otherwise flip Rive's Manhattan AA corner outset sign
    /// (`sign(MUL(outset * norm, inverse(M)))`) on rounded clip corners.
    /// Returns `false` if an offscreen canvas could not be acquired, letting
    /// the caller fall back to the standard `PushFilter` -> `PopFilter` path.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn capture_and_cache_static_leaf_image_filter(
        &mut self,
        filter_id: FilterId,
        plan: &StaticLeafImageMissPlan,
        filters: &mut FilterTable,
        effect_stack: &mut [ActiveOffscreenCapture],
        root_renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
        stats: &mut DrawStats,
    ) -> bool {
        let max_dim = plan.host.borrow().max_canvas_dim().max(1);
        let filter_retained = filters.estimate_element_retained_bytes(
            filter_id,
            plan.geom.exact_w,
            plan.geom.exact_h,
            plan.geom.sx,
            plan.geom.sy,
            plan.flight_blur,
        );
        let max_bucket_bytes =
            nux_render_api::MAX_SHADER_AGGREGATE_TARGET_BYTES.saturating_sub(filter_retained);
        let Some((canvas, target_w, target_h)) = self.target_pool.acquire_for_isolation_with_cap(
            &mut *plan.host.borrow_mut(),
            plan.geom.exact_w,
            plan.geom.exact_h,
            max_dim,
            max_bucket_bytes,
        ) else {
            return false;
        };
        let Some(mut cap_renderer) = plan
            .host
            .borrow_mut()
            .begin_canvas_content(canvas.clone(), 0x0000_0000)
        else {
            self.target_pool.release_unused(&canvas);
            return false;
        };
        let bucket_clip_px = (target_w > plan.geom.exact_w || target_h > plan.geom.exact_h)
            .then_some((plan.geom.exact_w, plan.geom.exact_h));
        if let Some((clip_w, clip_h)) = bucket_clip_px
            && let Some(clip_rp) = self.static_path_cache.get_or_build_origin_rect(
                factory,
                clip_w as f32,
                clip_h as f32,
            )
        {
            cap_renderer.clip_path(clip_rp);
        }
        #[allow(clippy::arithmetic_side_effects)]
        let base_local_xform = Mat2D::from_scale(plan.geom.sx, plan.geom.sy)
            * Mat2D::from_translate(-plan.geom.min_x, -plan.geom.min_y);
        cap_renderer.transform(RenderMat2D(*base_local_xform.values()));

        let mut clip_depth = 0usize;
        for clip in plan.clips.iter().flatten() {
            cap_renderer.save();
            clip_depth = clip_depth.saturating_add(1);
            if let Some(clip_rp) = self.static_path_cache.get_or_build_overflow_clip(
                factory,
                clip.clip_box,
                clip.inner,
                clip.axes,
            ) {
                let is_identity = clip.rel_xform.values() == &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
                if !is_identity {
                    cap_renderer.transform(RenderMat2D(*clip.rel_xform.values()));
                }
                cap_renderer.clip_path(clip_rp);
                if !is_identity {
                    cap_renderer.transform(RenderMat2D(*clip.inv_rel_xform.values()));
                }
            }
        }
        draw_image_at(
            cap_renderer.as_mut(),
            plan.img_local_xform,
            plan.asset.as_ref(),
            plan.sampler,
            plan.blend_mode,
            plan.img_capture_opacity,
        );
        for _ in 0..clip_depth {
            cap_renderer.restore();
        }
        // Drop the scoped content renderer BEFORE ending the content bracket.
        drop(cap_renderer);
        plan.host.borrow_mut().end_canvas_content(&canvas);

        let outer_capture_host = top_active_capture(effect_stack).and_then(|c| c.host.clone());
        let commit_token = plan.host.borrow().deferred_frame_commit_token();
        let renderer = active_renderer(effect_stack, root_renderer);
        if let Some(filtered) = filters.execute_element_filter_for_static_cache(
            filter_id,
            &canvas,
            bucket_clip_px,
            plan.geom.sx,
            plan.geom.sy,
            plan.flight_blur,
            Some(&mut self.output_pool),
            factory,
        ) {
            filters.store_static_image_filter(
                filter_id,
                plan.key.clone(),
                filtered.active_width,
                filtered.active_height,
                commit_token,
                Some(&mut self.output_pool),
            );
            if let Some(outer_host) = outer_capture_host {
                // Flush the ORE filter segment before compositing into the
                // enclosing offscreen canvas so deferred replay executes the
                // filter pass before the outer canvas samples its output.
                outer_host.borrow_mut().flush_interleaved_ore();
            }
            let img = plan
                .host
                .borrow_mut()
                .content_canvas_image(&filtered.canvas)
                .unwrap_or_else(|| filtered.canvas.borrow().render_image());
            draw_subrect_image_with_clip_cache(
                factory,
                renderer,
                img.as_ref(),
                filtered.active_width,
                filtered.active_height,
                plan.geom.w,
                plan.geom.h,
                plan.geom.world,
                plan.composite_opacity,
                Some(&mut self.static_path_cache),
            );
            stats.images_drawn = stats.images_drawn.saturating_add(1);
            stats.filters_applied = stats.filters_applied.saturating_add(1);
        } else {
            // Graceful degradation when ORE execution fails: composite the
            // captured source unfiltered so UI stays visible.
            let img = plan
                .host
                .borrow_mut()
                .content_canvas_image(&canvas)
                .unwrap_or_else(|| canvas.borrow().render_image());
            let (aw, ah) =
                bucket_clip_px.unwrap_or_else(|| (img.width().max(1), img.height().max(1)));
            draw_subrect_image_with_clip_cache(
                factory,
                renderer,
                img.as_ref(),
                aw,
                ah,
                plan.geom.w,
                plan.geom.h,
                plan.geom.world,
                plan.composite_opacity,
                Some(&mut self.static_path_cache),
            );
            stats.images_drawn = stats.images_drawn.saturating_add(1);
        }
        true
    }

    /// Captures a pure static leaf `<box filter="...">` directly in owner-local
    /// coordinates (`S(sx, sy) * T(-min_x, -min_y)`), runs its ORE filter pass,
    /// caches the result in [`FilterTable`], and composites onto the active target.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn capture_and_cache_static_leaf_box_filter(
        &mut self,
        filter_id: FilterId,
        plan: &StaticLeafBoxMissPlan,
        layout: &mut LayoutTable,
        filters: &mut FilterTable,
        effect_stack: &mut [ActiveOffscreenCapture],
        root_renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
        stats: &mut DrawStats,
    ) -> bool {
        let max_dim = plan.host.borrow().max_canvas_dim().max(1);
        let filter_retained = filters.estimate_element_retained_bytes(
            filter_id,
            plan.geom.exact_w,
            plan.geom.exact_h,
            plan.geom.sx,
            plan.geom.sy,
            plan.flight_blur,
        );
        let max_bucket_bytes =
            nux_render_api::MAX_SHADER_AGGREGATE_TARGET_BYTES.saturating_sub(filter_retained);
        let Some((canvas, target_w, target_h)) = self.target_pool.acquire_for_isolation_with_cap(
            &mut *plan.host.borrow_mut(),
            plan.geom.exact_w,
            plan.geom.exact_h,
            max_dim,
            max_bucket_bytes,
        ) else {
            return false;
        };
        let Some(mut cap_renderer) = plan
            .host
            .borrow_mut()
            .begin_canvas_content(canvas.clone(), 0x0000_0000)
        else {
            self.target_pool.release_unused(&canvas);
            return false;
        };
        let bucket_clip_px = (target_w > plan.geom.exact_w || target_h > plan.geom.exact_h)
            .then_some((plan.geom.exact_w, plan.geom.exact_h));
        if let Some((clip_w, clip_h)) = bucket_clip_px
            && let Some(clip_rp) = self.static_path_cache.get_or_build_origin_rect(
                factory,
                clip_w as f32,
                clip_h as f32,
            )
        {
            cap_renderer.clip_path(clip_rp);
        }
        #[allow(clippy::arithmetic_side_effects)]
        let base_local_xform = Mat2D::from_scale(plan.geom.sx, plan.geom.sy)
            * Mat2D::from_translate(-plan.geom.min_x, -plan.geom.min_y);
        cap_renderer.transform(RenderMat2D(*base_local_xform.values()));

        layout.ensure_box_render_path(plan.box_id, factory);
        let border_box = Aabb::new(0.0, 0.0, plan.rect_w, plan.rect_h);
        let pad_box = layout.box_padding_box(plan.box_id);
        let inner = inner_radii(plan.radii, plan.border);
        let paint_handle = self
            .border_paint
            .get_or_insert_with(|| factory.make_render_paint());
        for layer in &plan.key.paints {
            let modulated = color_modulate_opacity(layer.color, plan.box_capture_opacity);
            if (modulated >> 24) == 0 {
                continue;
            }
            paint_handle.style(RenderPaintStyle::Fill);
            paint_handle.color(modulated);
            paint_handle.blend_mode(layer.blend_mode);
            if layer.is_border {
                let sides = layer.border_sides & 15;
                if let Some((ring_rp, clip_rp)) = self.static_path_cache.get_or_build_box_border(
                    factory,
                    border_box,
                    plan.radii,
                    pad_box,
                    inner,
                    sides,
                ) {
                    if let Some(clip_rp) = clip_rp {
                        cap_renderer.save();
                        cap_renderer.clip_path(clip_rp);
                        cap_renderer.draw_path(ring_rp, paint_handle.as_ref());
                        cap_renderer.restore();
                    } else {
                        cap_renderer.draw_path(ring_rp, paint_handle.as_ref());
                    }
                }
            } else if let Some(render_path) = layout.box_render_path(plan.box_id) {
                cap_renderer.draw_path(render_path, paint_handle.as_ref());
            }
        }
        drop(cap_renderer);
        plan.host.borrow_mut().end_canvas_content(&canvas);

        let outer_capture_host = top_active_capture(effect_stack).and_then(|c| c.host.clone());
        let commit_token = plan.host.borrow().deferred_frame_commit_token();
        let renderer = active_renderer(effect_stack, root_renderer);
        if let Some(filtered) = filters.execute_element_filter_for_static_cache(
            filter_id,
            &canvas,
            bucket_clip_px,
            plan.geom.sx,
            plan.geom.sy,
            plan.flight_blur,
            Some(&mut self.output_pool),
            factory,
        ) {
            filters.store_static_box_filter(
                filter_id,
                plan.key.clone(),
                filtered.active_width,
                filtered.active_height,
                commit_token,
                Some(&mut self.output_pool),
            );
            if let Some(outer_host) = outer_capture_host {
                outer_host.borrow_mut().flush_interleaved_ore();
            }
            let img = plan
                .host
                .borrow_mut()
                .content_canvas_image(&filtered.canvas)
                .unwrap_or_else(|| filtered.canvas.borrow().render_image());
            draw_subrect_image_with_clip_cache(
                factory,
                renderer,
                img.as_ref(),
                filtered.active_width,
                filtered.active_height,
                plan.geom.w,
                plan.geom.h,
                plan.geom.world,
                plan.composite_opacity,
                Some(&mut self.static_path_cache),
            );
            stats.images_drawn = stats.images_drawn.saturating_add(1);
            stats.filters_applied = stats.filters_applied.saturating_add(1);
        } else {
            let img = plan
                .host
                .borrow_mut()
                .content_canvas_image(&canvas)
                .unwrap_or_else(|| canvas.borrow().render_image());
            let (aw, ah) =
                bucket_clip_px.unwrap_or_else(|| (img.width().max(1), img.height().max(1)));
            draw_subrect_image_with_clip_cache(
                factory,
                renderer,
                img.as_ref(),
                aw,
                ah,
                plan.geom.w,
                plan.geom.h,
                plan.geom.world,
                plan.composite_opacity,
                Some(&mut self.static_path_cache),
            );
            stats.images_drawn = stats.images_drawn.saturating_add(1);
        }
        true
    }

    fn apply_clip_box(
        &mut self,
        node: NodeIdx,
        box_id: BoxId,
        transforms: &TransformTable,
        layout: &LayoutTable,
        renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
    ) {
        renderer.save();
        let world = transforms.world(node);
        let (clip_box, inner, axes) = compute_clip_box_geometry(layout, box_id);
        if let Some(clip_rp) = self
            .static_path_cache
            .get_or_build_overflow_clip(factory, clip_box, inner, axes)
        {
            renderer.transform(RenderMat2D(*world.values()));
            renderer.clip_path(clip_rp);
            let mut inv = Mat2D::default();
            if world.invert(&mut inv) {
                renderer.transform(RenderMat2D(*inv.values()));
            }
        }
    }

    fn apply_shape_clip(
        &self,
        source_node: NodeIdx,
        source_shape_id: ShapeId,
        transforms: &TransformTable,
        shapes: &ShapeTable,
        renderer: &mut dyn Renderer,
    ) {
        renderer.save();
        if let Some(shape) = shapes.shape(source_shape_id)
            && let Some(clip_rp) = shape.render_path.as_deref()
        {
            let world = transforms.world(source_node);
            renderer.transform(RenderMat2D(*world.values()));
            renderer.clip_path(clip_rp);
            let mut inv = Mat2D::default();
            if world.invert(&mut inv) {
                renderer.transform(RenderMat2D(*inv.values()));
            }
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn begin_offscreen_capture_with_canvas(
        host: DeferredCanvasHostHandle,
        canvas: RenderCanvasHandle,
        factory: &mut dyn Factory,
        static_path_cache: &mut StaticPathCache,
        w: f32,
        h: f32,
        world: Mat2D,
        exact_w: u32,
        exact_h: u32,
        bucket_clip_px: Option<(u32, u32)>,
    ) -> Option<OffscreenCaptureTarget> {
        let mut cap_renderer = host
            .borrow_mut()
            .begin_canvas_content(canvas.clone(), 0x0000_0000)?;
        if let Some((clip_w, clip_h)) = bucket_clip_px
            && let Some(clip_rp) =
                static_path_cache.get_or_build_origin_rect(factory, clip_w as f32, clip_h as f32)
        {
            cap_renderer.clip_path(clip_rp);
        }
        let sx = exact_w as f32 / w;
        let sy = exact_h as f32 / h;
        let inv_world = RenderMat2D(*world.values())
            .invert()
            .unwrap_or(RenderMat2D([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        let inv_mat = Mat2D::new(
            inv_world.0[0],
            inv_world.0[1],
            inv_world.0[2],
            inv_world.0[3],
            inv_world.0[4],
            inv_world.0[5],
        );
        #[allow(clippy::arithmetic_side_effects)]
        let capture_xform = Mat2D::from_scale(sx, sy) * inv_mat;
        cap_renderer.transform(RenderMat2D(*capture_xform.values()));
        Some((host, canvas, cap_renderer, capture_xform, sx, sy))
    }

    #[allow(clippy::too_many_arguments)]
    fn begin_offscreen_capture(
        &mut self,
        host: DeferredCanvasHostHandle,
        factory: &mut dyn Factory,
        w: f32,
        h: f32,
        world: Mat2D,
        target_w: u32,
        target_h: u32,
    ) -> Option<OffscreenCaptureTarget> {
        let canvas = self
            .target_pool
            .acquire(&mut *host.borrow_mut(), target_w, target_h)?;
        match Self::begin_offscreen_capture_with_canvas(
            host,
            canvas.clone(),
            factory,
            &mut self.static_path_cache,
            w,
            h,
            world,
            target_w,
            target_h,
            None,
        ) {
            Some(opened) => Some(opened),
            None => {
                self.target_pool.release_unused(&canvas);
                None
            }
        }
    }

    /// Acquires a 64px-bucketed pooled offscreen canvas for explicit device-pixel
    /// active dimensions `(exact_w, exact_h)` via
    /// [`OffscreenTargetPool::acquire_bucketed_with_cap`], clearing the entire
    /// backing canvas to transparent black and clipping capture draws strictly to
    /// `[0..exact_w, 0..exact_h]` whenever the pooled backing exceeds `(exact_w, exact_h)`.
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn begin_bucketed_offscreen_capture_px(
        &mut self,
        host: DeferredCanvasHostHandle,
        factory: &mut dyn Factory,
        w: f32,
        h: f32,
        world: Mat2D,
        exact_w: u32,
        exact_h: u32,
        max_dim: u32,
        max_bucket_bytes: u64,
    ) -> Option<(OffscreenCaptureTarget, Option<(u32, u32)>)> {
        let (canvas, target_w, target_h) = self.target_pool.acquire_bucketed_with_cap(
            &mut *host.borrow_mut(),
            exact_w,
            exact_h,
            max_dim,
            max_bucket_bytes,
        )?;
        let bucket_clip_px =
            (target_w > exact_w || target_h > exact_h).then_some((exact_w, exact_h));
        match Self::begin_offscreen_capture_with_canvas(
            host,
            canvas.clone(),
            factory,
            &mut self.static_path_cache,
            w,
            h,
            world,
            exact_w,
            exact_h,
            bucket_clip_px,
        ) {
            Some(opened) => Some((opened, bucket_clip_px)),
            None => {
                self.target_pool.release_unused(&canvas);
                None
            }
        }
    }

    /// Computes DPI-scaled, `max_canvas_dim()`-clamped active dimensions for
    /// logical `(w, h)` and opens a 64px-bucketed pooled capture via
    /// [`Self::begin_bucketed_offscreen_capture_px`].
    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn begin_bucketed_clamped_offscreen_capture(
        &mut self,
        host: DeferredCanvasHostHandle,
        factory: &mut dyn Factory,
        w: f32,
        h: f32,
        world: Mat2D,
        max_bucket_bytes: u64,
    ) -> Option<(OffscreenCaptureTarget, Option<(u32, u32)>)> {
        let max_dim = host.borrow().max_canvas_dim().max(1);
        let dpi = self.pixel_ratio.max(1.0);
        let mut req_w = (w * dpi).ceil();
        let mut req_h = (h * dpi).ceil();
        let longest = req_w.max(req_h);
        if longest > max_dim as f32 {
            let fit = max_dim as f32 / longest;
            req_w = (req_w * fit).floor();
            req_h = (req_h * fit).floor();
        }
        let exact_w = req_w.max(1.0).min(max_dim as f32) as u32;
        let exact_h = req_h.max(1.0).min(max_dim as f32) as u32;
        self.begin_bucketed_offscreen_capture_px(
            host,
            factory,
            w,
            h,
            world,
            exact_w,
            exact_h,
            max_dim,
            max_bucket_bytes,
        )
    }

    /// Acquires a 64px-bucketed pooled offscreen canvas for `PushIsolation` and
    /// `PushFilter` captures.
    #[inline(never)]
    fn begin_bucketed_isolation_capture(
        &mut self,
        host: DeferredCanvasHostHandle,
        factory: &mut dyn Factory,
        w: f32,
        h: f32,
        world: Mat2D,
    ) -> Option<(OffscreenCaptureTarget, Option<(u32, u32)>)> {
        self.begin_bucketed_clamped_offscreen_capture(
            host,
            factory,
            w,
            h,
            world,
            crate::target_pool::MAX_POOL_TARGET_BYTES,
        )
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn begin_bucketed_isolation_capture_with_cap(
        &mut self,
        host: DeferredCanvasHostHandle,
        factory: &mut dyn Factory,
        w: f32,
        h: f32,
        world: Mat2D,
        max_bucket_bytes: u64,
    ) -> Option<(OffscreenCaptureTarget, Option<(u32, u32)>)> {
        self.begin_bucketed_clamped_offscreen_capture(host, factory, w, h, world, max_bucket_bytes)
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn draw_box_overlay_fill(
        &mut self,
        factory: &mut dyn Factory,
        renderer: &mut dyn Renderer,
        world: Mat2D,
        render_path: &dyn RenderPath,
        color: u32,
        opacity: f32,
        blend_mode: BlendMode,
    ) {
        let overlay = self
            .pressed_overlay_paint
            .get_or_insert_with(|| factory.make_render_paint());
        overlay.style(RenderPaintStyle::Fill);
        overlay.color(color_modulate_opacity(color, opacity));
        overlay.blend_mode(blend_mode);
        draw_path_at(renderer, world, render_path, overlay.as_ref());
    }

    #[allow(clippy::too_many_arguments)]
    #[inline(never)]
    fn draw_box_path_or_spread(
        static_path_cache: &mut StaticPathCache,
        layout: &LayoutTable,
        factory: &mut dyn Factory,
        renderer: &mut dyn Renderer,
        box_id: BoxId,
        spread: f32,
        paint_world: Mat2D,
        paint: &dyn RenderPaint,
    ) -> bool {
        if spread.abs() > 1e-4 {
            if let Some(srp) =
                static_path_cache.get_or_build_box_shadow_spread(factory, layout, box_id, spread)
            {
                draw_path_at(renderer, paint_world, srp, paint);
                true
            } else {
                false
            }
        } else if let Some(render_path) = layout.box_render_path(box_id) {
            draw_path_at(renderer, paint_world, render_path, paint);
            true
        } else {
            false
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_op(
        &mut self,
        op: DrawOp,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &mut LayoutTable,
        shapes: &mut ShapeTable,
        texts: &mut TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        scripts: &mut ScriptTable,
        shaders: &mut ShaderTable,
        filters: &mut FilterTable,
        models: &mut Model3dTable,
        scene3d: &mut Scene3dTable,
        input: &InputTable,
        flights: &FlightTable,
        root_renderer: &mut dyn Renderer,
        factory: &mut dyn Factory,
        effect_stack: &mut Vec<ActiveOffscreenCapture>,
        clip_stack: &mut Vec<ActiveClip>,
        stats: &mut DrawStats,
        interleaved: bool,
        mut direct_backdrop: Option<&mut DirectOreBackdropState>,
    ) {
        match op {
            DrawOp::PushShaderEffect { node, shader_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                if shaders.is_effect_active(shader_id) {
                    let world_opacity = transforms.render_opacity(node);
                    let top_cap = top_active_capture(effect_stack);
                    let parent_world_opacity = top_cap.map_or(1.0, |c| c.world_opacity);
                    let composite_opacity = div_opacity(world_opacity, parent_world_opacity);
                    let pad = shaders.effect_sample_offset(shader_id);
                    let res_scale = shaders.effect_resolution_scale(shader_id);
                    let dpi = self.pixel_ratio.max(1.0);
                    let (base_w, base_h) = shader_node_dimensions(tree, layout, transforms, node);
                    let owner_clip_axes = box_clip_axes(tree, layout, node);
                    let host_opt = factory.canvas_content_host();
                    let allow_interleaved_ore = host_opt
                        .as_ref()
                        .is_some_and(|h| h.borrow().supports_interleaved_ore());
                    let painted_bounds = compute_subtree_local_painted_bounds(
                        tree,
                        layout,
                        transforms,
                        shapes,
                        texts,
                        media,
                        videos,
                        shaders,
                        filters,
                        node,
                        base_w,
                        base_h,
                        owner_clip_axes,
                        allow_interleaved_ore,
                    );
                    let mut capture_target = None;
                    let mut bucket_clip_px = None;
                    let mut fallback_unshaded = false;
                    let next_backdrop_depth =
                        top_cap.map_or(0, |c| c.backdrop_depth.saturating_add(1));
                    // In interleaved single-op mode without an ORE device, bypass offscreen
                    // capture so non-direct recording/callback renderers receive all subtree
                    // draw callbacks directly rather than being hijacked into an unshaded canvas.
                    let allow_capture = !interleaved || factory.ore().is_some();
                    let (w, h, world) = if let Some((b_min_x, b_min_y, b_max_x, b_max_y)) =
                        painted_bounds
                    {
                        let min_x = b_min_x - pad;
                        let min_y = b_min_y - pad;
                        let max_x = b_max_x + pad;
                        let max_y = b_max_y + pad;
                        let mut w = (max_x - min_x).max(0.0);
                        let mut h = (max_y - min_y).max(0.0);
                        #[allow(clippy::arithmetic_side_effects)]
                        let mut world =
                            transforms.world(node) * Mat2D::from_translate(min_x, min_y);
                        if allow_capture
                            && w > 0.0
                            && h > 0.0
                            && let Some(host) = host_opt
                        {
                            let max_dim = host.borrow().max_canvas_dim().max(1);
                            // Snap sub-1e-3px `inv_owner * world` float round-trip noise before
                            // ceiling so rotating/scaling ancestors do not jitter active capture
                            // dimensions by +1px, while preserving exact 1:1 pixel density.
                            let snap_ceil_px = |v: f32| -> f32 {
                                if v <= 1.0 { v.ceil() } else { (v - 1e-3).ceil() }
                            };
                            let req_w = snap_ceil_px(w * dpi * res_scale);
                            let req_h = snap_ceil_px(h * dpi * res_scale);
                            // Only capture when the target fits within both max_dim and the
                            // unified 64 MiB capture + per-pass shader target budget.
                            if req_w <= max_dim as f32 && req_h <= max_dim as f32 {
                                let target_w = req_w.max(1.0) as u32;
                                let target_h = req_h.max(1.0) as u32;
                                let total_bytes = shaders
                                    .effect_total_target_bytes(shader_id, w, h, target_w, target_h);
                                if total_bytes <= crate::shader::MAX_SHADER_AGGREGATE_TARGET_BYTES {
                                    let exact_capture_bytes = u64::from(target_w)
                                        .saturating_mul(u64::from(target_h))
                                        .saturating_mul(4);
                                    let shader_retained_bytes =
                                        total_bytes.saturating_sub(exact_capture_bytes);
                                    let max_bucket_bytes =
                                        crate::shader::MAX_SHADER_AGGREGATE_TARGET_BYTES
                                            .saturating_sub(shader_retained_bytes);
                                    let reserved = if effect_stack.is_empty() {
                                        direct_backdrop.as_deref_mut().and_then(|db| {
                                            db.take_reserved_capture(
                                                DirectOreProducerKey::ShaderEffect {
                                                    node,
                                                    shader_id,
                                                },
                                                target_w,
                                                target_h,
                                            )
                                        })
                                    } else {
                                        None
                                    };
                                    capture_target = if let Some((canvas, res_clip_px)) = reserved {
                                        if let Some(opened) =
                                            Self::begin_offscreen_capture_with_canvas(
                                                host.clone(),
                                                canvas.clone(),
                                                factory,
                                                &mut self.static_path_cache,
                                                w,
                                                h,
                                                world,
                                                target_w,
                                                target_h,
                                                res_clip_px,
                                            )
                                        {
                                            bucket_clip_px = res_clip_px;
                                            Some(opened)
                                        } else {
                                            // `begin_canvas_content` rejected the local-sized
                                            // capture; release it and fall back to a root-sized
                                            // unshaded capture so direct backdrop elements still
                                            // blur the visible unshaded subtree (matching SceneTex).
                                            self.target_pool.release_unused(&canvas);
                                            let vw = transforms
                                                .width
                                                .get(NodeIdx::ROOT.as_usize())
                                                .copied()
                                                .unwrap_or(0.0);
                                            let vh = transforms
                                                .height
                                                .get(NodeIdx::ROOT.as_usize())
                                                .copied()
                                                .unwrap_or(0.0);
                                            if vw > 0.0
                                                && vh > 0.0
                                                && let Some((fb, fb_clip_px)) = self
                                                    .begin_bucketed_clamped_offscreen_capture(
                                                        host,
                                                        factory,
                                                        vw,
                                                        vh,
                                                        Mat2D::default(),
                                                        crate::target_pool::MAX_POOL_TARGET_BYTES,
                                                    )
                                            {
                                                w = vw;
                                                h = vh;
                                                world = Mat2D::default();
                                                fallback_unshaded = true;
                                                bucket_clip_px = fb_clip_px;
                                                Some(fb)
                                            } else {
                                                None
                                            }
                                        }
                                    } else if shaders.effect_supports_bucketed_layer(shader_id) {
                                        if let Some((opened, clip_px)) = self
                                            .begin_bucketed_offscreen_capture_px(
                                                host,
                                                factory,
                                                w,
                                                h,
                                                world,
                                                target_w,
                                                target_h,
                                                max_dim,
                                                max_bucket_bytes,
                                            )
                                        {
                                            bucket_clip_px = clip_px;
                                            Some(opened)
                                        } else {
                                            None
                                        }
                                    } else {
                                        self.begin_offscreen_capture(
                                            host, factory, w, h, world, target_w, target_h,
                                        )
                                    };
                                }
                            }
                        }
                        (w, h, world)
                    } else {
                        (base_w, base_h, transforms.world(node))
                    };
                    push_offscreen_capture(
                        effect_stack,
                        CaptureKind::ShaderEffect { node, shader_id },
                        capture_target,
                        w,
                        h,
                        (!fallback_unshaded).then_some((dpi, dpi)),
                        clip_stack.len(),
                        next_backdrop_depth,
                        world,
                        composite_opacity,
                        world_opacity,
                    );
                    if let Some(pushed) = effect_stack.last_mut() {
                        pushed.bucket_clip_px = bucket_clip_px;
                        if fallback_unshaded {
                            pushed.fallback_unshaded = true;
                        }
                    }
                }
                return;
            }
            DrawOp::PopShaderEffect { node, shader_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                if let Some(capture) =
                    pop_matching_capture(effect_stack, CaptureKind::ShaderEffect { node, shader_id })
                {
                    // If capture itself failed, the subtree already drew directly into the active
                    // renderer; bypass the shader rather than drawing an empty/broken effect.
                    let Some(canvas) = capture.canvas.as_ref() else {
                        return;
                    };
                    shaders.flush_ore_before_draw = effect_stack.iter().any(|c| c.canvas.is_some());
                    let at_root_effect_depth = effect_stack.is_empty();
                    let renderer = active_renderer(effect_stack, root_renderer);
                    if !capture.fallback_unshaded
                        && let Some(output) = shaders.draw_shader_returning_output(
                            shader_id,
                            capture.width,
                            capture.height,
                            capture.world,
                            capture.opacity,
                            Some(canvas),
                            capture.bucket_clip_px,
                            media,
                            videos,
                            renderer,
                            Some(&mut self.output_pool),
                            factory,
                        )
                    {
                        if at_root_effect_depth
                            && let Some(db) = direct_backdrop.as_deref_mut()
                        {
                            db.record_producer(
                                DirectOreProducerKey::ShaderEffect { node, shader_id },
                                output,
                                false,
                            );
                        }
                        stats.shader_effects_applied =
                            stats.shader_effects_applied.saturating_add(1);
                    } else {
                        // Graceful failure isolation: draw the captured subtree unshaded so UI stays visible.
                        composite_captured_canvas(
                            &capture,
                            canvas,
                            renderer,
                            factory,
                            &mut self.static_path_cache,
                        );
                        if at_root_effect_depth
                            && let Some(db) = direct_backdrop.as_deref_mut()
                        {
                            let (cw, ch) = {
                                let c = canvas.borrow();
                                (c.width(), c.height())
                            };
                            let (active_width, active_height) = capture
                                .bucket_clip_px
                                .map_or((cw, ch), |(aw, ah)| (aw.min(cw), ah.min(ch)));
                            db.record_producer(
                                DirectOreProducerKey::ShaderEffect { node, shader_id },
                                crate::shader::RenderedOreCanvas {
                                    canvas: canvas.clone(),
                                    active_width,
                                    active_height,
                                },
                                capture.fallback_unshaded,
                            );
                        }
                    }
                }
                return;
            }
            DrawOp::PushIsolation { node } => {
                let flags = tree.flags(node);
                if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
                    return;
                }
                let (world_opacity, composite_opacity, needs_isolation_opacity) =
                    compute_group_opacity(tree, transforms, layout, flights, effect_stack, node);
                let mut capture_target = None;
                let dpi = self.pixel_ratio.max(1.0);
                let top_cap = top_active_capture(effect_stack);
                let next_backdrop_depth =
                    top_cap.map_or(0, |c| c.backdrop_depth.saturating_add(1));
                let (base_w, base_h) = shader_node_dimensions(tree, layout, transforms, node);
                let mut w = base_w;
                let mut h = base_h;
                let mut world = transforms.world(node);
                let owner_is_full = node_isolation_kind(
                    tree,
                    layout,
                    shaders,
                    &self.owner_to_clips,
                    &self.clips,
                    node,
                ) == NodeIsolation::Full;
                let inside_active_capture = top_cap.is_some();
                // Single-leaf zero-overhead optimization: only isolate into an offscreen
                // group target when effective opacity is strictly in (0, 1) and the subtree
                // contains >= 2 potentially overlapping painted primitives (with no
                // `fade_outside == 2` escape, and no ORE-dependent draws when the host does
                // not support interleaved ORE flushing inside offscreen captures).
                let mut bucket_clip_px = None;
                let host_opt = factory.canvas_content_host();
                let allow_nested_filters = host_opt
                    .as_ref()
                    .is_some_and(|h| h.borrow().supports_interleaved_ore());
                if needs_isolation_opacity
                    && composite_opacity > 0.0
                    && subtree_needs_opacity_isolation(
                        tree,
                        layout,
                        transforms,
                        shapes,
                        texts,
                        media,
                        videos,
                        shaders,
                        filters,
                        flights,
                        node,
                        owner_is_full,
                        allow_nested_filters,
                    )
                    && let Some(host) = host_opt
                {
                    let owner_clip_axes = box_clip_axes(tree, layout, node);
                    let raw_bounds = compute_subtree_local_painted_bounds(
                        tree,
                        layout,
                        transforms,
                        shapes,
                        texts,
                        media,
                        videos,
                        shaders,
                        filters,
                        node,
                        base_w,
                        base_h,
                        owner_clip_axes,
                        allow_nested_filters,
                    );
                    let final_bounds = if inside_active_capture {
                        raw_bounds
                    } else {
                        raw_bounds.and_then(|b| clamp_bounds_to_viewport(transforms, node, b, 0.0))
                    };
                    if let Some((min_x, min_y, max_x, max_y)) = final_bounds {
                        w = (max_x - min_x).max(0.0);
                        h = (max_y - min_y).max(0.0);
                        world = transforms.world(node) * Mat2D::from_translate(min_x, min_y);
                        if w > 0.0
                            && h > 0.0
                            && let Some((cap, clip_px)) =
                                self.begin_bucketed_isolation_capture(host, factory, w, h, world)
                        {
                            capture_target = Some(cap);
                            bucket_clip_px = clip_px;
                        }
                    }
                }
                let fallback_scale = capture_target.is_none().then_some((dpi, dpi));
                push_offscreen_capture(
                    effect_stack,
                    CaptureKind::Isolation(node),
                    capture_target,
                    w,
                    h,
                    fallback_scale,
                    clip_stack.len(),
                    next_backdrop_depth,
                    world,
                    composite_opacity,
                    world_opacity,
                );
                if let Some(pushed) = effect_stack.last_mut() {
                    pushed.bucket_clip_px = bucket_clip_px;
                }
                return;
            }
            DrawOp::PopIsolation { node } => {
                let flags = tree.flags(node);
                if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
                    return;
                }
                if let Some(capture) =
                    pop_matching_capture(effect_stack, CaptureKind::Isolation(node))
                {
                    let Some(canvas) = capture.canvas.as_ref() else {
                        return;
                    };
                    let renderer = active_renderer(effect_stack, root_renderer);
                    composite_captured_canvas(
                        &capture,
                        canvas,
                        renderer,
                        factory,
                        &mut self.static_path_cache,
                    );
                    stats.isolations_applied = stats.isolations_applied.saturating_add(1);
                }
                return;
            }
            DrawOp::PushFilter { node, filter_id } => {
                let flags = tree.flags(node);
                if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
                    return;
                }
                let flight_blur = flights.render_override(node).and_then(|o| o.filter_blur);
                let (world_opacity, composite_opacity, _) =
                    compute_group_opacity(tree, transforms, layout, flights, effect_stack, node);
                let mut capture_target = None;
                let mut bucket_clip_px = None;
                let dpi = self.pixel_ratio.max(1.0);
                let top_cap = top_active_capture(effect_stack);
                let next_backdrop_depth =
                    top_cap.map_or(0, |c| c.backdrop_depth.saturating_add(1));
                let (base_w, base_h) = shader_node_dimensions(tree, layout, transforms, node);
                let mut w = base_w;
                let mut h = base_h;
                let mut world = transforms.world(node);
                let allow_capture = !interleaved || factory.ore().is_some();
                let inside_active_capture = top_cap.is_some();
                let host_opt = factory.canvas_content_host();
                let supports_interleaved = host_opt
                    .as_ref()
                    .is_some_and(|h| h.borrow().supports_interleaved_ore());
                let can_capture = (!inside_active_capture || supports_interleaved)
                    && !subtree_has_active_ore_dependency(
                        tree,
                        shaders,
                        filters,
                        node,
                        supports_interleaved,
                    );
                if allow_capture
                    && can_capture
                    && composite_opacity > 0.0
                    && let Some(entry) = filters.entry(filter_id)
                    && let Some(host) = host_opt
                {
                    let max_dim = host.borrow().max_canvas_dim().max(1);
                    if let Some(geom) = compute_element_filter_capture_geometry(
                        tree,
                        layout,
                        transforms,
                        shapes,
                        texts,
                        media,
                        videos,
                        shaders,
                        filters,
                        node,
                        entry,
                        base_w,
                        base_h,
                        dpi,
                        max_dim,
                        flight_blur,
                        inside_active_capture,
                        supports_interleaved,
                    ) {
                        w = geom.w;
                        h = geom.h;
                        world = geom.world;
                        let filter_retained = filters.estimate_element_retained_bytes(
                            filter_id,
                            geom.exact_w,
                            geom.exact_h,
                            geom.sx,
                            geom.sy,
                            flight_blur,
                        );
                        let max_bucket_bytes = nux_render_api::MAX_SHADER_AGGREGATE_TARGET_BYTES
                            .saturating_sub(filter_retained);
                        if let Some((cap, clip_px)) = self
                            .begin_bucketed_isolation_capture_with_cap(
                                host,
                                factory,
                                w,
                                h,
                                world,
                                max_bucket_bytes,
                            )
                        {
                            capture_target = Some(cap);
                            bucket_clip_px = clip_px;
                        }
                    }
                }
                let fallback_scale = capture_target.is_none().then_some((dpi, dpi));
                push_offscreen_capture(
                    effect_stack,
                    CaptureKind::Filter { node, filter_id },
                    capture_target,
                    w,
                    h,
                    fallback_scale,
                    clip_stack.len(),
                    next_backdrop_depth,
                    world,
                    composite_opacity,
                    world_opacity,
                );
                if let Some(pushed) = effect_stack.last_mut() {
                    pushed.bucket_clip_px = bucket_clip_px;
                }
                return;
            }
            DrawOp::PopFilter { node, filter_id } => {
                let flags = tree.flags(node);
                if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
                    return;
                }
                if let Some(capture) =
                    pop_matching_capture(effect_stack, CaptureKind::Filter { node, filter_id })
                {
                    let Some(source_canvas) = capture.canvas.as_ref() else {
                        return;
                    };
                    let outer_capture_host =
                        top_active_capture(effect_stack).and_then(|c| c.host.clone());
                    let renderer = active_renderer(effect_stack, root_renderer);
                    let flight_blur = flights.render_override(node).and_then(|o| o.filter_blur);
                    if let Some(filtered) = filters.execute_element_filter_with_pool(
                        filter_id,
                        source_canvas,
                        capture.bucket_clip_px,
                        capture.capture_scale_x,
                        capture.capture_scale_y,
                        flight_blur,
                        &mut self.output_pool,
                        factory,
                    ) {
                        if let Some(outer_host) = outer_capture_host {
                            // Flush the ORE filter segment before compositing into the
                            // enclosing offscreen canvas so deferred replay executes the
                            // filter pass before the outer canvas samples its output.
                            outer_host.borrow_mut().flush_interleaved_ore();
                        }
                        composite_captured_canvas_subrect(
                            &capture,
                            &filtered.canvas,
                            Some((filtered.active_width, filtered.active_height)),
                            renderer,
                            factory,
                            &mut self.static_path_cache,
                        );
                        stats.filters_applied = stats.filters_applied.saturating_add(1);
                    } else {
                        // Graceful degradation when ORE is absent (headless/recording) or fails:
                        // composite captured source unfiltered so UI remains visible.
                        composite_captured_canvas(
                            &capture,
                            source_canvas,
                            renderer,
                            factory,
                            &mut self.static_path_cache,
                        );
                    }
                }
                return;
            }
            DrawOp::PushBackdropRoot { node } => {
                if node == NodeIdx::ROOT {
                    if filters.has_any_active_backdrop_filter(tree, flights)
                        && factory.ore().is_some()
                        && let Some(host) = factory.canvas_content_host()
                        && host.borrow().supports_interleaved_ore()
                    {
                        let vw = transforms
                            .width
                            .get(NodeIdx::ROOT.as_usize())
                            .copied()
                            .unwrap_or(0.0);
                        let vh = transforms
                            .height
                            .get(NodeIdx::ROOT.as_usize())
                            .copied()
                            .unwrap_or(0.0);
                        if vw > 0.0
                            && vh > 0.0
                            && let Some((cap, bucket_clip_px)) = self
                                .begin_bucketed_clamped_offscreen_capture(
                                    host,
                                    factory,
                                    vw,
                                    vh,
                                    Mat2D::default(),
                                    crate::target_pool::MAX_POOL_TARGET_BYTES,
                                )
                        {
                            push_offscreen_capture(
                                effect_stack,
                                CaptureKind::BackdropRoot {
                                    node: NodeIdx::ROOT,
                                },
                                Some(cap),
                                vw,
                                vh,
                                None,
                                clip_stack.len(),
                                0,
                                Mat2D::default(),
                                1.0,
                                1.0,
                            );
                            if let Some(pushed) = effect_stack.last_mut() {
                                pushed.bucket_clip_px = bucket_clip_px;
                            }
                        }
                    }
                    return;
                }
                let flags = tree.flags(node);
                if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
                    return;
                }
                let next_backdrop_depth =
                    effective_backdrop_depth(effect_stack, node).saturating_add(1);
                let mut capture_target = None;
                let mut bucket_clip_px = None;
                let dpi = self.pixel_ratio.max(1.0);
                let (base_w, base_h) = shader_node_dimensions(tree, layout, transforms, node);
                let mut w = base_w;
                let mut h = base_h;
                let mut world = transforms.world(node);
                let parent_world_opacity =
                    top_active_capture(effect_stack).map_or(1.0, |c| c.world_opacity);
                let world_opacity = transforms.render_opacity(node);
                let should_capture =
                    next_backdrop_depth < MAX_BACKDROP_NESTING_DEPTH && factory.ore().is_some();
                if should_capture
                    && let Some(host) = factory.canvas_content_host()
                    && host.borrow().supports_interleaved_ore()
                {
                    let owner_clip_axes = box_clip_axes(tree, layout, node);
                    if let Some((min_x, min_y, max_x, max_y)) = compute_subtree_local_painted_bounds(
                        tree,
                        layout,
                        transforms,
                        shapes,
                        texts,
                        media,
                        videos,
                        shaders,
                        filters,
                        node,
                        base_w,
                        base_h,
                        owner_clip_axes,
                        true,
                    ) {
                        let cw = max_x - min_x;
                        let ch = max_y - min_y;
                        if cw > 0.0 && ch > 0.0 {
                            w = cw;
                            h = ch;
                            if min_x != 0.0 || min_y != 0.0 {
                                world = world * Mat2D::from_translate(min_x, min_y);
                            }
                            if let Some((cap, clip_px)) = self
                                .begin_bucketed_clamped_offscreen_capture(
                                    host,
                                    factory,
                                    w,
                                    h,
                                    world,
                                    crate::target_pool::MAX_POOL_TARGET_BYTES,
                                )
                            {
                                capture_target = Some(cap);
                                bucket_clip_px = clip_px;
                            }
                        }
                    }
                }
                let fallback_scale = capture_target.is_none().then_some((dpi, dpi));
                push_offscreen_capture(
                    effect_stack,
                    CaptureKind::BackdropRoot { node },
                    capture_target,
                    w,
                    h,
                    fallback_scale,
                    clip_stack.len(),
                    next_backdrop_depth,
                    world,
                    1.0,
                    parent_world_opacity.min(world_opacity),
                );
                if let Some(pushed) = effect_stack.last_mut() {
                    pushed.bucket_clip_px = bucket_clip_px;
                }
                return;
            }
            DrawOp::PopBackdropRoot { node } => {
                if let Some(capture) =
                    pop_matching_capture(effect_stack, CaptureKind::BackdropRoot { node })
                {
                    let Some(canvas) = capture.canvas.as_ref() else {
                        return;
                    };
                    let renderer = active_renderer(effect_stack, root_renderer);
                    composite_captured_canvas(
                        &capture,
                        canvas,
                        renderer,
                        factory,
                        &mut self.static_path_cache,
                    );
                }
                return;
            }
            DrawOp::ChildCtx(child_ctx) => {
                let child_owner = self
                    .ctxs
                    .get(child_ctx.as_usize())
                    .filter(|c| c.alive)
                    .map(|c| c.owner);
                let nested_backdrop_root = child_owner.filter(|&owner| {
                    owner != NodeIdx::ROOT
                        && collect_direct_shader_effects(tree, shaders, owner).is_empty()
                        && filters
                            .active_element_filter_for(
                                owner,
                                tree,
                                flights.render_override(owner).and_then(|o| o.filter_blur),
                            )
                            .is_none()
                        && !node_has_opacity_isolation(tree, layout, transforms, owner)
                        && filters
                            .active_backdrop_filter_for(
                                owner,
                                tree,
                                flights.render_override(owner).and_then(|o| o.backdrop_blur),
                            )
                            .is_some()
                        && filters.subtree_has_active_backdrop_filter(owner, tree, flights)
                });
                if let Some(owner) = nested_backdrop_root {
                    self.execute_op(
                        DrawOp::PushBackdropRoot { node: owner },
                        tree,
                        transforms,
                        layout,
                        shapes,
                        texts,
                        media,
                        videos,
                        scripts,
                        shaders,
                        filters,
                        models,
                        scene3d,
                        input,
                        flights,
                        root_renderer,
                        factory,
                        effect_stack,
                        clip_stack,
                        stats,
                        interleaved,
                        None,
                    );
                }
                self.draw_ctx(
                    child_ctx,
                    tree,
                    transforms,
                    layout,
                    shapes,
                    texts,
                    media,
                    videos,
                    scripts,
                    shaders,
                    filters,
                    models,
                    scene3d,
                    input,
                    flights,
                    root_renderer,
                    factory,
                    effect_stack,
                    clip_stack,
                    stats,
                    direct_backdrop,
                );
                if let Some(owner) = nested_backdrop_root {
                    self.execute_op(
                        DrawOp::PopBackdropRoot { node: owner },
                        tree,
                        transforms,
                        layout,
                        shapes,
                        texts,
                        media,
                        videos,
                        scripts,
                        shaders,
                        filters,
                        models,
                        scene3d,
                        input,
                        flights,
                        root_renderer,
                        factory,
                        effect_stack,
                        clip_stack,
                        stats,
                        interleaved,
                        None,
                    );
                }
                return;
            }
            DrawOp::LiftedFlight(node) => {
                if !tree.is_idx_alive(node) || transforms.render_opacity(node) <= 0.0 {
                    return;
                }
                let saved_clips = std::mem::take(clip_stack);
                {
                    let active_renderer = active_renderer(effect_stack, root_renderer);
                    for _ in 0..saved_clips.len() {
                        active_renderer.restore();
                    }
                }
                let mut ops = Vec::new();
                collect_lifted_node_ops(
                    tree,
                    transforms,
                    layout,
                    flights,
                    shaders,
                    filters,
                    &self.ctxs,
                    &self.owner_to_clips,
                    &self.clips,
                    node,
                    &mut ops,
                );
                let mut lifted_clips = Vec::new();
                self.execute_ops(
                    &ops,
                    tree,
                    transforms,
                    layout,
                    shapes,
                    texts,
                    media,
                    videos,
                    scripts,
                    shaders,
                    filters,
                    models,
                    scene3d,
                    input,
                    flights,
                    root_renderer,
                    factory,
                    effect_stack,
                    &mut lifted_clips,
                    stats,
                );
                {
                    let active_renderer = active_renderer(effect_stack, root_renderer);
                    for _ in 0..lifted_clips.len() {
                        active_renderer.restore();
                    }
                    for &clip in &saved_clips {
                        match clip {
                            ActiveClip::Box { node, box_id } => {
                                self.apply_clip_box(
                                    node,
                                    box_id,
                                    transforms,
                                    layout,
                                    active_renderer,
                                    factory,
                                );
                            }
                            ActiveClip::Shape {
                                source_node,
                                source_shape_id,
                            } => {
                                self.apply_shape_clip(
                                    source_node,
                                    source_shape_id,
                                    transforms,
                                    shapes,
                                    active_renderer,
                                );
                            }
                        }
                    }
                }
                *clip_stack = saved_clips;
                return;
            }
            _ => {}
        }
        let (capture_opacity_divisor, active_isolation_owner) = top_active_capture(effect_stack)
            .map_or((1.0, None), |c| {
                let owner = match c.kind {
                    CaptureKind::Isolation(n) | CaptureKind::Filter { node: n, .. } => Some(n),
                    CaptureKind::BackdropRoot { .. } | CaptureKind::ShaderEffect { .. } => None,
                };
                (c.world_opacity, owner)
            });
        // If this `BoxPaint` has an active `backdrop-filter:`, resolve (or split and
        // blur) its backdrop BEFORE borrowing `renderer` mutably from `effect_stack`,
        // skipping zero-opacity boxes so invisible overlays never burn split budget.
        let mut pending_backdrop: Option<(CoalescedBackdrop, Option<DeferredCanvasHostHandle>)> =
            None;
        let mut has_active_box_backdrop = false;
        if let DrawOp::BoxPaint { node, box_id } = op
            && node_is_drawable(tree, node)
            && effective_box_draw_opacity(
                tree,
                transforms,
                layout,
                flights,
                node,
                box_id,
                capture_opacity_divisor,
                active_isolation_owner,
            ) > 0.0
            && let Some(bf_id) = filters.active_backdrop_filter_for(
                node,
                tree,
                flights.render_override(node).and_then(|o| o.backdrop_blur),
            )
        {
            has_active_box_backdrop = true;
            if let Some(db) = direct_backdrop.as_deref() {
                if let Some(job) = db.jobs.get(&node)
                    && let Some(producer) = db.producers.get(job.producer_idx)
                    && let Some(rendered) = producer.rendered.as_ref()
                {
                    let (cap_w, cap_h) = {
                        let c = rendered.canvas.borrow();
                        (c.width(), c.height())
                    };
                    let act_w = rendered.active_width.min(cap_w);
                    let act_h = rendered.active_height.min(cap_h);
                    let (ox, oy) = if producer.use_scene_px_origin {
                        (job.scene_px_rect[0], job.scene_px_rect[1])
                    } else {
                        job.ore_px_origin
                    };
                    if cap_w > 0
                        && cap_h > 0
                        && job.out_w <= act_w
                        && job.out_h <= act_h
                        && ox >= -1e-3
                        && oy >= -1e-3
                        && ox + job.out_w as f32 <= act_w as f32 + 1e-3
                        && oy + job.out_h as f32 <= act_h as f32 + 1e-3
                    {
                        let clamped_ox = ox.clamp(0.0, act_w.saturating_sub(job.out_w) as f32);
                        let clamped_oy = oy.clamp(0.0, act_h.saturating_sub(job.out_h) as f32);
                        let roi_uv = [
                            clamped_ox / cap_w as f32,
                            clamped_oy / cap_h as f32,
                            job.out_w as f32 / cap_w as f32,
                            job.out_h as f32 / cap_h as f32,
                        ];
                        let flight_bb =
                            flights.render_override(node).and_then(|o| o.backdrop_blur);
                        let host_opt = factory.canvas_content_host();
                        let in_capture = top_active_capture(effect_stack).is_some();
                        let ore_begin = if in_capture {
                            host_opt.as_ref().and_then(|h| {
                                let hb = h.borrow();
                                hb.supports_interleaved_ore()
                                    .then(|| hb.begin_independent_ore())
                                    .flatten()
                            })
                        } else {
                            None
                        };
                        if let Some(blur_out) = filters.execute_backdrop_filter_with_pool(
                            bf_id,
                            &rendered.canvas,
                            job.out_w,
                            job.out_h,
                            roi_uv,
                            db.scene_scale,
                            db.min_decimation_k,
                            flight_bb,
                            Some(&mut self.output_pool),
                            factory,
                        ) {
                            if in_capture
                                && let Some(host) = host_opt.as_ref()
                                && host.borrow().supports_interleaved_ore()
                            {
                                host.borrow_mut()
                                    .hoist_independent_ore(&blur_out.canvas, ore_begin);
                            }
                            pending_backdrop = Some((
                                CoalescedBackdrop {
                                    canvas: blur_out.canvas,
                                    active_dims: (blur_out.active_width, blur_out.active_height),
                                    capture_px_rect: job.scene_px_rect,
                                    source_capture_xform: db.scene_xform,
                                },
                                host_opt,
                            ));
                        }
                    }
                }
            } else {
                let has_pre = top_active_capture(effect_stack)
                    .is_some_and(|c| c.coalesced_backdrops.contains_key(&node));
                if !has_pre {
                    self.run_backdrop_split_batch(
                        &[(node, box_id, bf_id)],
                        transforms,
                        layout,
                        shapes,
                        filters,
                        flights,
                        factory,
                        effect_stack,
                        clip_stack,
                        stats,
                    );
                }
                if let Some(top) = effect_stack.iter_mut().rev().find(|c| c.canvas.is_some())
                    && let Some(entry) = top.coalesced_backdrops.remove(&node)
                {
                    pending_backdrop = Some((entry, top.host.clone()));
                }
            }
        }
        let at_root_effect_depth = effect_stack.is_empty();
        let in_offscreen_capture = effect_stack.iter().any(|c| c.canvas.is_some());
        shaders.flush_ore_before_draw = in_offscreen_capture;
        models.flush_ore_before_draw = in_offscreen_capture;
        scene3d.flush_ore_before_draw = in_offscreen_capture;
        let node_opacity = |n: NodeIdx| -> f32 {
            let raw = transforms.render_opacity(n) * layout.effective_hover_opacity(tree, n);
            scale_capture_opacity(raw, capture_opacity_divisor)
        };
        let renderer = active_renderer(effect_stack, root_renderer);
        match op {
            DrawOp::BoxPaint { node, box_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let press_amount = layout.press_amount(box_id);
                let hovered = layout.is_hovered(box_id);
                let press_opacity = if press_amount > 0.0
                    && let Some(po) = layout.press_opacity(box_id)
                {
                    (1.0 + (po - 1.0) * press_amount).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                let flight_override = flights.render_override(node);
                let is_active_isolation_owner = active_isolation_owner == Some(node);
                let base_opacity = if is_active_isolation_owner {
                    // `PopIsolation` already composites the captured group at this
                    // owner's effective opacity (including `fade_outside >= 2` and
                    // `flight_override.opacity`), so do not apply it a second time here.
                    layout.effective_hover_opacity(tree, node)
                } else if let Some(fo) = flight_override.and_then(|o| o.opacity) {
                    scale_capture_opacity(
                        fo * layout.effective_hover_opacity(tree, node),
                        capture_opacity_divisor,
                    )
                } else if layout.fade_outside(box_id) >= 2 {
                    let raw = transforms.effective_opacity(node)
                        * layout.effective_hover_opacity(tree, node);
                    scale_capture_opacity(raw, capture_opacity_divisor)
                } else {
                    node_opacity(node)
                };
                let flight_shadow = flight_override.and_then(|o| o.shadow);
                let opacity = base_opacity * press_opacity;
                if opacity <= 0.0 {
                    return;
                }
                let press_bg = if press_amount > 0.0 {
                    layout.press_bg_color(box_id)
                } else {
                    None
                };
                let hover_bg = if press_bg.is_none() && hovered {
                    layout.hover_bg_color(box_id)
                } else {
                    None
                };
                let focus_ring = if input.focused_node().is_some_and(|focused| {
                    focused == node || (tree.is_idx_alive(focused) && tree.parent(focused) == node)
                }) {
                    layout.focus_ring_color(box_id)
                } else {
                    None
                };
                let paint_count = layout.box_paints(box_id).len();
                let shader_paint_id = shaders.owner_paint_awake(node, tree);
                if paint_count == 0
                    && press_bg.is_none()
                    && hover_bg.is_none()
                    && focus_ring.is_none()
                    && shader_paint_id.is_none()
                    && !has_active_box_backdrop
                {
                    return;
                }
                let rect = layout.solved_rect(box_id);
                let border_box = Aabb::new(0.0, 0.0, rect.width, rect.height);
                let border = layout.solved_border(box_id);
                let pad_box = layout.box_padding_box(box_id);
                for pi in 0..paint_count {
                    if let Some(&paint_id) = layout.box_paints(box_id).get(pi)
                        && shapes.paint(paint_id).is_some_and(|p| p.visible)
                    {
                        shapes.sync_box_gradient_size(paint_id, pad_box);
                        shapes.ensure_paint_opacity(paint_id, opacity, factory);
                    }
                }
                let world = box_effective_world(transforms, layout, node, box_id);
                layout.ensure_box_render_path(box_id, factory);
                // Composite blurred `backdrop-filter` clipped to the box's rounded-rect
                // path BEFORE background fills, borders, and children.
                if let Some((backdrop, backdrop_host)) = pending_backdrop.take()
                    && let Some(render_path) = layout.box_render_path(box_id)
                    && rect.width > 0.0
                    && rect.height > 0.0
                {
                    let mut inv_world = Mat2D::default();
                    let mut inv_cap = Mat2D::default();
                    if world.invert(&mut inv_world)
                        && backdrop.source_capture_xform.invert(&mut inv_cap)
                    {
                        let img = backdrop_host
                            .as_ref()
                            .and_then(|h| h.borrow_mut().content_canvas_image(&backdrop.canvas))
                            .unwrap_or_else(|| backdrop.canvas.borrow().render_image());
                        let [px0, py0, px1, py1] = backdrop.capture_px_rect;
                        #[allow(clippy::arithmetic_side_effects)]
                        let img_origin_local =
                            inv_world * inv_cap * Mat2D::from_translate(px0, py0);
                        renderer.save();
                        renderer.transform(RenderMat2D(*world.values()));
                        renderer.clip_path(render_path);
                        draw_subrect_image_with_clip_cache(
                            factory,
                            renderer,
                            img.as_ref(),
                            backdrop.active_dims.0,
                            backdrop.active_dims.1,
                            px1 - px0,
                            py1 - py0,
                            img_origin_local,
                            opacity,
                            Some(&mut self.static_path_cache),
                        );
                        renderer.restore();
                        stats.backdrop_filters_applied =
                            stats.backdrop_filters_applied.saturating_add(1);
                    }
                }
                let has_solid_fill = (press_bg.is_some() || hover_bg.is_some())
                    && (0..paint_count).any(|pi| {
                        layout
                            .box_paints(box_id)
                            .get(pi)
                            .and_then(|&pid| shapes.paint(pid))
                            .is_some_and(|p| {
                                p.visible
                                    && matches!(p.kind, crate::shape::PaintKind::Fill { .. })
                                    && p.gradient.is_none()
                                    && p.feather.is_none()
                                    && p.shadow_spread.abs() <= 1e-4
                                    && !p.has_box_border
                            })
                    });
                let mut drew_fallback_press_bg = false;
                let mut drew_shader_paint = false;
                let mut drew_any = false;
                for pi in 0..paint_count {
                    let Some(&paint_id) = layout.box_paints(box_id).get(pi) else {
                        continue;
                    };
                    let Some(paint) = shapes.paint(paint_id) else {
                        continue;
                    };
                    if !paint.visible {
                        continue;
                    }
                    // Draw attached ShaderPaint clipped to the box path right before box borders
                    // so borders remain crisp on top of the procedural shader fill.
                    if paint.has_box_border
                        && !drew_shader_paint
                        && let Some(sp_id) = shader_paint_id
                        && let Some(render_path) = layout.box_render_path(box_id)
                        && rect.width > 0.0
                        && rect.height > 0.0
                    {
                        if draw_clipped_shader_paint(
                            shaders,
                            sp_id,
                            render_path,
                            rect.width,
                            rect.height,
                            world,
                            world,
                            opacity,
                            media,
                            videos,
                            renderer,
                            &mut self.output_pool,
                            factory,
                            stats,
                        ) {
                            drew_any = true;
                        }
                        drew_shader_paint = true;
                    }
                    let is_outer_shadow =
                        paint.feather.is_some() || paint.shadow_spread.abs() > 1e-4;
                    if let Some((target_bg, blend_amount)) = press_bg
                        .map(|c| (c, press_amount))
                        .or_else(|| hover_bg.map(|c| (c, 1.0)))
                        && !has_solid_fill
                        && !drew_fallback_press_bg
                        && !is_outer_shadow
                        && let Some(render_path) = layout.box_render_path(box_id)
                    {
                        let blended =
                            premultiplied_color_lerp(0x0000_0000, target_bg, blend_amount);
                        self.draw_box_overlay_fill(
                            factory,
                            renderer,
                            world,
                            render_path,
                            blended,
                            opacity,
                            BlendMode::SrcOver,
                        );
                        drew_fallback_press_bg = true;
                        drew_any = true;
                    }
                    if paint.has_box_border {
                        let sides = (paint.box_border_sides as u8) & 15;
                        let has_width = (0..4).any(|s| (sides & (1 << s)) != 0 && border[s] > 0.0);
                        if sides != 0 && has_width {
                            let radii = layout.box_radii(box_id);
                            let inner = inner_radii(radii, border);
                            let base_border_color = if hovered {
                                layout.hover_border_color(box_id).unwrap_or(paint.color)
                            } else {
                                paint.color
                            };
                            let border_color = color_modulate_opacity(base_border_color, opacity);
                            let border_style = match paint.box_border_style {
                                1 => BorderStyle::Dashed,
                                2 => BorderStyle::Dotted,
                                _ => BorderStyle::Solid,
                            };
                            if let Some((ring_rp, clip_rp)) = self
                                .static_path_cache
                                .get_or_build_box_border(
                                    factory, border_box, radii, pad_box, inner, sides,
                                )
                            {
                                let marks = if border_style == BorderStyle::Solid {
                                    Vec::new()
                                } else {
                                    border_marks(border_box, radii, border, sides, border_style)
                                };
                                let bp = self
                                    .border_paint
                                    .get_or_insert_with(|| factory.make_render_paint());
                                bp.color(border_color);
                                bp.blend_mode(paint.blend_mode);
                                if !marks.is_empty() {
                                    renderer.save();
                                    renderer.transform(RenderMat2D(*world.values()));
                                    renderer.clip_path(ring_rp);
                                    for group in marks {
                                        renderer.save();
                                        if group.sides & 15 != 15 {
                                            let ggeom = box_border(
                                                border_box,
                                                radii,
                                                pad_box,
                                                inner,
                                                group.sides,
                                            );
                                            if let Some(clip) = ggeom.clip {
                                                let gclip_rp = make_nonzero_render_path(
                                                    factory,
                                                    &clip.outline,
                                                );
                                                renderer.clip_path(gclip_rp.as_ref());
                                            }
                                        }
                                        if !group.fills.empty() {
                                            bp.style(RenderPaintStyle::Fill);
                                            let frp =
                                                make_nonzero_render_path(factory, &group.fills);
                                            renderer.draw_path(frp.as_ref(), bp.as_ref());
                                        }
                                        for (spath, thickness) in group.strokes {
                                            if !spath.empty() {
                                                bp.style(RenderPaintStyle::Stroke);
                                                bp.thickness(thickness);
                                                let srp =
                                                    make_nonzero_render_path(factory, &spath);
                                                renderer.draw_path(srp.as_ref(), bp.as_ref());
                                            }
                                        }
                                        renderer.restore();
                                    }
                                    renderer.restore();
                                } else {
                                    bp.style(RenderPaintStyle::Fill);
                                    renderer.save();
                                    renderer.transform(RenderMat2D(*world.values()));
                                    if let Some(clip_rp) = clip_rp {
                                        renderer.clip_path(clip_rp);
                                    }
                                    renderer.draw_path(ring_rp, bp.as_ref());
                                    renderer.restore();
                                }
                                drew_any = true;
                            }
                        }
                        continue;
                    }
                    if let Some((target_bg, blend_amount)) = press_bg
                        .map(|c| (c, press_amount))
                        .or_else(|| hover_bg.map(|c| (c, 1.0)))
                        && matches!(paint.kind, crate::shape::PaintKind::Fill { .. })
                        && paint.gradient.is_none()
                        && !is_outer_shadow
                        && let Some(render_path) = layout.box_render_path(box_id)
                    {
                        let blended =
                            premultiplied_color_lerp(paint.color, target_bg, blend_amount);
                        self.draw_box_overlay_fill(
                            factory,
                            renderer,
                            world,
                            render_path,
                            blended,
                            opacity,
                            paint.blend_mode,
                        );
                        drew_any = true;
                        continue;
                    }
                    let Some(render_paint) = paint.render_paint.as_deref() else {
                        continue;
                    };
                    if is_outer_shadow && let Some(fs) = flight_shadow {
                        let modulated = color_modulate_opacity(fs.color, opacity);
                        if (modulated >> 24) == 0 {
                            continue;
                        }
                        let fp = self
                            .flight_shadow_paint
                            .get_or_insert_with(|| factory.make_render_paint());
                        fp.style(RenderPaintStyle::Fill);
                        fp.color(modulated);
                        fp.blend_mode(BlendMode::SrcOver);
                        fp.feather(fs.blur);
                        let paint_world = if fs.offset_x != 0.0 || fs.offset_y != 0.0 {
                            world * Mat2D::from_translate(fs.offset_x, fs.offset_y)
                        } else {
                            world
                        };
                        if Self::draw_box_path_or_spread(
                            &mut self.static_path_cache,
                            layout,
                            factory,
                            renderer,
                            box_id,
                            paint.shadow_spread,
                            paint_world,
                            fp.as_ref(),
                        ) {
                            drew_any = true;
                        }
                        continue;
                    }
                    let paint_world = apply_feather_offset(world, paint.feather);
                    if Self::draw_box_path_or_spread(
                        &mut self.static_path_cache,
                        layout,
                        factory,
                        renderer,
                        box_id,
                        paint.shadow_spread,
                        paint_world,
                        render_paint,
                    ) {
                        drew_any = true;
                    }
                }
                if let Some((bg_color, blend_amount)) = press_bg
                    .map(|c| (c, press_amount))
                    .or_else(|| hover_bg.map(|c| (c, 1.0)))
                    && !has_solid_fill
                    && !drew_fallback_press_bg
                    && let Some(render_path) = layout.box_render_path(box_id)
                {
                    let blended = premultiplied_color_lerp(0x0000_0000, bg_color, blend_amount);
                    self.draw_box_overlay_fill(
                        factory,
                        renderer,
                        world,
                        render_path,
                        blended,
                        opacity,
                        BlendMode::SrcOver,
                    );
                    drew_any = true;
                }
                if !drew_shader_paint
                    && let Some(sp_id) = shader_paint_id
                    && let Some(render_path) = layout.box_render_path(box_id)
                    && rect.width > 0.0
                    && rect.height > 0.0
                    && draw_clipped_shader_paint(
                        shaders,
                        sp_id,
                        render_path,
                        rect.width,
                        rect.height,
                        world,
                        world,
                        opacity,
                        media,
                        videos,
                        renderer,
                        &mut self.output_pool,
                        factory,
                        stats,
                    )
                {
                    drew_any = true;
                }
                if let Some(ring_color) = focus_ring
                    && let Some(render_path) = layout.box_render_path(box_id)
                {
                    let ring_paint = self
                        .border_paint
                        .get_or_insert_with(|| factory.make_render_paint());
                    ring_paint.style(RenderPaintStyle::Stroke);
                    ring_paint.thickness(1.5);
                    ring_paint.color(color_modulate_opacity(ring_color, opacity));
                    ring_paint.blend_mode(BlendMode::SrcOver);
                    draw_path_at(renderer, world, render_path, ring_paint.as_ref());
                    drew_any = true;
                }
                if drew_any {
                    stats.boxes_drawn = stats.boxes_drawn.saturating_add(1);
                }
            }
            DrawOp::PushClipBox { node, box_id } => {
                self.apply_clip_box(node, box_id, transforms, layout, renderer, factory);
                clip_stack.push(ActiveClip::Box { node, box_id });
                stats.clips_pushed = stats.clips_pushed.saturating_add(1);
            }
            DrawOp::PushShapeClip {
                source_node,
                source_shape_id,
            } => {
                self.apply_shape_clip(source_node, source_shape_id, transforms, shapes, renderer);
                clip_stack.push(ActiveClip::Shape {
                    source_node,
                    source_shape_id,
                });
                stats.clips_pushed = stats.clips_pushed.saturating_add(1);
            }
            DrawOp::PopClip => {
                renderer.restore();
                clip_stack.pop();
            }
            DrawOp::Shape { node, shape_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let paint_count = shapes.shape(shape_id).map_or(0, |s| s.paints.len());
                let shader_paint_id = shaders.owner_paint_awake(node, tree);
                if paint_count == 0 && shader_paint_id.is_none() {
                    return;
                }
                let world = transforms.world(node);

                for pi in 0..paint_count {
                    let Some(paint_id) = shapes
                        .shape(shape_id)
                        .and_then(|s| s.paints.get(pi).copied())
                    else {
                        continue;
                    };
                    if shapes.paint(paint_id).is_some_and(|p| p.visible) {
                        shapes.ensure_paint_opacity(paint_id, opacity, factory);
                    }
                }

                let Some(shape) = shapes.shape(shape_id) else {
                    return;
                };
                let Some(base_render_path) = shape.render_path.as_deref() else {
                    return;
                };
                let mut drew_any = false;
                for &paint_id in &shape.paints {
                    let Some(paint) = shapes.paint(paint_id) else {
                        continue;
                    };
                    if !paint.visible {
                        continue;
                    }
                    let Some(render_paint) = paint.render_paint.as_deref() else {
                        continue;
                    };
                    let rp = paint
                        .effect_render_path
                        .as_deref()
                        .unwrap_or(base_render_path);
                    let paint_world = apply_feather_offset(world, paint.feather);
                    draw_path_at(renderer, paint_world, rp, render_paint);
                    drew_any = true;
                }
                if let Some(sp_id) = shader_paint_id {
                    if let Some((selected_stroke_pid, thickness)) =
                        shape_shader_paint_stroke_ribbon(shapes, shaders, shape_id, sp_id)
                    {
                        if thickness.is_finite()
                            && thickness > 0.0
                            && let Some((stroke_bounds, verts)) = shapes
                                .build_stroke_ribbon_for_paint(
                                    shape_id,
                                    selected_stroke_pid,
                                    thickness,
                                )
                        {
                            let w = (stroke_bounds.max_x - stroke_bounds.min_x).max(0.0);
                            let h = (stroke_bounds.max_y - stroke_bounds.min_y).max(0.0);
                            if w > 0.0 && h > 0.0 {
                                let shader_world = world
                                    * Mat2D::from_translate(
                                        stroke_bounds.min_x,
                                        stroke_bounds.min_y,
                                    );
                                if shaders.draw_shader_paint_vertices_with_pool(
                                    sp_id,
                                    w,
                                    h,
                                    &verts,
                                    shader_world,
                                    opacity,
                                    media,
                                    videos,
                                    renderer,
                                    &mut self.output_pool,
                                    factory,
                                ) {
                                    stats.shaders_drawn = stats.shaders_drawn.saturating_add(1);
                                    drew_any = true;
                                }
                            }
                        }
                    } else {
                        let bounds = shape.bounds;
                        let w = (bounds.max_x - bounds.min_x).max(0.0);
                        let h = (bounds.max_y - bounds.min_y).max(0.0);
                        if w > 0.0 && h > 0.0 {
                            let shader_world =
                                world * Mat2D::from_translate(bounds.min_x, bounds.min_y);
                            if draw_clipped_shader_paint(
                                shaders,
                                sp_id,
                                base_render_path,
                                w,
                                h,
                                world,
                                shader_world,
                                opacity,
                                media,
                                videos,
                                renderer,
                                &mut self.output_pool,
                                factory,
                                stats,
                            ) {
                                drew_any = true;
                            }
                        }
                    }
                }
                if drew_any {
                    stats.shapes_drawn = stats.shapes_drawn.saturating_add(1);
                }
            }
            DrawOp::Text { node, text_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let world = transforms.world(node);
                if let Some(sp_id) = shaders.owner_paint_awake(node, tree) {
                    let (text_w, text_h) = texts.paint_box_size(text_id);
                    let mut inv = Mat2D::default();
                    if text_w > 0.0 && text_h > 0.0 && world.invert(&mut inv) {
                        texts.prepare_glyph_paint_data(text_id);
                        let glyphs = texts.glyph_paint_items(text_id);
                        shaders.trim_glyph_states(sp_id, glyphs.len());
                        let glyph_boxes: Vec<[f32; 4]> =
                            glyphs.iter().map(|g| g.meta.glyph_box).collect();
                        if !glyphs.is_empty() && shaders.preflight_glyph_batch(sp_id, &glyph_boxes)
                        {
                            let mut drew_shader_paint = false;
                            let mut counted_draw = false;
                            for (slot_idx, item) in glyphs.iter().enumerate() {
                                let eff_opacity = (opacity * item.opacity_mod).clamp(0.0, 1.0);
                                if eff_opacity <= 0.0
                                    || item.meta.glyph_box[2] <= 0.0
                                    || item.meta.glyph_box[3] <= 0.0
                                {
                                    continue;
                                }
                                let clip_rp = make_nonzero_render_path(factory, &item.raw_path);
                                let count_this = !counted_draw;
                                counted_draw = true;
                                renderer.save();
                                renderer.transform(RenderMat2D(*world.values()));
                                renderer.clip_path(clip_rp.as_ref());
                                renderer.transform(RenderMat2D(*inv.values()));
                                let ok = shaders.draw_shader_paint_glyph_with_pool(
                                    sp_id,
                                    slot_idx,
                                    text_w,
                                    text_h,
                                    item.meta,
                                    world,
                                    eff_opacity,
                                    count_this,
                                    media,
                                    videos,
                                    renderer,
                                    Some(&mut self.output_pool),
                                    factory,
                                );
                                renderer.restore();
                                if ok {
                                    drew_shader_paint = true;
                                } else if !drew_shader_paint {
                                    break;
                                } else {
                                    // Earlier glyphs succeeded via ShaderPaint; fall back to
                                    // authored style paints for this glyph so no character hole appears.
                                    let paints = texts.style_paints(item.style_id);
                                    draw_style_paints(
                                        shapes,
                                        factory,
                                        renderer,
                                        paints,
                                        eff_opacity,
                                        world,
                                        clip_rp.as_ref(),
                                    );
                                }
                            }
                            if drew_shader_paint {
                                // Preserve authored underline / line-through decorations.
                                for deco in texts.decoration_paths(text_id) {
                                    let paints = texts.style_paints(deco.style_id);
                                    let deco_rp =
                                        make_nonzero_render_path(factory, &deco.raw_path);
                                    draw_style_paints(
                                        shapes,
                                        factory,
                                        renderer,
                                        paints,
                                        opacity,
                                        world,
                                        deco_rp.as_ref(),
                                    );
                                }
                                stats.shaders_drawn = stats.shaders_drawn.saturating_add(1);
                                stats.texts_drawn = stats.texts_drawn.saturating_add(1);
                                return;
                            }
                        }
                    } else {
                        shaders.trim_glyph_states(sp_id, 0);
                    }
                }
                let Some(text) = texts.text(text_id) else {
                    return;
                };
                if text.render_styles.is_empty() {
                    return;
                }
                let hover_text_color = layout.effective_hover_text_color(tree, node);
                let mut drew_any = false;
                for rs in &text.render_styles {
                    if !rs.has_glyphs {
                        continue;
                    }
                    let Some(render_path) = rs.render_path.as_deref() else {
                        continue;
                    };
                    let eff_opacity = (opacity * rs.opacity_mod).clamp(0.0, 1.0);
                    if let Some(hc) = hover_text_color {
                        self.draw_box_overlay_fill(
                            factory,
                            renderer,
                            world,
                            render_path,
                            hc,
                            eff_opacity,
                            BlendMode::SrcOver,
                        );
                        drew_any = true;
                        continue;
                    }
                    let paints = texts.style_paints(rs.style_id);
                    if draw_style_paints(
                        shapes,
                        factory,
                        renderer,
                        paints,
                        eff_opacity,
                        world,
                        render_path,
                    ) {
                        drew_any = true;
                    }
                }
                if drew_any {
                    stats.texts_drawn = stats.texts_drawn.saturating_add(1);
                }
            }
            DrawOp::TextInput {
                node,
                text_input_id,
            } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let Some(ti) = input.text_input(text_input_id) else {
                    return;
                };
                let style_id = tree.children(node).find_map(|c| {
                    (tree.kind(c) == NodeKind::TextStyle).then(|| TextStyleId(tree.payload(c)))
                });
                let find_drawable_paint = |drawable_kind: NodeKind| -> Option<PaintId> {
                    tree.children(node)
                        .filter(|&c| tree.kind(c) == drawable_kind)
                        .find_map(|drawable| {
                            tree.children(drawable).find_map(|p| {
                                (tree.kind(p) == NodeKind::Paint).then(|| PaintId(tree.payload(p)))
                            })
                        })
                };
                let text_paint_id = find_drawable_paint(NodeKind::TextInputText);
                let selection_paint_id = find_drawable_paint(NodeKind::TextInputSelection);
                let caret_paint_id = find_drawable_paint(NodeKind::TextInputCursor);

                let display_text = if ti.obscured {
                    "•".repeat(ti.text.chars().count())
                } else {
                    ti.text.clone()
                };
                let box_width = text_input_layout_width(tree, layout, transforms, node);
                let shaped = texts.shape_text_input_aligned(
                    style_id,
                    &display_text,
                    ti.align_value,
                    box_width,
                );
                let world = transforms.world(node);
                let is_focused = input.focused_node() == Some(node);
                let (sel_lo_byte, sel_hi_byte) = ti.selection_byte_range();
                let mut drew_any = false;

                // 1. Selection highlight behind text when focused and selection is non-empty.
                if is_focused
                    && sel_lo_byte < sel_hi_byte
                    && let Some(pid) = selection_paint_id
                    && shapes.paint(pid).is_some_and(|p| p.visible)
                {
                    let lo_char = ti.text[..sel_lo_byte].chars().count();
                    let hi_char = ti.text[..sel_hi_byte].chars().count();
                    let x0 = shaped.x_for_char(lo_char);
                    let x1 = shaped.x_for_char(hi_char);
                    if x1 > x0 && shaped.height > 0.0 {
                        let mut raw = RawPath::default();
                        push_rect_path(&mut raw, x0, 0.0, x1, shaped.height);
                        drew_any |= draw_raw_path_with_paint(
                            shapes, factory, renderer, pid, opacity, world, &raw,
                        );
                    }
                }

                // 2. Text glyphs (if non-empty).
                if !display_text.is_empty()
                    && let Some(pid) = text_paint_id
                    && shapes.paint(pid).is_some_and(|p| p.visible)
                {
                    let mut raw = RawPath::default();
                    if shaped.build_glyph_path(&mut raw) {
                        drew_any |= draw_raw_path_with_paint(
                            shapes, factory, renderer, pid, opacity, world, &raw,
                        );
                    }
                }

                // 2b. Composition underline under `marked_range` (text paint color; heavier under selected clause).
                if is_focused
                    && let Some((m_lo_byte, m_hi_byte)) = ti.marked_range
                    && let Some(pid) = text_paint_id
                    && shapes.paint(pid).is_some_and(|p| p.visible)
                {
                    let m_lo_clamped = crate::input::clamp_char_boundary(&ti.text, m_lo_byte);
                    let m_hi_clamped = crate::input::clamp_char_boundary(&ti.text, m_hi_byte);
                    if m_lo_clamped < m_hi_clamped {
                        let m_lo_char = ti.text[..m_lo_clamped].chars().count();
                        let m_hi_char = ti.text[..m_hi_clamped].chars().count();
                        let mx0 = shaped.x_for_char(m_lo_char);
                        let mx1 = shaped.x_for_char(m_hi_char);
                        if mx1 > mx0 && shaped.height > 0.0 {
                            let uy = (shaped.baseline + 2.0).min((shaped.height - 2.0).max(0.0));
                            let mut raw = RawPath::default();
                            push_rect_path(&mut raw, mx0, uy, mx1, uy + 1.0);
                            let clause_lo = sel_lo_byte.max(m_lo_clamped);
                            let clause_hi = sel_hi_byte.min(m_hi_clamped);
                            if clause_lo < clause_hi {
                                let cx0 = shaped.x_for_char(ti.text[..clause_lo].chars().count());
                                let cx1 = shaped.x_for_char(ti.text[..clause_hi].chars().count());
                                if cx1 > cx0 {
                                    push_rect_path(&mut raw, cx0, uy, cx1, uy + 2.0);
                                }
                            }
                            drew_any |= draw_raw_path_with_paint(
                                shapes, factory, renderer, pid, opacity, world, &raw,
                            );
                        }
                    }
                }

                // 3. Caret bar (1pt wide, full CSS line height) when focused, selection is empty, and blink phase is visible.
                if is_focused
                    && sel_lo_byte == sel_hi_byte
                    && ti.caret_visible()
                    && let Some(pid) = caret_paint_id
                    && shapes.paint(pid).is_some_and(|p| p.visible)
                {
                    let cursor_char = ti.text[..sel_lo_byte].chars().count();
                    let cx = shaped.x_for_char(cursor_char);
                    if shaped.height > 0.0 {
                        let mut raw = RawPath::default();
                        push_rect_path(&mut raw, cx, 0.0, cx + 1.0, shaped.height);
                        drew_any |= draw_raw_path_with_paint(
                            shapes, factory, renderer, pid, opacity, world, &raw,
                        );
                    }
                }

                if drew_any {
                    stats.texts_drawn = stats.texts_drawn.saturating_add(1);
                }
            }
            DrawOp::Image { node, image_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let Some(entry) = media.image(image_id) else {
                    return;
                };
                let world = transforms.world(node);
                let Some((render_image, xform)) = media.draw_transform(image_id, world) else {
                    return;
                };
                draw_image_at(
                    renderer,
                    xform,
                    render_image,
                    entry.sampler,
                    entry.blend_mode,
                    opacity,
                );
                stats.images_drawn = stats.images_drawn.saturating_add(1);
            }
            DrawOp::Video { node, video_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let Some(entry) = videos.video(video_id) else {
                    return;
                };
                let world = transforms.world(node);
                let Some((render_image, xform)) = videos.draw_transform(video_id, world) else {
                    return;
                };
                draw_image_at(
                    renderer,
                    xform,
                    render_image,
                    entry.sampler,
                    entry.blend_mode,
                    opacity,
                );
                stats.videos_drawn = stats.videos_drawn.saturating_add(1);
            }
            DrawOp::Scripted { node, script_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let world = transforms.world(node);
                let cmds = scripts.draw_script(script_id, world, opacity, renderer, factory);
                if cmds > 0 {
                    stats.scripts_drawn = stats.scripts_drawn.saturating_add(1);
                }
            }
            DrawOp::Shader { node, shader_id } => {
                if at_root_effect_depth && self.direct_screen_rendered_shaders.contains(&shader_id)
                {
                    return;
                }
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let (w, h) = shader_node_dimensions(tree, layout, transforms, node);
                let world = transforms.world(node);
                let visible_local_bounds = if !in_offscreen_capture && w > 0.0 && h > 0.0 {
                    compute_shader_visible_local_bounds(transforms, world, w, h)
                } else {
                    None
                };
                if let Some(output) = shaders.draw_shader_with_viewport_bounds_returning_output(
                    shader_id,
                    w,
                    h,
                    world,
                    opacity,
                    visible_local_bounds,
                    media,
                    videos,
                    renderer,
                    Some(&mut self.output_pool),
                    factory,
                ) {
                    if at_root_effect_depth
                        && let Some(db) = direct_backdrop.as_deref_mut()
                    {
                        db.record_producer(
                            DirectOreProducerKey::Shader { node, shader_id },
                            output,
                            false,
                        );
                    }
                    stats.shaders_drawn = stats.shaders_drawn.saturating_add(1);
                }
            }
            DrawOp::PushShaderEffect { .. }
            | DrawOp::PopShaderEffect { .. }
            | DrawOp::PushIsolation { .. }
            | DrawOp::PopIsolation { .. }
            | DrawOp::ChildCtx(_)
            | DrawOp::LiftedFlight(_) => {}
            DrawOp::Model3d { node, model_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let (w, h) = shader_node_dimensions(tree, layout, transforms, node);
                let world = transforms.world(node);
                if let Some(output) = models.draw_model_returning_output(
                    model_id, w, h, world, opacity, renderer, factory,
                ) {
                    if at_root_effect_depth
                        && let Some(db) = direct_backdrop.as_deref_mut()
                    {
                        db.record_producer(
                            DirectOreProducerKey::Model3d { node, model_id },
                            output,
                            false,
                        );
                    }
                    stats.models_drawn = stats.models_drawn.saturating_add(1);
                }
            }
            DrawOp::Scene3d { node, scene3d_id } => {
                if !node_is_drawable(tree, node) {
                    return;
                }
                let opacity = node_opacity(node);
                if opacity <= 0.0 {
                    return;
                }
                let (w, h) =
                    crate::scene3d::resolve_scene3d_dimensions(tree, layout, transforms, node);
                let world = transforms.world(node);
                let key = DirectOreProducerKey::Scene3d { node, scene3d_id };
                if at_root_effect_depth
                    && let Some(db) = direct_backdrop.as_deref()
                    && let Some(pre) = db.pre_rendered_producer(key)
                {
                    crate::scene3d::Scene3dTable::composite_scene3d_canvas(
                        pre, world, w, h, opacity, renderer,
                    );
                    stats.scene3d_drawn = stats.scene3d_drawn.saturating_add(1);
                } else if let Some(output) = scene3d.draw_scene3d_returning_output(
                    scene3d_id, world, w, h, opacity, models, shaders, videos, renderer, factory,
                ) {
                    if at_root_effect_depth
                        && let Some(db) = direct_backdrop
                    {
                        db.record_producer(key, output, false);
                    }
                    stats.scene3d_drawn = stats.scene3d_drawn.saturating_add(1);
                }
            }
            DrawOp::PushFilter { .. }
            | DrawOp::PopFilter { .. }
            | DrawOp::PushBackdropRoot { .. }
            | DrawOp::PopBackdropRoot { .. } => {}
        }
    }
}

impl Default for DrawOrder {
    fn default() -> Self {
        Self::new()
    }
}

#[inline(never)]
fn node_is_drawable(tree: &TreeTable, node: NodeIdx) -> bool {
    let flags = tree.flags(node);
    !flags.intersects(NodeFlags::ASLEEP)
        && !flags.intersects(NodeFlags::COLLAPSED)
        && tree.node_is_css_visible(node)
}

#[inline]
fn div_opacity(num: f32, denom: f32) -> f32 {
    if denom > 0.0 {
        (num / denom).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

#[inline]
fn scale_capture_opacity(raw: f32, capture_opacity_divisor: f32) -> f32 {
    if capture_opacity_divisor < 1.0 && capture_opacity_divisor > 0.0 {
        (raw / capture_opacity_divisor).clamp(0.0, 1.0)
    } else {
        raw
    }
}

#[inline(never)]
fn top_active_capture(effect_stack: &[ActiveOffscreenCapture]) -> Option<&ActiveOffscreenCapture> {
    effect_stack.iter().rev().find(|c| c.canvas.is_some())
}

#[inline(never)]
fn active_renderer<'a>(
    effect_stack: &'a mut [ActiveOffscreenCapture],
    root_renderer: &'a mut dyn Renderer,
) -> &'a mut dyn Renderer {
    match effect_stack
        .iter_mut()
        .rev()
        .find_map(|c| c.renderer.as_deref_mut())
    {
        Some(r) => r,
        None => root_renderer,
    }
}

#[inline(never)]
fn compute_group_opacity(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    flights: &FlightTable,
    effect_stack: &[ActiveOffscreenCapture],
    node: NodeIdx,
) -> (f32, f32, bool) {
    let own_opacity = transforms.effective_opacity(node);
    let flight_override_opacity = flights.render_override(node).and_then(|o| o.opacity);
    let is_fade_outside_escape =
        tree.kind(node) == NodeKind::Box && layout.fade_outside(BoxId(tree.payload(node))) >= 2;
    let world_opacity = transforms.render_opacity(node);
    let parent_world_opacity = top_active_capture(effect_stack).map_or(1.0, |c| c.world_opacity);
    let (num, needs_isolation) = if let Some(fo) = flight_override_opacity {
        (fo, fo > 0.0 && fo < 1.0)
    } else if is_fade_outside_escape {
        (own_opacity, own_opacity > 0.0 && own_opacity < 1.0)
    } else {
        (world_opacity, own_opacity > 0.0 && own_opacity < 1.0)
    };
    (
        world_opacity,
        div_opacity(num, parent_world_opacity),
        needs_isolation,
    )
}

#[inline(never)]
fn make_nonzero_render_path(factory: &mut dyn Factory, raw: &RawPath) -> Box<dyn RenderPath> {
    let mut rp = factory.make_empty_render_path();
    rp.fill_rule(FillRule::NonZero);
    rp.add_raw_path(raw.as_render_path_ref());
    rp
}

#[inline(never)]
fn draw_path_at(
    renderer: &mut dyn Renderer,
    world: Mat2D,
    path: &dyn RenderPath,
    paint: &dyn RenderPaint,
) {
    renderer.save();
    renderer.transform(RenderMat2D(*world.values()));
    renderer.draw_path(path, paint);
    renderer.restore();
}

#[inline(never)]
fn draw_image_at(
    renderer: &mut dyn Renderer,
    xform: Mat2D,
    render_image: &dyn RenderImage,
    sampler: ImageSampler,
    blend_mode: BlendMode,
    opacity: f32,
) {
    renderer.save();
    renderer.transform(RenderMat2D(*xform.values()));
    renderer.draw_image(Some(render_image), sampler, blend_mode, opacity);
    renderer.restore();
}

#[allow(clippy::too_many_arguments)]
#[inline(never)]
fn draw_clipped_shader_paint(
    shaders: &mut ShaderTable,
    sp_id: ShaderId,
    clip_path: &dyn RenderPath,
    width: f32,
    height: f32,
    clip_world: Mat2D,
    shader_world: Mat2D,
    opacity: f32,
    media: &MediaTable,
    videos: &VideoTable,
    renderer: &mut dyn Renderer,
    pool: &mut dyn nux_render_api::RenderCanvasPool,
    factory: &mut dyn Factory,
    stats: &mut DrawStats,
) -> bool {
    let mut inv = Mat2D::default();
    if !clip_world.invert(&mut inv) {
        return false;
    }
    renderer.save();
    renderer.transform(RenderMat2D(*clip_world.values()));
    renderer.clip_path(clip_path);
    renderer.transform(RenderMat2D(*inv.values()));
    let drew = shaders.draw_shader_with_pool(
        sp_id,
        width,
        height,
        shader_world,
        opacity,
        None,
        media,
        videos,
        renderer,
        pool,
        factory,
    );
    if drew {
        stats.shaders_drawn = stats.shaders_drawn.saturating_add(1);
    }
    renderer.restore();
    drew
}

#[inline(never)]
fn draw_style_paints(
    shapes: &mut ShapeTable,
    factory: &mut dyn Factory,
    renderer: &mut dyn Renderer,
    paints: &[PaintId],
    opacity: f32,
    world: Mat2D,
    path: &dyn RenderPath,
) -> bool {
    for &paint_id in paints {
        if shapes.paint(paint_id).is_some_and(|p| p.visible) {
            shapes.ensure_paint_opacity(paint_id, opacity, factory);
        }
    }
    let mut drew = false;
    for &paint_id in paints {
        let Some(paint) = shapes.paint(paint_id) else {
            continue;
        };
        if !paint.visible {
            continue;
        }
        let Some(render_paint) = paint.render_paint.as_deref() else {
            continue;
        };
        draw_path_at(renderer, world, path, render_paint);
        drew = true;
    }
    drew
}

#[inline(never)]
fn push_rect_path(raw: &mut RawPath, x0: f32, y0: f32, x1: f32, y1: f32) {
    raw.move_to(x0, y0);
    raw.line_to(x1, y0);
    raw.line_to(x1, y1);
    raw.line_to(x0, y1);
    raw.close();
}

#[inline(never)]
fn draw_raw_path_with_paint(
    shapes: &mut ShapeTable,
    factory: &mut dyn Factory,
    renderer: &mut dyn Renderer,
    pid: PaintId,
    opacity: f32,
    world: Mat2D,
    raw: &RawPath,
) -> bool {
    shapes.ensure_paint_opacity(pid, opacity, factory);
    if let Some(rp) = shapes.paint(pid).and_then(|p| p.render_paint.as_deref()) {
        let path = make_nonzero_render_path(factory, raw);
        draw_path_at(renderer, world, path.as_ref(), rp);
        true
    } else {
        false
    }
}

#[inline]
fn apply_feather_offset(world: Mat2D, feather: Option<crate::shape::FeatherSpec>) -> Mat2D {
    if let Some(f) = feather
        && f.enabled
        && (f.offset_x != 0.0 || f.offset_y != 0.0)
    {
        return world * Mat2D::from_translate(f.offset_x, f.offset_y);
    }
    world
}

#[inline]
fn push_node_shape_clips(
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    tree: &TreeTable,
    node: NodeIdx,
    out: &mut Vec<DrawOp>,
) -> usize {
    if owner_to_clips.is_empty() {
        return 0;
    }
    let Some(list) = owner_to_clips.get(&node) else {
        return 0;
    };
    let mut pushed = 0usize;
    for &cid in list {
        let Some(c) = clips.get(cid as usize) else {
            continue;
        };
        if !c.alive || !c.is_visible {
            continue;
        }
        let Some(src) = c.source_node else {
            continue;
        };
        if let Some(shape_node) = resolve_clip_shape_node(tree, src) {
            out.push(DrawOp::PushShapeClip {
                source_node: shape_node,
                source_shape_id: ShapeId(tree.payload(shape_node)),
            });
            pushed = pushed.saturating_add(1);
        }
    }
    pushed
}

/// Read-only linear hoisting pass for escaped stacking contexts (`z < 0`,
/// `z > 0`, and `fadeOutside == 3`), stopping at stacking-context and
/// isolation boundaries (`NodeIsolation::Full`, and `ClipAllowsAbove` for
/// non-above contexts).
#[allow(clippy::too_many_arguments)]
fn hoist_escaped_ctxs(
    tree: &TreeTable,
    layout: &LayoutTable,
    flights: &FlightTable,
    shaders: &ShaderTable,
    ctxs: &[StackingCtx],
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    plan: &LiftedFlightPlan,
    parent: NodeIdx,
    current_ctx: StackingCtxId,
    mut neg_out: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
    mut gt0_out: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
    mut above_out: Option<&mut Vec<(i32, f32, usize, StackingCtxId)>>,
) {
    if neg_out.is_none() && gt0_out.is_none() && above_out.is_none() {
        return;
    }
    let mut child = tree.first_child(parent);
    while child.is_some() {
        let flags = tree.flags(child);
        if !flags.intersects(NodeFlags::ASLEEP) && !flags.intersects(NodeFlags::COLLAPSED) {
            let child_lifted =
                flights.is_surface_lifted(child) || is_overlay_root(tree, layout, child);
            let child_ctx = tree.stacking_ctx(child);
            if flags.contains(NodeFlags::IS_STACKING_CTX) && child_ctx != current_ctx {
                if (!child_lifted || plan.has_hosted_at(child))
                    && let Some(c) = ctxs.get(child_ctx.as_usize()).filter(|c| c.alive)
                {
                    if c.fade_outside == 3 {
                        if let Some(buf) = above_out.as_deref_mut() {
                            buf.push((c.z_index, c.above_rank, buf.len(), child_ctx));
                        }
                    } else if c.z_index < 0 {
                        if let Some(buf) = neg_out.as_deref_mut() {
                            buf.push((c.z_index, buf.len(), child_ctx));
                        }
                    } else if c.z_index > 0
                        && let Some(buf) = gt0_out.as_deref_mut()
                    {
                        buf.push((c.z_index, buf.len(), child_ctx));
                    }
                }
            } else if !child_lifted && !is_leaf_draw_kind(tree.kind(child)) {
                match node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, child) {
                    NodeIsolation::Full => {}
                    NodeIsolation::ClipAllowsAbove => {
                        if above_out.is_some() {
                            hoist_escaped_ctxs(
                                tree,
                                layout,
                                flights,
                                shaders,
                                ctxs,
                                owner_to_clips,
                                clips,
                                plan,
                                child,
                                current_ctx,
                                None,
                                None,
                                above_out.as_deref_mut(),
                            );
                        }
                    }
                    NodeIsolation::None => {
                        hoist_escaped_ctxs(
                            tree,
                            layout,
                            flights,
                            shaders,
                            ctxs,
                            owner_to_clips,
                            clips,
                            plan,
                            child,
                            current_ctx,
                            neg_out.as_deref_mut(),
                            gt0_out.as_deref_mut(),
                            above_out.as_deref_mut(),
                        );
                    }
                }
            }
        }
        child = tree.next_sibling(child);
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_node_ops(
    tree: &TreeTable,
    layout: &LayoutTable,
    flights: &FlightTable,
    shaders: &ShaderTable,
    ctxs: &[StackingCtx],
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    plan: &LiftedFlightPlan,
    child: NodeIdx,
    current_ctx: StackingCtxId,
    out: &mut Vec<DrawOp>,
    neg_ctxs: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
    pos_z0: &mut Vec<Z0Entry>,
    pos_gt0: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
    pos_above: Option<&mut Vec<(i32, f32, usize, StackingCtxId)>>,
    is_positioned_auto: bool,
) {
    let flags = tree.flags(child);
    let child_lifted = flights.is_surface_lifted(child) || is_overlay_root(tree, layout, child);
    for &el in plan.before(child) {
        out.push(DrawOp::LiftedFlight(el));
    }
    if !child_lifted {
        let kind = tree.kind(child);
        let child_effects = collect_direct_shader_effects(tree, shaders, child);
        for &shader_id in child_effects.iter().rev() {
            out.push(DrawOp::PushShaderEffect {
                node: child,
                shader_id,
            });
        }
        let pushed_clip = kind == NodeKind::Box
            && flags.intersects(NodeFlags(NodeFlags::CLIPS.0 | NodeFlags::CLIPS_OVERFLOW.0));
        if kind == NodeKind::Box
            && (flags.contains(NodeFlags::HAS_BOX_PAINT) || node_has_awake_box_filter(tree, child))
        {
            out.push(DrawOp::BoxPaint {
                node: child,
                box_id: BoxId(tree.payload(child)),
            });
        }
        if pushed_clip {
            out.push(DrawOp::PushClipBox {
                node: child,
                box_id: BoxId(tree.payload(child)),
            });
        }
        let shape_clips = if owner_to_clips.is_empty() {
            0
        } else {
            push_node_shape_clips(owner_to_clips, clips, tree, child, out)
        };
        match kind {
            NodeKind::Shape => {
                out.push(DrawOp::Shape {
                    node: child,
                    shape_id: ShapeId(tree.payload(child)),
                });
            }
            NodeKind::Text => {
                out.push(DrawOp::Text {
                    node: child,
                    text_id: TextId(tree.payload(child)),
                });
            }
            NodeKind::TextInput => {
                out.push(DrawOp::TextInput {
                    node: child,
                    text_input_id: TextInputId(tree.payload(child)),
                });
            }
            NodeKind::Image => {
                out.push(DrawOp::Image {
                    node: child,
                    image_id: ImageId(tree.payload(child)),
                });
            }
            NodeKind::Video => {
                out.push(DrawOp::Video {
                    node: child,
                    video_id: VideoId(tree.payload(child)),
                });
            }
            NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout => {
                out.push(DrawOp::Scripted {
                    node: child,
                    script_id: ScriptId(tree.payload(child)),
                });
            }
            NodeKind::ShaderDrawable => {
                out.push(DrawOp::Shader {
                    node: child,
                    shader_id: ShaderId(tree.payload(child)),
                });
            }
            NodeKind::Model3d => {
                out.push(DrawOp::Model3d {
                    node: child,
                    model_id: Model3dId(tree.payload(child)),
                });
            }
            NodeKind::Scene3d => {
                out.push(DrawOp::Scene3d {
                    node: child,
                    scene3d_id: Scene3dId(tree.payload(child)),
                });
            }
            _ => {}
        }
        // Skip leaf/metadata subtrees whose children don't emit independent draw ops.
        if !is_leaf_draw_kind(kind) {
            let iso = node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, child);
            if iso != NodeIsolation::None {
                // Keep descendants inside active ShaderEffect captures, viewport
                // boxes, and clips while emitting directly into `out` in O(N).
                let mut local_neg = Vec::new();
                let mut local_z0 = Vec::new();
                let mut local_gt0 = Vec::new();
                let mut local_above = Vec::new();
                hoist_escaped_ctxs(
                    tree,
                    layout,
                    flights,
                    shaders,
                    ctxs,
                    owner_to_clips,
                    clips,
                    plan,
                    child,
                    current_ctx,
                    Some(&mut local_neg),
                    None,
                    None,
                );
                if !local_neg.is_empty() {
                    crate::compact_sort::sort_by(&mut local_neg, |a, b| {
                        a.0.cmp(&b.0).then(a.1.cmp(&b.1))
                    });
                    for &(_, _, cid) in &local_neg {
                        out.push(DrawOp::ChildCtx(cid));
                    }
                }
                let above_target = if iso == NodeIsolation::Full {
                    Some(&mut local_above)
                } else {
                    pos_above
                };
                collect_subtree_ops(
                    tree,
                    layout,
                    flights,
                    shaders,
                    ctxs,
                    owner_to_clips,
                    clips,
                    plan,
                    child,
                    current_ctx,
                    out,
                    None,
                    &mut local_z0,
                    Some(&mut local_gt0),
                    above_target,
                );
                for z0 in local_z0 {
                    match z0 {
                        Z0Entry::Ctx(cid) => out.push(DrawOp::ChildCtx(cid)),
                        Z0Entry::PositionedAuto(node) => emit_positioned_auto_ops(
                            tree,
                            layout,
                            flights,
                            shaders,
                            ctxs,
                            owner_to_clips,
                            clips,
                            plan,
                            node,
                            current_ctx,
                            out,
                        ),
                    }
                }
                if !local_gt0.is_empty() {
                    crate::compact_sort::sort_by(&mut local_gt0, |a, b| {
                        a.0.cmp(&b.0).then(a.1.cmp(&b.1))
                    });
                    for &(_, _, cid) in &local_gt0 {
                        out.push(DrawOp::ChildCtx(cid));
                    }
                }
                if iso == NodeIsolation::Full && !local_above.is_empty() {
                    crate::compact_sort::sort_by(&mut local_above, |a, b| {
                        a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
                    });
                    for &(_, _, _, cid) in &local_above {
                        out.push(DrawOp::ChildCtx(cid));
                    }
                }
            } else if is_positioned_auto {
                let mut local_z0 = Vec::new();
                collect_subtree_ops(
                    tree,
                    layout,
                    flights,
                    shaders,
                    ctxs,
                    owner_to_clips,
                    clips,
                    plan,
                    child,
                    current_ctx,
                    out,
                    None,
                    &mut local_z0,
                    None,
                    None,
                );
                for z0 in local_z0 {
                    match z0 {
                        Z0Entry::Ctx(cid) => out.push(DrawOp::ChildCtx(cid)),
                        Z0Entry::PositionedAuto(node) => emit_positioned_auto_ops(
                            tree,
                            layout,
                            flights,
                            shaders,
                            ctxs,
                            owner_to_clips,
                            clips,
                            plan,
                            node,
                            current_ctx,
                            out,
                        ),
                    }
                }
            } else {
                collect_subtree_ops(
                    tree,
                    layout,
                    flights,
                    shaders,
                    ctxs,
                    owner_to_clips,
                    clips,
                    plan,
                    child,
                    current_ctx,
                    out,
                    neg_ctxs,
                    pos_z0,
                    pos_gt0,
                    pos_above,
                );
            }
        }
        for _ in 0..shape_clips {
            out.push(DrawOp::PopClip);
        }
        if pushed_clip {
            out.push(DrawOp::PopClip);
        }
        for &shader_id in &child_effects {
            out.push(DrawOp::PopShaderEffect {
                node: child,
                shader_id,
            });
        }
    }
    for &el in plan.at_or_after(child) {
        out.push(DrawOp::LiftedFlight(el));
    }
    for &el in plan.end_of_container(child) {
        out.push(DrawOp::LiftedFlight(el));
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_positioned_auto_ops(
    tree: &TreeTable,
    layout: &LayoutTable,
    flights: &FlightTable,
    shaders: &ShaderTable,
    ctxs: &[StackingCtx],
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    plan: &LiftedFlightPlan,
    node: NodeIdx,
    current_ctx: StackingCtxId,
    out: &mut Vec<DrawOp>,
) {
    let mut unused_z0 = Vec::new();
    emit_node_ops(
        tree,
        layout,
        flights,
        shaders,
        ctxs,
        owner_to_clips,
        clips,
        plan,
        node,
        current_ctx,
        out,
        None,
        &mut unused_z0,
        None,
        None,
        true,
    );
}

#[allow(clippy::too_many_arguments)]
fn collect_subtree_ops(
    tree: &TreeTable,
    layout: &LayoutTable,
    flights: &FlightTable,
    shaders: &ShaderTable,
    ctxs: &[StackingCtx],
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    plan: &LiftedFlightPlan,
    parent: NodeIdx,
    current_ctx: StackingCtxId,
    out: &mut Vec<DrawOp>,
    mut neg_ctxs: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
    pos_z0: &mut Vec<Z0Entry>,
    mut pos_gt0: Option<&mut Vec<(i32, usize, StackingCtxId)>>,
    mut pos_above: Option<&mut Vec<(i32, f32, usize, StackingCtxId)>>,
) {
    let mut child = tree.first_child(parent);
    while child.is_some() {
        let flags = tree.flags(child);
        if !flags.intersects(NodeFlags::ASLEEP) && !flags.intersects(NodeFlags::COLLAPSED) {
            let child_lifted =
                flights.is_surface_lifted(child) || is_overlay_root(tree, layout, child);
            let child_ctx = tree.stacking_ctx(child);
            if flags.contains(NodeFlags::IS_STACKING_CTX) && child_ctx != current_ctx {
                if (!child_lifted || plan.has_hosted_at(child))
                    && let Some(c) = ctxs.get(child_ctx.as_usize()).filter(|c| c.alive)
                {
                    if c.fade_outside == 3 {
                        if let Some(buf) = pos_above.as_deref_mut() {
                            buf.push((c.z_index, c.above_rank, buf.len(), child_ctx));
                        }
                    } else if c.z_index < 0 {
                        if let Some(buf) = neg_ctxs.as_deref_mut() {
                            buf.push((c.z_index, buf.len(), child_ctx));
                        }
                    } else if c.z_index > 0 {
                        if let Some(buf) = pos_gt0.as_deref_mut() {
                            buf.push((c.z_index, buf.len(), child_ctx));
                        }
                    } else {
                        // CSS 2.1 Appendix E Step 8: z-index: 0 and opacity < 1
                        // stacking contexts interleave in tree order with positioned
                        // `z-index: auto` boxes after in-flow non-positioned blocks.
                        pos_z0.push(Z0Entry::Ctx(child_ctx));
                    }
                }
            } else if is_positioned_box(tree, layout, child) {
                if !child_lifted || plan.has_hosted_at(child) {
                    pos_z0.push(Z0Entry::PositionedAuto(child));
                }
                if !child_lifted && !is_leaf_draw_kind(tree.kind(child)) {
                    match node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, child) {
                        NodeIsolation::Full => {}
                        NodeIsolation::ClipAllowsAbove => {
                            if pos_above.is_some() {
                                hoist_escaped_ctxs(
                                    tree,
                                    layout,
                                    flights,
                                    shaders,
                                    ctxs,
                                    owner_to_clips,
                                    clips,
                                    plan,
                                    child,
                                    current_ctx,
                                    None,
                                    None,
                                    pos_above.as_deref_mut(),
                                );
                            }
                        }
                        NodeIsolation::None => {
                            if neg_ctxs.is_some() || pos_gt0.is_some() || pos_above.is_some() {
                                hoist_escaped_ctxs(
                                    tree,
                                    layout,
                                    flights,
                                    shaders,
                                    ctxs,
                                    owner_to_clips,
                                    clips,
                                    plan,
                                    child,
                                    current_ctx,
                                    neg_ctxs.as_deref_mut(),
                                    pos_gt0.as_deref_mut(),
                                    pos_above.as_deref_mut(),
                                );
                            }
                        }
                    }
                }
            } else {
                emit_node_ops(
                    tree,
                    layout,
                    flights,
                    shaders,
                    ctxs,
                    owner_to_clips,
                    clips,
                    plan,
                    child,
                    current_ctx,
                    out,
                    neg_ctxs.as_deref_mut(),
                    pos_z0,
                    pos_gt0.as_deref_mut(),
                    pos_above.as_deref_mut(),
                    false,
                );
            }
        }
        child = tree.next_sibling(child);
    }
}

/// Returns `true` for scene containers and visual leaf nodes (excluding style,
/// paint, constraint, and effect metadata children that do not represent painted siblings).
#[inline]
fn is_paintable_sibling_kind(kind: NodeKind) -> bool {
    !is_leaf_draw_kind(kind)
        || matches!(
            kind,
            NodeKind::Text
                | NodeKind::TextInput
                | NodeKind::Image
                | NodeKind::Video
                | NodeKind::ShaderDrawable
                | NodeKind::Model3d
                | NodeKind::Scene3d
        )
}

fn is_leaf_draw_kind(kind: NodeKind) -> bool {
    matches!(
        kind,
        NodeKind::CssStyle
            | NodeKind::LayoutStyle
            | NodeKind::LayoutParticipant
            | NodeKind::Path
            | NodeKind::Paint
            | NodeKind::PaintColor
            | NodeKind::Gradient
            | NodeKind::GradientStop
            | NodeKind::Feather
            | NodeKind::TrimPath
            | NodeKind::DashPath
            | NodeKind::Dash
            | NodeKind::BoxBorder
            | NodeKind::BoxShadow
            | NodeKind::BoxGradient
            | NodeKind::BoxFilter
            | NodeKind::Clip
            | NodeKind::Text
            | NodeKind::TextInput
            | NodeKind::TextInputText
            | NodeKind::TextInputCursor
            | NodeKind::TextInputSelection
            | NodeKind::TextStyle
            | NodeKind::TextRun
            | NodeKind::TextStyleAxis
            | NodeKind::TextStyleFeature
            | NodeKind::TextDecoration
            | NodeKind::TextCssText
            | NodeKind::TextModifierGroup
            | NodeKind::TextModifierRange
            | NodeKind::Image
            | NodeKind::Video
            | NodeKind::ScrollConstraint
            | NodeKind::ScrollPhysics
            | NodeKind::DraggableConstraint
            | NodeKind::SemanticData
            | NodeKind::FocusData
            | NodeKind::ComponentOrigin
            | NodeKind::ScriptInput
            | NodeKind::ShaderDrawable
            | NodeKind::ShaderEffect
            | NodeKind::ShaderPaint
            | NodeKind::ShaderInput
            | NodeKind::ShaderPass
            | NodeKind::Model3d
            | NodeKind::Scene3d
            | NodeKind::Scene3dEventSlot
            | NodeKind::PropertyTransition
            | NodeKind::LiveStep
            | NodeKind::LiveStepUnit
            | NodeKind::LiveFlight
            | NodeKind::Skin
            | NodeKind::Tendon
            | NodeKind::Weight
            | NodeKind::Constraint
            | NodeKind::PathVertex
    )
}

#[allow(clippy::too_many_arguments)]
#[inline]
fn is_overlay_root(tree: &TreeTable, layout: &LayoutTable, node: NodeIdx) -> bool {
    tree.kind(node) == NodeKind::Box && layout.is_box_overlay(BoxId(tree.payload(node)))
}

fn collect_lifted_node_ops(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    flights: &FlightTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    ctxs: &[StackingCtx],
    owner_to_clips: &NodeMap<Vec<u32>>,
    clips: &[ClipEntry],
    node: NodeIdx,
    out: &mut Vec<DrawOp>,
) {
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
        return;
    }
    let effects = collect_direct_shader_effects(tree, shaders, node);
    let node_filter = filters.active_element_filter_for(
        node,
        tree,
        flights.render_override(node).and_then(|o| o.filter_blur),
    );
    let isolates_opacity = effects.is_empty()
        && node_filter.is_none()
        && node_has_opacity_isolation(tree, layout, transforms, node);
    for &shader_id in effects.iter().rev() {
        out.push(DrawOp::PushShaderEffect { node, shader_id });
    }
    if let Some(filter_id) = node_filter {
        out.push(DrawOp::PushFilter { node, filter_id });
    }
    if isolates_opacity {
        out.push(DrawOp::PushIsolation { node });
    }
    let kind = tree.kind(node);
    let pushed_clip = kind == NodeKind::Box
        && (flags.contains(NodeFlags::CLIPS)
            || flags.contains(NodeFlags::CLIPS_OVERFLOW)
            || layout.box_clips_overflow(BoxId(tree.payload(node))));
    if kind == NodeKind::Box {
        let box_id = BoxId(tree.payload(node));
        if flags.contains(NodeFlags::HAS_BOX_PAINT)
            || !layout.box_paints(box_id).is_empty()
            || layout.press_bg_color(box_id).is_some()
            || filters.awake_filter_for_owner(node, tree).is_some()
        {
            out.push(DrawOp::BoxPaint { node, box_id });
        }
    }
    if pushed_clip {
        out.push(DrawOp::PushClipBox {
            node,
            box_id: BoxId(tree.payload(node)),
        });
    }
    let shape_clips = if owner_to_clips.is_empty() {
        0
    } else {
        push_node_shape_clips(owner_to_clips, clips, tree, node, out)
    };
    match kind {
        NodeKind::Shape => {
            out.push(DrawOp::Shape {
                node,
                shape_id: ShapeId(tree.payload(node)),
            });
        }
        NodeKind::Text => {
            out.push(DrawOp::Text {
                node,
                text_id: TextId(tree.payload(node)),
            });
        }
        NodeKind::TextInput => {
            out.push(DrawOp::TextInput {
                node,
                text_input_id: TextInputId(tree.payload(node)),
            });
        }
        NodeKind::Image => {
            out.push(DrawOp::Image {
                node,
                image_id: ImageId(tree.payload(node)),
            });
        }
        NodeKind::Video => {
            out.push(DrawOp::Video {
                node,
                video_id: VideoId(tree.payload(node)),
            });
        }
        NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout => {
            out.push(DrawOp::Scripted {
                node,
                script_id: ScriptId(tree.payload(node)),
            });
        }
        NodeKind::ShaderDrawable => {
            out.push(DrawOp::Shader {
                node,
                shader_id: ShaderId(tree.payload(node)),
            });
        }
        NodeKind::Model3d => {
            out.push(DrawOp::Model3d {
                node,
                model_id: Model3dId(tree.payload(node)),
            });
        }
        NodeKind::Scene3d => {
            out.push(DrawOp::Scene3d {
                node,
                scene3d_id: Scene3dId(tree.payload(node)),
            });
        }
        _ => {}
    }
    let mut pos_above = Vec::new();
    let owner_is_full = node_isolation_kind(tree, layout, shaders, owner_to_clips, clips, node)
        == NodeIsolation::Full;
    if !is_leaf_draw_kind(kind) {
        let mut neg_ctxs = Vec::new();
        let mut pos_z0 = Vec::new();
        let mut pos_gt0 = Vec::new();
        let empty_plan = LiftedFlightPlan::default();
        let current_ctx = tree.stacking_ctx(node);
        hoist_escaped_ctxs(
            tree,
            layout,
            flights,
            shaders,
            ctxs,
            owner_to_clips,
            clips,
            &empty_plan,
            node,
            current_ctx,
            Some(&mut neg_ctxs),
            None,
            None,
        );
        if !neg_ctxs.is_empty() {
            crate::compact_sort::sort_by(&mut neg_ctxs, |a, b| {
                a.0.cmp(&b.0).then(a.1.cmp(&b.1))
            });
            for &(_, _, cid) in &neg_ctxs {
                out.push(DrawOp::ChildCtx(cid));
            }
        }
        collect_subtree_ops(
            tree,
            layout,
            flights,
            shaders,
            ctxs,
            owner_to_clips,
            clips,
            &empty_plan,
            node,
            current_ctx,
            out,
            None,
            &mut pos_z0,
            Some(&mut pos_gt0),
            Some(&mut pos_above),
        );
        for z0 in pos_z0 {
            match z0 {
                Z0Entry::Ctx(cid) => out.push(DrawOp::ChildCtx(cid)),
                Z0Entry::PositionedAuto(pnode) => emit_positioned_auto_ops(
                    tree,
                    layout,
                    flights,
                    shaders,
                    ctxs,
                    owner_to_clips,
                    clips,
                    &empty_plan,
                    pnode,
                    current_ctx,
                    out,
                ),
            }
        }
        if !pos_gt0.is_empty() {
            crate::compact_sort::sort_by(&mut pos_gt0, |a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
            for &(_, _, cid) in &pos_gt0 {
                out.push(DrawOp::ChildCtx(cid));
            }
        }
        if !pos_above.is_empty() {
            crate::compact_sort::sort_by(&mut pos_above, |a, b| {
                a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2))
            });
            if owner_is_full {
                for &(_, _, _, cid) in &pos_above {
                    out.push(DrawOp::ChildCtx(cid));
                }
            }
        }
    }
    for _ in 0..shape_clips {
        out.push(DrawOp::PopClip);
    }
    if pushed_clip {
        out.push(DrawOp::PopClip);
    }
    if isolates_opacity {
        out.push(DrawOp::PopIsolation { node });
    }
    if let Some(filter_id) = node_filter {
        out.push(DrawOp::PopFilter { node, filter_id });
    }
    if !owner_is_full {
        for &(_, _, _, cid) in &pos_above {
            out.push(DrawOp::ChildCtx(cid));
        }
    }
    for &shader_id in &effects {
        out.push(DrawOp::PopShaderEffect { node, shader_id });
    }
}

/// Premultiplied sRGB ARGB color blend matching CSS Color 4 (`t` in `0.0..=1.0`).
fn premultiplied_color_lerp(from: u32, to: u32, t: f32) -> u32 {
    let f = t.clamp(0.0, 1.0);
    let unpack = |c: u32| -> (f32, f32, f32, f32) {
        let a = ((c >> 24) & 0xFF) as f32 / 255.0;
        let r = ((c >> 16) & 0xFF) as f32 / 255.0;
        let g = ((c >> 8) & 0xFF) as f32 / 255.0;
        let b = (c & 0xFF) as f32 / 255.0;
        (a, r * a, g * a, b * a)
    };
    let (a0, r0, g0, b0) = unpack(from);
    let (a1, r1, g1, b1) = unpack(to);
    let a = a0 + (a1 - a0) * f;
    let (r, g, b) = if a > 1e-6 {
        (
            (r0 + (r1 - r0) * f) / a,
            (g0 + (g1 - g0) * f) / a,
            (b0 + (b1 - b0) * f) / a,
        )
    } else {
        (0.0, 0.0, 0.0)
    };
    let pack = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    (pack(a) << 24) | (pack(r) << 16) | (pack(g) << 8) | pack(b)
}

/// Effective horizontal layout width for aligning a `TextInput` node.
pub(crate) fn text_input_layout_width(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    node: NodeIdx,
) -> f32 {
    let leaf_w = layout.leaf_solved_rect(node).width;
    let parent = tree.parent(node);
    let parent_w =
        if parent.is_some() && parent != NodeIdx::ROOT && tree.kind(parent) == NodeKind::Box {
            layout
                .solved_content_rect(BoxId(tree.payload(parent)))
                .width
        } else {
            0.0
        };
    let fallback_w = transforms
        .width
        .get(node.as_usize())
        .copied()
        .unwrap_or(0.0);
    leaf_w.max(parent_w).max(fallback_w)
}

fn collect_direct_shader_effects(
    tree: &TreeTable,
    shaders: &ShaderTable,
    parent: NodeIdx,
) -> Vec<ShaderId> {
    let mut out = Vec::new();
    let mut c = tree.first_child(parent);
    while c.is_some() {
        if tree.kind(c) == NodeKind::ShaderEffect
            && !tree.flags(c).intersects(NodeFlags::ASLEEP)
            && !tree.flags(c).intersects(NodeFlags::COLLAPSED)
        {
            let sid = ShaderId(tree.payload(c));
            if shaders.is_effect_active(sid) {
                out.push(sid);
            }
        }
        c = tree.next_sibling(c);
    }
    out
}

/// Computes local painted bounds of `owner`'s visible subtree in `owner`'s local coordinate space,
/// expanding beyond `(0, 0, base_w, base_h)` for unclipped overflowing descendants.
fn box_local_paint_bounds_with_shadows(
    tree: &TreeTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    node: NodeIdx,
    cw: f32,
    ch: f32,
) -> (f32, f32, f32, f32) {
    let mut min_x = 0.0f32;
    let mut min_y = 0.0f32;
    let mut max_x = cw.max(0.0);
    let mut max_y = ch.max(0.0);
    if tree.kind(node) == NodeKind::Box {
        let box_id = BoxId(tree.payload(node));
        for &paint_id in layout.box_paints(box_id) {
            let Some(paint) = shapes.paint(paint_id) else {
                continue;
            };
            if !paint.visible {
                continue;
            }
            let spread = paint.shadow_spread.max(0.0);
            let stroke_outset = match paint.kind {
                PaintKind::Stroke {
                    thickness,
                    cap,
                    join,
                    ..
                } => nux_render_api::paint_outset::paint_bounds_outset(
                    Some(&nux_render_api::StrokeParams {
                        thickness: thickness.max(0.0),
                        join,
                        cap,
                        position: nux_render_api::StrokePosition::Center,
                    }),
                    0.0,
                ),
                PaintKind::Fill { .. } => 0.0,
            };
            let (blur, ox, oy) = match paint.feather {
                Some(f) if f.enabled => (f.strength.max(0.0) * 3.0, f.offset_x, f.offset_y),
                _ if spread > 0.0 || stroke_outset > 0.0 => (0.0, 0.0, 0.0),
                _ => continue,
            };
            let expand = spread + blur + stroke_outset;
            min_x = min_x.min(ox - expand);
            min_y = min_y.min(oy - expand);
            max_x = max_x.max(cw.max(0.0) + ox + expand);
            max_y = max_y.max(ch.max(0.0) + oy + expand);
        }
        if layout.focus_ring_color(box_id).is_some() {
            min_x = min_x.min(-2.0);
            min_y = min_y.min(-2.0);
            max_x = max_x.max(cw.max(0.0) + 2.0);
            max_y = max_y.max(ch.max(0.0) + 2.0);
        }
        let press_amount = layout.press_amount(box_id);
        if press_amount > 0.0
            && let Some(ps) = layout.press_scale(box_id)
        {
            let scale = 1.0 + (ps - 1.0) * press_amount;
            if scale > 1.0 {
                let cx = cw.max(0.0) * 0.5;
                let cy = ch.max(0.0) * 0.5;
                min_x = min_x.min(cx + (min_x - cx) * scale);
                min_y = min_y.min(cy + (min_y - cy) * scale);
                max_x = max_x.max(cx + (max_x - cx) * scale);
                max_y = max_y.max(cy + (max_y - cy) * scale);
            }
        }
    }
    (min_x, min_y, max_x, max_y)
}

/// Computes the union of visible painted bounds of `owner` and its unclipped
/// descendants in `owner`'s local coordinate space, including box shadow outsets.
/// Returns `None` if an unclipped descendant's painted bounds cannot be
/// conservatively guaranteed without cropping (or if an ORE-backed shape paint
/// would sample uninitialized output on deferred replay).
#[allow(clippy::too_many_arguments)]
fn compute_subtree_local_painted_bounds(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    shapes: &ShapeTable,
    texts: &TextTable,
    media: &MediaTable,
    videos: &VideoTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    owner: NodeIdx,
    base_w: f32,
    base_h: f32,
    owner_clip_axes: (bool, bool),
    allow_interleaved_ore: bool,
) -> Option<(f32, f32, f32, f32)> {
    let mut bounds =
        box_local_paint_bounds_with_shadows(tree, layout, shapes, owner, base_w, base_h);
    let (owner_clip_x, owner_clip_y) = owner_clip_axes;
    if owner_clip_x && owner_clip_y {
        return Some(bounds);
    }
    let mut inv_owner = Mat2D::default();
    if !transforms.world(owner).invert(&mut inv_owner) {
        return Some(bounds);
    }
    let initial_clip_x = owner_clip_x.then_some((0.0, base_w.max(0.0)));
    let initial_clip_y = owner_clip_y.then_some((0.0, base_h.max(0.0)));

    #[inline]
    fn intersect_interval(a: Option<(f32, f32)>, b: (f32, f32)) -> Option<(f32, f32)> {
        let (b0, b1) = if b.0 <= b.1 { b } else { (b.1, b.0) };
        match a {
            Some((a0, a1)) => Some((a0.max(b0), a1.min(b1))),
            None => Some((b0, b1)),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn visit(
        tree: &TreeTable,
        layout: &LayoutTable,
        transforms: &TransformTable,
        shapes: &ShapeTable,
        texts: &TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        allow_interleaved_ore: bool,
        inv_owner: Mat2D,
        node: NodeIdx,
        clip_x: Option<(f32, f32)>,
        clip_y: Option<(f32, f32)>,
        bounds: &mut (f32, f32, f32, f32),
    ) -> bool {
        let flags = tree.flags(node);
        if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0)) {
            return true;
        }
        let kind = tree.kind(node);
        if matches!(
            kind,
            NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout | NodeKind::TextInput
        ) && tree.node_is_css_visible(node)
            && (clip_x.is_none() || clip_y.is_none())
        {
            // Unclipped scripted drawables and unwrapped TextInput lines can paint outside their owner box.
            return false;
        }
        let mut text_glyph_bounds: Option<(f32, f32, f32, f32)> = None;
        if kind == NodeKind::Text
            && tree.node_is_css_visible(node)
            && (clip_x.is_none() || clip_y.is_none())
        {
            let tid = TextId(tree.payload(node));
            if let Some(t) = texts.text(tid)
                && (!t.modifier_groups.is_empty()
                    || t.styles.iter().any(|&sid| {
                        texts.style(sid).is_some_and(|st| {
                            st.paints.iter().any(|&pid| {
                                shapes.paint(pid).is_some_and(|p| {
                                    p.visible
                                        && (matches!(p.kind, PaintKind::Stroke { .. })
                                            || p.feather.is_some_and(|f| f.enabled))
                                })
                            })
                        })
                    }))
            {
                // Unclipped text with modifiers, strokes, or feathers can paint past its layout rect.
                return false;
            }
            let Some(gb) = text_local_glyph_bounds(texts, tid) else {
                // Dirty or non-finite glyph paths cannot be bounded conservatively.
                return false;
            };
            text_glyph_bounds = gb;
        }
        if kind == NodeKind::Shape && tree.node_is_css_visible(node) {
            let sp_id = shaders.owner_paint_awake(node, tree);
            if !allow_interleaved_ore && sp_id.is_some() {
                // Avoid capturing ORE-backed shapes before deferred ORE passes run.
                return false;
            }
            let shape_id = ShapeId(tree.payload(node));
            if let Some((mut lx0, mut ly0, mut lx1, mut ly1)) =
                shape_local_paint_bounds(shapes, shape_id)
            {
                if let Some(sp) = sp_id
                    && let Some((stroke_pid, thickness)) =
                        shape_shader_paint_stroke_ribbon(shapes, shaders, shape_id, sp)
                    && thickness.is_finite()
                    && thickness > 0.0
                    && let Some(shape) = shapes.shape(shape_id)
                {
                    let (cap, join) = stroke_pid
                        .and_then(|pid| shapes.paint(pid))
                        .map_or(
                            (
                                nux_render_api::StrokeCap::Butt,
                                nux_render_api::StrokeJoin::Miter,
                            ),
                            |p| match p.kind {
                                PaintKind::Stroke { cap, join, .. } => (cap, join),
                                PaintKind::Fill { .. } => (
                                    nux_render_api::StrokeCap::Butt,
                                    nux_render_api::StrokeJoin::Miter,
                                ),
                            },
                        );
                    let stroke_params = nux_render_api::StrokeParams {
                        thickness,
                        join,
                        cap,
                        position: nux_render_api::StrokePosition::Center,
                    };
                    let outset = nux_render_api::paint_outset::paint_bounds_outset(
                        Some(&stroke_params),
                        0.0,
                    );
                    let sb = shape.bounds;
                    lx0 = lx0.min(sb.min_x - outset);
                    ly0 = ly0.min(sb.min_y - outset);
                    lx1 = lx1.max(sb.max_x + outset);
                    ly1 = ly1.max(sb.max_y + outset);
                }
                let rel = inv_owner * transforms.world(node);
                let m = rel.values();
                let mut nmin_x = f32::INFINITY;
                let mut nmin_y = f32::INFINITY;
                let mut nmax_x = f32::NEG_INFINITY;
                let mut nmax_y = f32::NEG_INFINITY;
                for (lx, ly) in [(lx0, ly0), (lx1, ly0), (lx0, ly1), (lx1, ly1)] {
                    let px = m[0] * lx + m[2] * ly + m[4];
                    let py = m[1] * lx + m[3] * ly + m[5];
                    if px.is_finite() && py.is_finite() {
                        nmin_x = nmin_x.min(px);
                        nmin_y = nmin_y.min(py);
                        nmax_x = nmax_x.max(px);
                        nmax_y = nmax_y.max(py);
                    }
                }
                if nmin_x <= nmax_x && nmin_y <= nmax_y {
                    let (cx0, cx1) = match clip_x {
                        Some((lo, hi)) => (nmin_x.max(lo), nmax_x.min(hi)),
                        None => (nmin_x, nmax_x),
                    };
                    let (cy0, cy1) = match clip_y {
                        Some((lo, hi)) => (nmin_y.max(lo), nmax_y.min(hi)),
                        None => (nmin_y, nmax_y),
                    };
                    if cx0 < cx1 && cy0 < cy1 {
                        bounds.0 = bounds.0.min(cx0);
                        bounds.1 = bounds.1.min(cy0);
                        bounds.2 = bounds.2.max(cx1);
                        bounds.3 = bounds.3.max(cy1);
                    }
                }
            }
            let mut ch = tree.first_child(node);
            while ch.is_some() {
                if !visit(
                    tree,
                    layout,
                    transforms,
                    shapes,
                    texts,
                    media,
                    videos,
                    shaders,
                    filters,
                    allow_interleaved_ore,
                    inv_owner,
                    ch,
                    clip_x,
                    clip_y,
                    bounds,
                ) {
                    return false;
                }
                ch = tree.next_sibling(ch);
            }
            return true;
        }
        // Fitted `Image` and `Video` draw transforms (e.g. `ImageFit::Cover`) can
        // extend past their solved layout rect when unclipped; measure the actual
        // transformed media quad so opacity/filter captures do not crop fitted media.
        if matches!(kind, NodeKind::Image | NodeKind::Video) && tree.node_is_css_visible(node) {
            let media_quad = match kind {
                NodeKind::Image => media
                    .draw_transform(ImageId(tree.payload(node)), transforms.world(node))
                    .map(|(img, mat)| (img.width() as f32, img.height() as f32, mat)),
                NodeKind::Video => videos
                    .draw_transform(VideoId(tree.payload(node)), transforms.world(node))
                    .map(|(img, mat)| (img.width() as f32, img.height() as f32, mat)),
                _ => None,
            };
            if let Some((iw, ih, draw_world)) = media_quad
                && iw > 0.0
                && ih > 0.0
            {
                let rel = inv_owner * draw_world;
                let m = rel.values();
                let mut nmin_x = f32::INFINITY;
                let mut nmin_y = f32::INFINITY;
                let mut nmax_x = f32::NEG_INFINITY;
                let mut nmax_y = f32::NEG_INFINITY;
                for (lx, ly) in [(0.0, 0.0), (iw, 0.0), (0.0, ih), (iw, ih)] {
                    let px = m[0] * lx + m[2] * ly + m[4];
                    let py = m[1] * lx + m[3] * ly + m[5];
                    if px.is_finite() && py.is_finite() {
                        nmin_x = nmin_x.min(px);
                        nmin_y = nmin_y.min(py);
                        nmax_x = nmax_x.max(px);
                        nmax_y = nmax_y.max(py);
                    }
                }
                if nmin_x <= nmax_x && nmin_y <= nmax_y {
                    let (cx0, cx1) = match clip_x {
                        Some((lo, hi)) => (nmin_x.max(lo), nmax_x.min(hi)),
                        None => (nmin_x, nmax_x),
                    };
                    let (cy0, cy1) = match clip_y {
                        Some((lo, hi)) => (nmin_y.max(lo), nmax_y.min(hi)),
                        None => (nmin_y, nmax_y),
                    };
                    if cx0 < cx1 && cy0 < cy1 {
                        bounds.0 = bounds.0.min(cx0);
                        bounds.1 = bounds.1.min(cy0);
                        bounds.2 = bounds.2.max(cx1);
                        bounds.3 = bounds.3.max(cy1);
                    }
                }
            }
        }
        let (cw, ch) = match kind {
            NodeKind::Box => {
                let r = layout.solved_rect(BoxId(tree.payload(node)));
                (r.width, r.height)
            }
            NodeKind::Text => {
                let r = layout.leaf_solved_rect(node);
                if r.width > 0.0 || r.height > 0.0 {
                    (r.width, r.height)
                } else if let Some(t) = texts.text(TextId(tree.payload(node))) {
                    (t.width.max(0.0), t.height.max(0.0))
                } else {
                    (0.0, 0.0)
                }
            }
            NodeKind::Image | NodeKind::Video | NodeKind::TextInput | NodeKind::ScriptedLayout => {
                let r = layout.leaf_solved_rect(node);
                if r.width > 0.0 || r.height > 0.0 {
                    (r.width, r.height)
                } else {
                    let ni = node.as_usize();
                    (
                        transforms.width.get(ni).copied().unwrap_or(0.0),
                        transforms.height.get(ni).copied().unwrap_or(0.0),
                    )
                }
            }
            NodeKind::ShaderDrawable | NodeKind::Model3d => {
                shader_node_dimensions(tree, layout, transforms, node)
            }
            NodeKind::Scene3d => {
                crate::scene3d::resolve_scene3d_dimensions(tree, layout, transforms, node)
            }
            _ => (0.0, 0.0),
        };
        let rel = inv_owner * transforms.world(node);
        let m = rel.values();
        let node_filter_pad = filters
            .active_element_filter_for(node, tree, None)
            .and_then(|fid| filters.entry(fid))
            .map(|e| e.element_halo_outset_pt(None));
        let effect_pad: f32 = collect_direct_shader_effects(tree, shaders, node)
            .into_iter()
            .map(|sid| shaders.effect_sample_offset(sid).max(0.0))
            .sum();
        let node_halo_pad = match (node_filter_pad, effect_pad > 0.0) {
            (Some((l, t, r, b)), true) => {
                Some((l + effect_pad, t + effect_pad, r + effect_pad, b + effect_pad))
            }
            (Some(pad), false) => Some(pad),
            (None, true) => Some((effect_pad, effect_pad, effect_pad, effect_pad)),
            (None, false) => None,
        };
        let mut sub_bounds = (
            f32::INFINITY,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::NEG_INFINITY,
        );
        let dst_bounds: &mut (f32, f32, f32, f32) = if node_halo_pad.is_some() {
            &mut sub_bounds
        } else {
            bounds
        };
        if tree.node_is_css_visible(node) && ((cw > 0.0 && ch > 0.0) || text_glyph_bounds.is_some())
        {
            let (mut lx0, mut ly0, mut lx1, mut ly1) = if cw > 0.0 && ch > 0.0 {
                box_local_paint_bounds_with_shadows(tree, layout, shapes, node, cw, ch)
            } else {
                (
                    f32::INFINITY,
                    f32::INFINITY,
                    f32::NEG_INFINITY,
                    f32::NEG_INFINITY,
                )
            };
            if let Some((gx0, gy0, gx1, gy1)) = text_glyph_bounds {
                lx0 = lx0.min(gx0);
                ly0 = ly0.min(gy0);
                lx1 = lx1.max(gx1);
                ly1 = ly1.max(gy1);
            }
            let mut nmin_x = f32::INFINITY;
            let mut nmin_y = f32::INFINITY;
            let mut nmax_x = f32::NEG_INFINITY;
            let mut nmax_y = f32::NEG_INFINITY;
            for (lx, ly) in [(lx0, ly0), (lx1, ly0), (lx0, ly1), (lx1, ly1)] {
                let px = m[0] * lx + m[2] * ly + m[4];
                let py = m[1] * lx + m[3] * ly + m[5];
                if px.is_finite() && py.is_finite() {
                    nmin_x = nmin_x.min(px);
                    nmin_y = nmin_y.min(py);
                    nmax_x = nmax_x.max(px);
                    nmax_y = nmax_y.max(py);
                }
            }
            if nmin_x <= nmax_x && nmin_y <= nmax_y {
                let (cx0, cx1) = match clip_x {
                    Some((lo, hi)) => (nmin_x.max(lo), nmax_x.min(hi)),
                    None => (nmin_x, nmax_x),
                };
                let (cy0, cy1) = match clip_y {
                    Some((lo, hi)) => (nmin_y.max(lo), nmax_y.min(hi)),
                    None => (nmin_y, nmax_y),
                };
                if cx0 < cx1 && cy0 < cy1 {
                    dst_bounds.0 = dst_bounds.0.min(cx0);
                    dst_bounds.1 = dst_bounds.1.min(cy0);
                    dst_bounds.2 = dst_bounds.2.max(cx1);
                    dst_bounds.3 = dst_bounds.3.max(cy1);
                }
            }
        }
        let (dcx, dcy) = box_clip_axes(tree, layout, node);
        if !(dcx && dcy) {
            let mut next_clip_x = clip_x;
            let mut next_clip_y = clip_y;
            if (dcx || dcy) && m[1].abs() <= 1e-5 && m[2].abs() <= 1e-5 {
                let bx0 = m[4];
                let bx1 = m[0] * cw.max(0.0) + m[4];
                let by0 = m[5];
                let by1 = m[3] * ch.max(0.0) + m[5];
                if dcx && bx0.is_finite() && bx1.is_finite() {
                    next_clip_x = intersect_interval(next_clip_x, (bx0, bx1));
                }
                if dcy && by0.is_finite() && by1.is_finite() {
                    next_clip_y = intersect_interval(next_clip_y, (by0, by1));
                }
            }
            let empty_clip = next_clip_x.is_some_and(|(lo, hi)| lo >= hi)
                || next_clip_y.is_some_and(|(lo, hi)| lo >= hi);
            if !empty_clip {
                let mut child = tree.first_child(node);
                while child.is_some() {
                    if !visit(
                        tree,
                        layout,
                        transforms,
                        shapes,
                        texts,
                        media,
                        videos,
                        shaders,
                        filters,
                        allow_interleaved_ore,
                        inv_owner,
                        child,
                        next_clip_x,
                        next_clip_y,
                        dst_bounds,
                    ) {
                        return false;
                    }
                    child = tree.next_sibling(child);
                }
            }
        }
        if let Some((pl, pt, pr, pb)) = node_halo_pad
            && sub_bounds.0 <= sub_bounds.2
            && sub_bounds.1 <= sub_bounds.3
        {
            // Transform the local padding box `[-pl..+pr] x [-pt..+pb]` through
            // `rel`'s linear part `m[0..4]` into owner-local axis-aligned extents
            // (exact Minkowski sum under rotation, shear, and scale) so rotated or
            // skewed filter and shader-effect halos are never clipped.
            let pad_min_x = (-pl * m[0]).min(pr * m[0]) + (-pt * m[2]).min(pb * m[2]);
            let pad_max_x = (-pl * m[0]).max(pr * m[0]) + (-pt * m[2]).max(pb * m[2]);
            let pad_min_y = (-pl * m[1]).min(pr * m[1]) + (-pt * m[3]).min(pb * m[3]);
            let pad_max_y = (-pl * m[1]).max(pr * m[1]) + (-pt * m[3]).max(pb * m[3]);
            if pad_min_x.is_finite()
                && pad_max_x.is_finite()
                && pad_min_y.is_finite()
                && pad_max_y.is_finite()
            {
                let sx0 = sub_bounds.0 + pad_min_x;
                let sy0 = sub_bounds.1 + pad_min_y;
                let sx1 = sub_bounds.2 + pad_max_x;
                let sy1 = sub_bounds.3 + pad_max_y;
                let (cx0, cx1) = match clip_x {
                    Some((lo, hi)) => (sx0.max(lo), sx1.min(hi)),
                    None => (sx0, sx1),
                };
                let (cy0, cy1) = match clip_y {
                    Some((lo, hi)) => (sy0.max(lo), sy1.min(hi)),
                    None => (sy0, sy1),
                };
                if cx0 < cx1 && cy0 < cy1 {
                    bounds.0 = bounds.0.min(cx0);
                    bounds.1 = bounds.1.min(cy0);
                    bounds.2 = bounds.2.max(cx1);
                    bounds.3 = bounds.3.max(cy1);
                }
            }
        }
        true
    }
    let mut child = tree.first_child(owner);
    while child.is_some() {
        if !visit(
            tree,
            layout,
            transforms,
            shapes,
            texts,
            media,
            videos,
            shaders,
            filters,
            allow_interleaved_ore,
            inv_owner,
            child,
            initial_clip_x,
            initial_clip_y,
            &mut bounds,
        ) {
            return None;
        }
        child = tree.next_sibling(child);
    }
    Some(bounds)
}

fn shader_node_dimensions(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    node: NodeIdx,
) -> (f32, f32) {
    if tree.kind(node) == NodeKind::Box {
        let r = layout.solved_rect(BoxId(tree.payload(node)));
        if r.width > 0.0 && r.height > 0.0 {
            return (r.width, r.height);
        }
    }
    let leaf = layout.leaf_solved_rect(node);
    if leaf.width > 0.0 && leaf.height > 0.0 {
        return (leaf.width, leaf.height);
    }
    let parent = tree.parent(node);
    if parent.is_some() && parent != NodeIdx::ROOT && tree.kind(parent) == NodeKind::Box {
        let pr = layout.solved_rect(BoxId(tree.payload(parent)));
        if pr.width > 0.0 && pr.height > 0.0 {
            return (pr.width, pr.height);
        }
        let pw = transforms
            .width
            .get(parent.as_usize())
            .copied()
            .unwrap_or(0.0);
        let ph = transforms
            .height
            .get(parent.as_usize())
            .copied()
            .unwrap_or(0.0);
        if pw > 0.0 && ph > 0.0 {
            return (pw, ph);
        }
    }
    let w = transforms
        .width
        .get(node.as_usize())
        .copied()
        .unwrap_or(0.0);
    let h = transforms
        .height
        .get(node.as_usize())
        .copied()
        .unwrap_or(0.0);
    (w, h)
}

/// Draws `img`'s active top-left sub-rectangle `[0..active_w, 0..active_h]`
/// onto `[0..logical_w, 0..logical_h]` in `world` space.
///
/// When `active_w >= img.width()` and `active_h >= img.height()` (exact backing),
/// delegates directly to `Renderer::draw_image`.
///
/// When the backing texture is larger than the active sub-region (capacity reuse
/// or bucketed isolation targets), draws a 3x3 grid mesh via `draw_image_mesh`
/// spanning `[0..logical_w, 0..logical_h]` whose UVs map linearly across
/// `[0..active - 0.5]` and clamp at `(active - 0.5) / backing` over the trailing
/// half-texel. This reproduces exact `CLAMP_TO_EDGE` filtering at the active
/// boundary with zero transparent padding bleed and zero outward fringe.
#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_subrect_image(
    factory: &mut dyn Factory,
    renderer: &mut dyn Renderer,
    img: &dyn RenderImage,
    active_w: u32,
    active_h: u32,
    logical_w: f32,
    logical_h: f32,
    world: Mat2D,
    opacity: f32,
) {
    draw_subrect_image_with_clip_cache(
        factory, renderer, img, active_w, active_h, logical_w, logical_h, world, opacity, None,
    );
}

#[allow(clippy::too_many_arguments)]
fn draw_subrect_image_with_clip_cache(
    factory: &mut dyn Factory,
    renderer: &mut dyn Renderer,
    img: &dyn RenderImage,
    active_w: u32,
    active_h: u32,
    logical_w: f32,
    logical_h: f32,
    world: Mat2D,
    opacity: f32,
    static_path_cache: Option<&mut StaticPathCache>,
) {
    let backing_w = img.width().max(1);
    let backing_h = img.height().max(1);
    let act_w = active_w.min(backing_w).max(1);
    let act_h = active_h.min(backing_h).max(1);
    if act_w >= backing_w && act_h >= backing_h {
        let sx = logical_w / backing_w as f32;
        let sy = logical_h / backing_h as f32;
        #[allow(clippy::arithmetic_side_effects)]
        let xform = world * Mat2D::from_scale(sx, sy);
        renderer.save();
        renderer.transform(RenderMat2D(*xform.values()));
        renderer.draw_image(
            Some(img),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            opacity,
        );
        renderer.restore();
        return;
    }

    let aw = act_w as f32;
    let ah = act_h as f32;
    let bw = backing_w as f32;
    let bh = backing_h as f32;

    // Build a 4x4 clamped-UV mesh expanded by a generous constant-UV outer skirt
    // and clip it to the exact logical rect `[0..logical_w, 0..logical_h]` via
    // Rive's analytic path clip (`clipPathImplSource` / `midpointFanPatches`) so
    // rotated, sheared, scaled-ancestor-captured, and fractionally positioned
    // composites retain identical sub-pixel antialiased edge & corner coverage to
    // exact-size `draw_image` while clamping bilinear UVs strictly to
    // `[0.5 / backing, (active - 0.5) / backing]`.
    // Because the skirt carries constant edge UVs (`u_lo`/`u_hi`, `v_lo`/`v_hi`)
    // and is clipped to `[0..logical_w, 0..logical_h]`, sizing it with
    // `max(4.0 / world_scale, logical * 0.25, 4.0)` guarantees full AA fringe
    // coverage even inside a highly scaled ancestor's offscreen capture whose
    // `capture_xform` cancels the ancestor scale.
    let m = world.values();
    let world_scale_x = m[0].hypot(m[1]).max(1e-3);
    let world_scale_y = m[2].hypot(m[3]).max(1e-3);
    let skirt_x = (4.0 / world_scale_x).max(logical_w * 0.25).max(4.0);
    let skirt_y = (4.0 / world_scale_y).max(logical_h * 0.25).max(4.0);

    let x_lo = logical_w * (0.5 / aw).min(0.5);
    let x_hi = logical_w * ((aw - 0.5).max(0.5) / aw).min(1.0);
    let u_lo = (0.5 / bw).min(1.0);
    let u_hi = ((aw - 0.5).max(0.5) / bw).min(1.0);
    let xs = [-skirt_x, x_lo, x_hi, logical_w + skirt_x];
    let us = [u_lo, u_lo, u_hi, u_hi];

    let y_lo = logical_h * (0.5 / ah).min(0.5);
    let y_hi = logical_h * ((ah - 0.5).max(0.5) / ah).min(1.0);
    let v_lo = (0.5 / bh).min(1.0);
    let v_hi = ((ah - 0.5).max(0.5) / bh).min(1.0);
    let ys = [-skirt_y, y_lo, y_hi, logical_h + skirt_y];
    let vs = [v_lo, v_lo, v_hi, v_hi];

    let mut pos_bytes = [0u8; 16 * 2 * 4];
    let mut uv_bytes = [0u8; 16 * 2 * 4];
    let mut off = 0usize;
    for (&y, &v) in ys.iter().zip(vs.iter()) {
        for (&x, &u) in xs.iter().zip(us.iter()) {
            let xb = x.to_ne_bytes();
            let yb = y.to_ne_bytes();
            let ub = u.to_ne_bytes();
            let vb = v.to_ne_bytes();
            if let Some(dst) = pos_bytes.get_mut(off..off.saturating_add(4)) {
                dst.copy_from_slice(&xb);
            }
            if let Some(dst) = pos_bytes.get_mut(off.saturating_add(4)..off.saturating_add(8)) {
                dst.copy_from_slice(&yb);
            }
            if let Some(dst) = uv_bytes.get_mut(off..off.saturating_add(4)) {
                dst.copy_from_slice(&ub);
            }
            if let Some(dst) = uv_bytes.get_mut(off.saturating_add(4)..off.saturating_add(8)) {
                dst.copy_from_slice(&vb);
            }
            off = off.saturating_add(8);
        }
    }
    let mut idx_bytes = [0u8; 54 * 2];
    let mut ioff = 0usize;
    for r in 0u16..3 {
        for c in 0u16..3 {
            let tl = r.saturating_mul(4).saturating_add(c);
            let tr = tl.saturating_add(1);
            let bl = tl.saturating_add(4);
            let br = bl.saturating_add(1);
            for idx in [tl, tr, br, tl, br, bl] {
                if let Some(dst) = idx_bytes.get_mut(ioff..ioff.saturating_add(2)) {
                    dst.copy_from_slice(&idx.to_ne_bytes());
                }
                ioff = ioff.saturating_add(2);
            }
        }
    }

    let mut vbuf = factory.make_render_buffer(
        RenderBufferType::Vertex,
        RenderBufferFlags::MappedOnceAtInitialization,
        pos_bytes.len(),
    );
    {
        let mapped = vbuf.map_mut();
        if let Some(dst) = mapped.get_mut(..pos_bytes.len()) {
            dst.copy_from_slice(&pos_bytes);
        }
    }
    vbuf.unmap();

    let mut uvbuf = factory.make_render_buffer(
        RenderBufferType::Vertex,
        RenderBufferFlags::MappedOnceAtInitialization,
        uv_bytes.len(),
    );
    {
        let mapped = uvbuf.map_mut();
        if let Some(dst) = mapped.get_mut(..uv_bytes.len()) {
            dst.copy_from_slice(&uv_bytes);
        }
    }
    uvbuf.unmap();

    let mut ibuf = factory.make_render_buffer(
        RenderBufferType::Index,
        RenderBufferFlags::MappedOnceAtInitialization,
        idx_bytes.len(),
    );
    {
        let mapped = ibuf.map_mut();
        if let Some(dst) = mapped.get_mut(..idx_bytes.len()) {
            dst.copy_from_slice(&idx_bytes);
        }
    }
    ibuf.unmap();

    // Always include a collinear edge midpoint so Rive takes `clipPathImplSource`
    // (`midpointFanPatches` winding coverage) rather than `clipRectImplSource`
    // (`min(edge_x, edge_y)` SDF), matching exact-size `draw_image()` corner
    // antialiasing on rotated, sheared, AND fractionally translated rectangles.
    let owned_clip;
    let clip_rp: &dyn RenderPath = if let Some(cache) = static_path_cache
        && let Some(cached) = cache.get_or_build_subrect_mesh_clip(factory, logical_w, logical_h)
    {
        cached
    } else {
        let mut clip_raw = RawPath::default();
        clip_raw.move_to(0.0, 0.0);
        clip_raw.line_to(logical_w * 0.5, 0.0);
        clip_raw.line_to(logical_w, 0.0);
        clip_raw.line_to(logical_w, logical_h);
        clip_raw.line_to(0.0, logical_h);
        clip_raw.close();
        owned_clip = make_nonzero_render_path(factory, &clip_raw);
        owned_clip.as_ref()
    };

    renderer.save();
    renderer.transform(RenderMat2D(*world.values()));
    renderer.clip_path(clip_rp);
    renderer.draw_image_mesh(
        Some(img),
        ImageSampler::LINEAR_CLAMP,
        Some(vbuf.as_ref()),
        Some(uvbuf.as_ref()),
        Some(ibuf.as_ref()),
        16,
        54,
        BlendMode::SrcOver,
        opacity,
    );
    renderer.restore();
}

/// Composites a captured offscreen canvas onto `renderer` with `capture.opacity`,
/// sampling strictly `[0..active_w, 0..active_h]` when `active_px` is smaller than
/// `canvas`'s backing texture dimensions.
fn composite_captured_canvas_subrect(
    capture: &ActiveOffscreenCapture,
    canvas: &RenderCanvasHandle,
    active_px: Option<(u32, u32)>,
    renderer: &mut dyn Renderer,
    factory: &mut dyn Factory,
    static_path_cache: &mut StaticPathCache,
) {
    let img = capture
        .host
        .as_ref()
        .and_then(|h| h.borrow_mut().content_canvas_image(canvas))
        .unwrap_or_else(|| canvas.borrow().render_image());
    if let Some((active_w, active_h)) = active_px {
        draw_subrect_image_with_clip_cache(
            factory,
            renderer,
            img.as_ref(),
            active_w,
            active_h,
            capture.width,
            capture.height,
            capture.world,
            capture.opacity,
            Some(static_path_cache),
        );
        return;
    }
    let iw = img.width().max(1) as f32;
    let ih = img.height().max(1) as f32;
    let sx = capture.width / iw;
    let sy = capture.height / ih;
    renderer.save();
    renderer.transform(RenderMat2D(
        *(capture.world * Mat2D::from_scale(sx, sy)).values(),
    ));
    renderer.draw_image(
        Some(img.as_ref()),
        ImageSampler::LINEAR_CLAMP,
        BlendMode::SrcOver,
        capture.opacity,
    );
    renderer.restore();
}

/// Composites a captured offscreen canvas onto `renderer` with `capture.opacity`.
fn composite_captured_canvas(
    capture: &ActiveOffscreenCapture,
    canvas: &RenderCanvasHandle,
    renderer: &mut dyn Renderer,
    factory: &mut dyn Factory,
    static_path_cache: &mut StaticPathCache,
) {
    composite_captured_canvas_subrect(
        capture,
        canvas,
        capture.bucket_clip_px,
        renderer,
        factory,
        static_path_cache,
    );
}

/// Resolves whether a `Shape` with an awake `ShaderPaint` draws as a stroke
/// ribbon, returning `(selected_stroke_paint, thickness)` when it does.
/// Shared by `DrawOp::Shape`, `compute_subtree_local_painted_bounds`, and
/// `subtree_needs_opacity_isolation` so draw, overlap, and capture bounds agree.
fn shape_shader_paint_stroke_ribbon(
    shapes: &ShapeTable,
    shaders: &ShaderTable,
    shape_id: ShapeId,
    sp_id: ShaderId,
) -> Option<(Option<PaintId>, f32)> {
    let shape = shapes.shape(shape_id)?;
    let mut selected_stroke: Option<(PaintId, f32)> = None;
    let mut selected_stroke_visible = false;
    let mut has_fill_paint = false;
    for &paint_id in &shape.paints {
        if let Some(paint) = shapes.paint(paint_id) {
            match paint.kind {
                PaintKind::Fill { .. } => has_fill_paint = true,
                PaintKind::Stroke { thickness, .. } => {
                    if selected_stroke.is_none() || (paint.visible && !selected_stroke_visible) {
                        selected_stroke = Some((paint_id, thickness));
                        selected_stroke_visible = paint.visible;
                    }
                }
            }
        }
    }
    let use_stroke_ribbon =
        shaders.paint_uses_stroke_uv(sp_id) || (selected_stroke.is_some() && !has_fill_paint);
    if !use_stroke_ribbon {
        return None;
    }
    let thickness = selected_stroke.map_or(2.0, |(_, authored)| authored);
    Some((selected_stroke.map(|(pid, _)| pid), thickness))
}

/// Local-space conservative painted bounds of a `NodeKind::Shape`, including
/// stroke thickness (with miter/join headroom) and outer feather offsets/outset.
fn shape_local_paint_bounds(
    shapes: &ShapeTable,
    shape_id: ShapeId,
) -> Option<(f32, f32, f32, f32)> {
    let shape = shapes.shape(shape_id)?;
    let b = shape.bounds;
    if !b.min_x.is_finite()
        || !b.min_y.is_finite()
        || !b.max_x.is_finite()
        || !b.max_y.is_finite()
        || b.min_x > b.max_x
        || b.min_y > b.max_y
    {
        return None;
    }
    let mut min_x = b.min_x;
    let mut min_y = b.min_y;
    let mut max_x = b.max_x;
    let mut max_y = b.max_y;
    for &pid in &shape.paints {
        let Some(p) = shapes.paint(pid) else {
            continue;
        };
        if !p.visible {
            continue;
        }
        let stroke_params = match p.kind {
            PaintKind::Stroke {
                thickness,
                cap,
                join,
                ..
            } => Some(nux_render_api::StrokeParams {
                thickness: thickness.max(0.0),
                join,
                cap,
                position: nux_render_api::StrokePosition::Center,
            }),
            PaintKind::Fill { .. } => None,
        };
        let (fx, fy, feather_strength) = match p.feather {
            Some(f) if f.enabled => (f.offset_x, f.offset_y, f.strength.max(0.0)),
            _ => (0.0, 0.0, 0.0),
        };
        let outset = nux_render_api::paint_outset::paint_bounds_outset(
            stroke_params.as_ref(),
            feather_strength,
        );
        min_x = min_x.min(b.min_x + fx - outset);
        min_y = min_y.min(b.min_y + fy - outset);
        max_x = max_x.max(b.max_x + fx + outset);
        max_y = max_y.max(b.max_y + fy + outset);
    }
    Some((min_x, min_y, max_x, max_y))
}

/// Actual local-space glyph outline AABB across all built `render_styles` of
/// `text_id`. Returns `None` when glyph paths are still dirty or non-finite so
/// callers fall back conservatively, `Some(None)` when the text has zero glyphs,
/// and `Some(Some((min_x, min_y, max_x, max_y)))` otherwise.
fn text_local_glyph_bounds(
    texts: &TextTable,
    text_id: TextId,
) -> Option<Option<(f32, f32, f32, f32)>> {
    let t = texts.text(text_id)?;
    if t.is_paths_dirty() {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut found_any = false;
    for rs in &t.render_styles {
        if !rs.has_glyphs || rs.raw.empty() {
            continue;
        }
        let b = rs.raw.bounds();
        if !b.min_x.is_finite()
            || !b.min_y.is_finite()
            || !b.max_x.is_finite()
            || !b.max_y.is_finite()
        {
            return None;
        }
        min_x = min_x.min(b.min_x);
        min_y = min_y.min(b.min_y);
        max_x = max_x.max(b.max_x);
        max_y = max_y.max(b.max_y);
        found_any = true;
    }
    Some(found_any.then_some((min_x, min_y, max_x, max_y)))
}

/// Clamps `local_bounds` in `owner`'s local space to the visible root viewport
/// (expanded by `pad` so filter/shader taps near the screen edge stay valid).
/// When the root artboard has zero dimensions (common in synthetic unit tests),
/// returns `local_bounds` unchanged.
fn clamp_bounds_to_viewport(
    transforms: &TransformTable,
    owner: NodeIdx,
    local_bounds: (f32, f32, f32, f32),
    pad: f32,
) -> Option<(f32, f32, f32, f32)> {
    let vw = transforms
        .width
        .get(NodeIdx::ROOT.as_usize())
        .copied()
        .unwrap_or(0.0);
    let vh = transforms
        .height
        .get(NodeIdx::ROOT.as_usize())
        .copied()
        .unwrap_or(0.0);
    if vw <= 0.0 || vh <= 0.0 {
        return Some(local_bounds);
    }
    let mut inv_owner = Mat2D::default();
    if !transforms.world(owner).invert(&mut inv_owner) {
        return Some(local_bounds);
    }
    let m = inv_owner.values();
    let mut vmin_x = f32::INFINITY;
    let mut vmin_y = f32::INFINITY;
    let mut vmax_x = f32::NEG_INFINITY;
    let mut vmax_y = f32::NEG_INFINITY;
    for (vx, vy) in [(0.0, 0.0), (vw, 0.0), (0.0, vh), (vw, vh)] {
        let lx = m[0] * vx + m[2] * vy + m[4];
        let ly = m[1] * vx + m[3] * vy + m[5];
        if lx.is_finite() && ly.is_finite() {
            vmin_x = vmin_x.min(lx);
            vmin_y = vmin_y.min(ly);
            vmax_x = vmax_x.max(lx);
            vmax_y = vmax_y.max(ly);
        }
    }
    if vmin_x > vmax_x || vmin_y > vmax_y {
        return Some(local_bounds);
    }
    // Apply halo padding in owner-local space after inverse-transforming viewport corners
    // so scaled owners keep the full local halo outside the screen edge.
    let p = pad.max(0.0);
    vmin_x -= p;
    vmin_y -= p;
    vmax_x += p;
    vmax_y += p;
    let cx0 = local_bounds.0.max(vmin_x);
    let cy0 = local_bounds.1.max(vmin_y);
    let cx1 = local_bounds.2.min(vmax_x);
    let cy1 = local_bounds.3.min(vmax_y);
    if cx0 < cx1 && cy0 < cy1 {
        Some((cx0, cy0, cx1, cy1))
    } else {
        None
    }
}

fn compute_clip_box_geometry(
    layout: &LayoutTable,
    box_id: BoxId,
) -> (Aabb, Radii, (bool, bool)) {
    let clip_axes = layout.box_overflow_axes(box_id);
    let axes = if clip_axes.0 || clip_axes.1 {
        clip_axes
    } else {
        (true, true)
    };
    let border = layout.solved_border(box_id);
    let radii = layout.box_radii(box_id);
    let (clip_box, inner) = if layout.clips_to_content_box(box_id) {
        let pad = layout.solved_padding(box_id);
        let inset = [
            border[0] + pad[0],
            border[1] + pad[1],
            border[2] + pad[2],
            border[3] + pad[3],
        ];
        (layout.box_content_box(box_id), inner_radii(radii, inset))
    } else {
        (layout.box_padding_box(box_id), inner_radii(radii, border))
    };
    (clip_box, inner, axes)
}

struct ElementFilterCaptureGeometry {
    min_x: f32,
    min_y: f32,
    w: f32,
    h: f32,
    world: Mat2D,
    exact_w: u32,
    exact_h: u32,
    sx: f32,
    sy: f32,
}

#[allow(clippy::too_many_arguments)]
fn finalize_element_filter_capture_geometry(
    transforms: &TransformTable,
    node: NodeIdx,
    entry: &crate::filter::BoxFilterEntry,
    raw_local_bounds: Option<(f32, f32, f32, f32)>,
    dpi: f32,
    max_dim: u32,
    flight_blur: Option<f32>,
    inside_active_capture: bool,
) -> Option<ElementFilterCaptureGeometry> {
    let (pad_l, pad_t, pad_r, pad_b) = entry.element_halo_outset_pt(flight_blur);
    let max_pad = pad_l.max(pad_t).max(pad_r).max(pad_b);
    let padded_bounds =
        raw_local_bounds.map(|(x0, y0, x1, y1)| (x0 - pad_l, y0 - pad_t, x1 + pad_r, y1 + pad_b));
    let final_bounds = if inside_active_capture {
        padded_bounds
    } else {
        padded_bounds.and_then(|b| clamp_bounds_to_viewport(transforms, node, b, max_pad))
    };
    let (min_x, min_y, max_x, max_y) = final_bounds?;
    let w = (max_x - min_x).max(0.0);
    let h = (max_y - min_y).max(0.0);
    if !min_x.is_finite()
        || !min_y.is_finite()
        || !w.is_finite()
        || !h.is_finite()
        || w <= 0.0
        || h <= 0.0
    {
        return None;
    }
    #[allow(clippy::arithmetic_side_effects)]
    let world = transforms.world(node) * Mat2D::from_translate(min_x, min_y);
    let mut est_w = (w * dpi).ceil();
    let mut est_h = (h * dpi).ceil();
    let longest = est_w.max(est_h);
    if longest > max_dim as f32 {
        let fit = max_dim as f32 / longest;
        est_w = (est_w * fit).floor();
        est_h = (est_h * fit).floor();
    }
    let exact_w = est_w.max(1.0).min(max_dim as f32) as u32;
    let exact_h = est_h.max(1.0).min(max_dim as f32) as u32;
    let sx = exact_w as f32 / w;
    let sy = exact_h as f32 / h;
    Some(ElementFilterCaptureGeometry {
        min_x,
        min_y,
        w,
        h,
        world,
        exact_w,
        exact_h,
        sx,
        sy,
    })
}

#[allow(clippy::too_many_arguments)]
fn compute_element_filter_capture_geometry(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    shapes: &ShapeTable,
    texts: &TextTable,
    media: &MediaTable,
    videos: &VideoTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    node: NodeIdx,
    entry: &crate::filter::BoxFilterEntry,
    base_w: f32,
    base_h: f32,
    dpi: f32,
    max_dim: u32,
    flight_blur: Option<f32>,
    inside_active_capture: bool,
    supports_interleaved: bool,
) -> Option<ElementFilterCaptureGeometry> {
    let owner_clip_axes = box_clip_axes(tree, layout, node);
    let raw_bounds = compute_subtree_local_painted_bounds(
        tree,
        layout,
        transforms,
        shapes,
        texts,
        media,
        videos,
        shaders,
        filters,
        node,
        base_w,
        base_h,
        owner_clip_axes,
        supports_interleaved,
    );
    finalize_element_filter_capture_geometry(
        transforms,
        node,
        entry,
        raw_bounds,
        dpi,
        max_dim,
        flight_blur,
        inside_active_capture,
    )
}

/// Computes owner-local painted bounds for an eligible pure static leaf `<image>`
/// using only pure local transforms (`owner_to_img`, `combined_img_local`, and
/// optional 1-level wrapper `rel_wrapper`) — never `inv(owner_world) * draw_world` —
/// so unclipped filtered images produce bit-identical capture bounds and reuse
/// their cached filtered textures across arbitrary rotations.
#[allow(clippy::too_many_arguments)]
fn compute_static_leaf_image_local_bounds(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    shapes: &ShapeTable,
    owner: NodeIdx,
    image_node: NodeIdx,
    image_dims: (u32, u32),
    owner_to_img: Mat2D,
    combined_img_local: Mat2D,
    base_w: f32,
    base_h: f32,
) -> Option<(f32, f32, f32, f32)> {
    #[inline]
    fn intersect_interval(a: Option<(f32, f32)>, b: (f32, f32)) -> Option<(f32, f32)> {
        let (b0, b1) = if b.0 <= b.1 { b } else { (b.1, b.0) };
        match a {
            Some((a0, a1)) => Some((a0.max(b0), a1.min(b1))),
            None => Some((b0, b1)),
        }
    }

    #[inline]
    #[allow(clippy::too_many_arguments)]
    fn union_transformed_rect(
        mat: Mat2D,
        lx0: f32,
        ly0: f32,
        lx1: f32,
        ly1: f32,
        clip_x: Option<(f32, f32)>,
        clip_y: Option<(f32, f32)>,
        bounds: &mut (f32, f32, f32, f32),
    ) {
        let m = mat.values();
        let mut nmin_x = f32::INFINITY;
        let mut nmin_y = f32::INFINITY;
        let mut nmax_x = f32::NEG_INFINITY;
        let mut nmax_y = f32::NEG_INFINITY;
        for (lx, ly) in [(lx0, ly0), (lx1, ly0), (lx0, ly1), (lx1, ly1)] {
            let px = m[0] * lx + m[2] * ly + m[4];
            let py = m[1] * lx + m[3] * ly + m[5];
            if px.is_finite() && py.is_finite() {
                nmin_x = nmin_x.min(px);
                nmin_y = nmin_y.min(py);
                nmax_x = nmax_x.max(px);
                nmax_y = nmax_y.max(py);
            }
        }
        if nmin_x <= nmax_x && nmin_y <= nmax_y {
            let (cx0, cx1) = match clip_x {
                Some((lo, hi)) => (nmin_x.max(lo), nmax_x.min(hi)),
                None => (nmin_x, nmax_x),
            };
            let (cy0, cy1) = match clip_y {
                Some((lo, hi)) => (nmin_y.max(lo), nmax_y.min(hi)),
                None => (nmin_y, nmax_y),
            };
            if cx0 < cx1 && cy0 < cy1 {
                bounds.0 = bounds.0.min(cx0);
                bounds.1 = bounds.1.min(cy0);
                bounds.2 = bounds.2.max(cx1);
                bounds.3 = bounds.3.max(cy1);
            }
        }
    }

    let mut bounds =
        box_local_paint_bounds_with_shadows(tree, layout, shapes, owner, base_w, base_h);
    let (owner_cx, owner_cy) = box_clip_axes(tree, layout, owner);
    if owner_cx && owner_cy {
        return Some(bounds);
    }
    let mut clip_x = owner_cx.then_some((0.0, base_w.max(0.0)));
    let mut clip_y = owner_cy.then_some((0.0, base_h.max(0.0)));

    let image_parent = tree.parent(image_node);
    if image_parent != owner {
        let rel_wrapper = compute_local_relative_transform(tree, transforms, owner, image_parent)?;
        let wr = layout.solved_rect(BoxId(tree.payload(image_parent)));
        if tree.node_is_css_visible(image_parent) && wr.width > 0.0 && wr.height > 0.0 {
            let (lx0, ly0, lx1, ly1) = box_local_paint_bounds_with_shadows(
                tree,
                layout,
                shapes,
                image_parent,
                wr.width,
                wr.height,
            );
            union_transformed_rect(rel_wrapper, lx0, ly0, lx1, ly1, clip_x, clip_y, &mut bounds);
        }
        let (wcx, wcy) = box_clip_axes(tree, layout, image_parent);
        if wcx && wcy {
            return Some(bounds);
        }
        if wcx || wcy {
            let m = rel_wrapper.values();
            if m[1].abs() <= 1e-5 && m[2].abs() <= 1e-5 {
                let bx0 = m[4];
                let bx1 = m[0] * wr.width.max(0.0) + m[4];
                let by0 = m[5];
                let by1 = m[3] * wr.height.max(0.0) + m[5];
                if wcx && bx0.is_finite() && bx1.is_finite() {
                    clip_x = intersect_interval(clip_x, (bx0, bx1));
                }
                if wcy && by0.is_finite() && by1.is_finite() {
                    clip_y = intersect_interval(clip_y, (by0, by1));
                }
            }
            if clip_x.is_some_and(|(lo, hi)| lo >= hi) || clip_y.is_some_and(|(lo, hi)| lo >= hi) {
                return Some(bounds);
            }
        }
    }

    let iw = image_dims.0 as f32;
    let ih = image_dims.1 as f32;
    if iw > 0.0 && ih > 0.0 {
        union_transformed_rect(
            combined_img_local,
            0.0,
            0.0,
            iw,
            ih,
            clip_x,
            clip_y,
            &mut bounds,
        );
    }
    let lr = layout.leaf_solved_rect(image_node);
    let (cw, ch) = if lr.width > 0.0 || lr.height > 0.0 {
        (lr.width, lr.height)
    } else {
        let ni = image_node.as_usize();
        (
            transforms.width.get(ni).copied().unwrap_or(0.0),
            transforms.height.get(ni).copied().unwrap_or(0.0),
        )
    };
    if cw > 0.0 && ch > 0.0 {
        union_transformed_rect(owner_to_img, 0.0, 0.0, cw, ch, clip_x, clip_y, &mut bounds);
    }
    Some(bounds)
}

fn find_matching_pop_filter(
    ops: &[DrawOp],
    push_idx: usize,
    node: NodeIdx,
    filter_id: FilterId,
) -> Option<usize> {
    let start = push_idx.saturating_add(1);
    let mut depth = 0usize;
    for (rel, &op) in ops.get(start..)?.iter().enumerate() {
        match op {
            DrawOp::PushFilter { .. } => depth = depth.saturating_add(1),
            DrawOp::PopFilter {
                node: pn,
                filter_id: pfid,
            } => {
                if depth == 0 {
                    return (pn == node && pfid == filter_id).then_some(start.saturating_add(rel));
                }
                depth = depth.saturating_sub(1);
            }
            _ => {}
        }
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn box_paint_is_guaranteed_noop(
    node: NodeIdx,
    box_id: BoxId,
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    input: &InputTable,
    flights: &FlightTable,
) -> bool {
    if !node_is_drawable(tree, node) {
        return true;
    }
    if !layout.box_paints(box_id).is_empty() {
        return false;
    }
    if layout.press_amount(box_id) > 0.0 && layout.press_bg_color(box_id).is_some() {
        return false;
    }
    if layout.is_hovered(box_id) && layout.hover_bg_color(box_id).is_some() {
        return false;
    }
    let focused = input.focused_node().is_some_and(|focused| {
        focused == node || (tree.is_idx_alive(focused) && tree.parent(focused) == node)
    });
    if focused && layout.focus_ring_color(box_id).is_some() {
        return false;
    }
    if shaders.owner_paint_awake(node, tree).is_some() {
        return false;
    }
    if filters
        .active_backdrop_filter_for(
            node,
            tree,
            flights.render_override(node).and_then(|o| o.backdrop_blur),
        )
        .is_some()
    {
        return false;
    }
    true
}

struct MatchedLeafImageOps {
    clips: [Option<(NodeIdx, BoxId)>; 2],
    image_node: NodeIdx,
    image_id: ImageId,
}

#[allow(clippy::too_many_arguments)]
fn match_pure_leaf_image_filter_ops(
    inner_ops: &[DrawOp],
    owner: NodeIdx,
    tree: &TreeTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    input: &InputTable,
    flights: &FlightTable,
) -> Option<MatchedLeafImageOps> {
    let mut clips: [Option<(NodeIdx, BoxId)>; 2] = [None, None];
    let mut clip_count = 0usize;
    let mut open_clips = 0usize;
    let mut image: Option<(NodeIdx, ImageId)> = None;

    for &op in inner_ops {
        match op {
            DrawOp::BoxPaint { node, box_id } => {
                if image.is_some() {
                    return None;
                }
                let is_owner_or_direct_child =
                    node == owner || (tree.is_idx_alive(node) && tree.parent(node) == owner);
                if !is_owner_or_direct_child {
                    return None;
                }
                if node != owner
                    && (filters
                        .active_element_filter_for(
                            node,
                            tree,
                            flights.render_override(node).and_then(|o| o.filter_blur),
                        )
                        .is_some()
                        || !collect_direct_shader_effects(tree, shaders, node).is_empty())
                {
                    return None;
                }
                if !box_paint_is_guaranteed_noop(
                    node, box_id, tree, layout, shaders, filters, input, flights,
                ) {
                    return None;
                }
            }
            DrawOp::PushClipBox { node, box_id } => {
                if image.is_some() || clip_count >= 2 {
                    return None;
                }
                if clip_count == 0 {
                    if node != owner && !(tree.is_idx_alive(node) && tree.parent(node) == owner) {
                        return None;
                    }
                } else {
                    let prev_clip_node = clips[0]?.0;
                    if !tree.is_idx_alive(node) || tree.parent(node) != prev_clip_node {
                        return None;
                    }
                }
                if node != owner
                    && (tree.kind(node) != NodeKind::Box
                        || filters
                            .active_element_filter_for(
                                node,
                                tree,
                                flights.render_override(node).and_then(|o| o.filter_blur),
                            )
                            .is_some()
                        || filters
                            .active_backdrop_filter_for(
                                node,
                                tree,
                                flights.render_override(node).and_then(|o| o.backdrop_blur),
                            )
                            .is_some()
                        || !collect_direct_shader_effects(tree, shaders, node).is_empty())
                {
                    return None;
                }
                let slot = clips.get_mut(clip_count)?;
                *slot = Some((node, box_id));
                clip_count = clip_count.saturating_add(1);
                open_clips = open_clips.saturating_add(1);
            }
            DrawOp::Image { node, image_id } => {
                if image.is_some() {
                    return None;
                }
                if !tree.is_idx_alive(node) || tree.kind(node) != NodeKind::Image {
                    return None;
                }
                let parent = tree.parent(node);
                let valid_parent = if parent == owner {
                    true
                } else if parent.is_some()
                    && tree.is_idx_alive(parent)
                    && tree.kind(parent) == NodeKind::Box
                    && tree.parent(parent) == owner
                {
                    filters
                        .active_element_filter_for(
                            parent,
                            tree,
                            flights.render_override(parent).and_then(|o| o.filter_blur),
                        )
                        .is_none()
                        && filters
                            .active_backdrop_filter_for(
                                parent,
                                tree,
                                flights
                                    .render_override(parent)
                                    .and_then(|o| o.backdrop_blur),
                            )
                            .is_none()
                        && collect_direct_shader_effects(tree, shaders, parent).is_empty()
                } else {
                    false
                };
                if !valid_parent {
                    return None;
                }
                image = Some((node, image_id));
            }
            DrawOp::PopClip => {
                if image.is_none() || open_clips == 0 {
                    return None;
                }
                open_clips = open_clips.saturating_sub(1);
            }
            _ => return None,
        }
    }
    if open_clips != 0 {
        return None;
    }
    let (image_node, image_id) = image?;
    let image_parent = tree.parent(image_node);
    for (cn, _) in clips.into_iter().flatten() {
        if cn != owner && cn != image_parent {
            return None;
        }
    }
    Some(MatchedLeafImageOps {
        clips,
        image_node,
        image_id,
    })
}

/// Computes `Mat2D` mapping `descendant`'s local space into `ancestor`'s local
/// space (`ancestor == parent(descendant)` or `ancestor == parent(parent(descendant))`).
///
/// Prefers the exact `TransformTable::update_dirty` recurrence when it agrees
/// bit-for-bit with `transforms.world(descendant)` so translating or rotating
/// ancestors introduce zero `f32` inverse-matrix roundoff jitter, falling back
/// to `inv(world(ancestor)) * world(descendant)` if a rig, flight, or test
/// overwrote `transforms.world` directly.
fn compute_local_relative_transform(
    tree: &TreeTable,
    transforms: &TransformTable,
    ancestor: NodeIdx,
    descendant: NodeIdx,
) -> Option<Mat2D> {
    if ancestor == descendant {
        return Some(Mat2D::default());
    }
    let world_anc = transforms.world(ancestor);
    let world_desc = transforms.world(descendant);
    if !world_anc.values().iter().all(|v| v.is_finite())
        || !world_desc.values().iter().all(|v| v.is_finite())
    {
        return None;
    }
    let step_mat = |parent: NodeIdx, child: NodeIdx| -> Mat2D {
        let ci = child.as_usize();
        let mut placed = transforms.local(child);
        placed[4] += transforms.layout_x.get(ci).copied().unwrap_or(0.0);
        placed[5] += transforms.layout_y.get(ci).copied().unwrap_or(0.0);
        if let Some(ct) = transforms.child_transform(parent) {
            #[allow(clippy::arithmetic_side_effects)]
            {
                ct * placed
            }
        } else {
            placed
        }
    };
    let apply_step = |pw: Mat2D, parent: NodeIdx, child: NodeIdx| -> Mat2D {
        let ci = child.as_usize();
        let mut placed = transforms.local(child);
        placed[4] += transforms.layout_x.get(ci).copied().unwrap_or(0.0);
        placed[5] += transforms.layout_y.get(ci).copied().unwrap_or(0.0);
        #[allow(clippy::arithmetic_side_effects)]
        let pw_eff = match transforms.child_transform(parent) {
            Some(ct) => pw * ct,
            None => pw,
        };
        if pw_eff[0] == 1.0 && pw_eff[1] == 0.0 && pw_eff[2] == 0.0 && pw_eff[3] == 1.0 {
            placed[4] += pw_eff[4];
            placed[5] += pw_eff[5];
            placed
        } else {
            #[allow(clippy::arithmetic_side_effects)]
            {
                pw_eff * placed
            }
        }
    };
    let p1 = tree.parent(descendant);
    let exact_rel = if p1 == ancestor {
        let expected = apply_step(world_anc, ancestor, descendant);
        if expected
            .values()
            .iter()
            .zip(world_desc.values().iter())
            .all(|(a, b)| a.to_bits() == b.to_bits())
        {
            Some(step_mat(ancestor, descendant))
        } else {
            None
        }
    } else if p1.is_some() && tree.parent(p1) == ancestor {
        let expected_p1 = apply_step(world_anc, ancestor, p1);
        let expected_desc = apply_step(expected_p1, p1, descendant);
        if expected_desc
            .values()
            .iter()
            .zip(world_desc.values().iter())
            .all(|(a, b)| a.to_bits() == b.to_bits())
        {
            #[allow(clippy::arithmetic_side_effects)]
            let combined = step_mat(ancestor, p1) * step_mat(p1, descendant);
            Some(combined)
        } else {
            None
        }
    } else {
        return None;
    };
    if let Some(rel) = exact_rel {
        return rel.values().iter().all(|v| v.is_finite()).then_some(rel);
    }
    let mut inv_anc = Mat2D::default();
    if !world_anc.invert(&mut inv_anc) {
        return None;
    }
    #[allow(clippy::arithmetic_side_effects)]
    let rel = inv_anc * world_desc;
    rel.values().iter().all(|v| v.is_finite()).then_some(rel)
}

#[inline]
fn mat2d_bits(mat: Mat2D) -> [u32; 6] {
    let v = mat.values();
    [
        norm_f32_bits(v[0]),
        norm_f32_bits(v[1]),
        norm_f32_bits(v[2]),
        norm_f32_bits(v[3]),
        norm_f32_bits(v[4]),
        norm_f32_bits(v[5]),
    ]
}

struct CachedStaticImageHit {
    output: FilterPassOutput,
    host: DeferredCanvasHostHandle,
    w: f32,
    h: f32,
    world: Mat2D,
    composite_opacity: f32,
}

struct StaticLeafImageClipPlan {
    clip_box: Aabb,
    inner: Radii,
    axes: (bool, bool),
    rel_xform: Mat2D,
    inv_rel_xform: Mat2D,
}

struct StaticLeafImageMissPlan {
    key: StaticLeafImageFilterKey,
    host: DeferredCanvasHostHandle,
    asset: Rc<dyn RenderImage>,
    img_local_xform: Mat2D,
    sampler: ImageSampler,
    blend_mode: BlendMode,
    img_capture_opacity: f32,
    clips: [Option<StaticLeafImageClipPlan>; 2],
    geom: ElementFilterCaptureGeometry,
    flight_blur: Option<f32>,
    composite_opacity: f32,
}

enum StaticLeafImageCacheOutcome {
    Hit(CachedStaticImageHit),
    MissEligible(Box<StaticLeafImageMissPlan>),
    Ineligible { invalidate: bool },
}

#[allow(clippy::too_many_arguments)]
fn try_resolve_static_leaf_image_filter<'p>(
    pixel_ratio: f32,
    node: NodeIdx,
    filter_id: FilterId,
    inner_ops: &[DrawOp],
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    media: &MediaTable,
    shaders: &ShaderTable,
    filters: &mut FilterTable,
    input: &InputTable,
    flights: &FlightTable,
    effect_stack: &[ActiveOffscreenCapture],
    pool: Option<&mut (dyn nux_render_api::RenderCanvasPool + 'p)>,
    factory: &mut dyn Factory,
) -> StaticLeafImageCacheOutcome {
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: false };
    }
    if tree.kind(node) != NodeKind::Box {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    }
    let Some(ore): Option<OreContextHandle> = factory.ore() else {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    };
    let Some(host) = factory.canvas_content_host() else {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    };
    let top_cap = top_active_capture(effect_stack);
    let inside_active_capture = top_cap.is_some();
    let supports_interleaved = host.borrow().supports_interleaved_ore();
    if (inside_active_capture && !supports_interleaved)
        || !collect_direct_shader_effects(tree, shaders, node).is_empty()
        || filters
            .active_backdrop_filter_for(
                node,
                tree,
                flights.render_override(node).and_then(|o| o.backdrop_blur),
            )
            .is_some()
        || subtree_has_active_ore_dependency(tree, shaders, filters, node, supports_interleaved)
    {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    }

    let (world_opacity, composite_opacity, _) =
        compute_group_opacity(tree, transforms, layout, flights, effect_stack, node);
    if composite_opacity <= 0.0 {
        // Temporarily transparent — keep any valid cached texture until idle TTL.
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: false };
    }

    // Require a finite, well-conditioned owner world matrix so local capture
    // inversion and compositing agree identically across transforms.
    let owner_world = transforms.world(node);
    let ow = owner_world.values();
    let det = ow[0] * ow[3] - ow[1] * ow[2];
    let mut inv_owner = Mat2D::default();
    if !ow.iter().all(|v| v.is_finite())
        || !det.is_finite()
        || det.abs() <= 1e-9
        || !owner_world.invert(&mut inv_owner)
        || !inv_owner.values().iter().all(|v| v.is_finite())
    {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    }

    let Some(matched) = match_pure_leaf_image_filter_ops(
        inner_ops, node, tree, layout, shaders, filters, input, flights,
    ) else {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    };

    if !node_is_drawable(tree, matched.image_node) {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    }
    let Some(img_entry) = media.image(matched.image_id) else {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    };
    let Some((asset_rc, local_img_mat)) = media.local_draw_transform(matched.image_id) else {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    };
    if !asset_rc.has_immutable_content() {
        // Never cache mutable / canvas-backed / externally adopted images whose
        // underlying texture pixels can change without changing handle identity.
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    }
    let asset_rc = Rc::clone(asset_rc);
    let img_raw_opacity = transforms.render_opacity(matched.image_node)
        * layout.effective_hover_opacity(tree, matched.image_node);
    let img_capture_opacity = scale_capture_opacity(img_raw_opacity, world_opacity);
    if !img_capture_opacity.is_finite() || img_capture_opacity <= 0.0 {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    }

    let Some(owner_to_img) =
        compute_local_relative_transform(tree, transforms, node, matched.image_node)
    else {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    };
    #[allow(clippy::arithmetic_side_effects)]
    let combined_img_local = owner_to_img * local_img_mat;
    if !combined_img_local.values().iter().all(|v| v.is_finite()) {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    }

    let mut clip_keys: [Option<CachedClipBoxKey>; 2] = [None, None];
    let mut clip_plans: [Option<StaticLeafImageClipPlan>; 2] = [None, None];
    for (slot, entry) in matched.clips.into_iter().enumerate() {
        let Some((clip_node, clip_box_id)) = entry else {
            continue;
        };
        let Some(rel_clip) = compute_local_relative_transform(tree, transforms, node, clip_node)
        else {
            return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
        };
        let mut inv_rel_clip = Mat2D::default();
        if rel_clip.values() != &[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]
            && (!rel_clip.invert(&mut inv_rel_clip)
                || !inv_rel_clip.values().iter().all(|v| v.is_finite()))
        {
            return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
        }
        let (clip_box, inner, axes) = compute_clip_box_geometry(layout, clip_box_id);
        if let Some(key_slot) = clip_keys.get_mut(slot) {
            *key_slot = Some(CachedClipBoxKey {
                clip_x: axes.0,
                clip_y: axes.1,
                rect_bits: [
                    norm_f32_bits(clip_box.min_x),
                    norm_f32_bits(clip_box.min_y),
                    norm_f32_bits(clip_box.max_x),
                    norm_f32_bits(clip_box.max_y),
                ],
                radii_bits: [
                    norm_f32_bits(inner[0].x),
                    norm_f32_bits(inner[0].y),
                    norm_f32_bits(inner[1].x),
                    norm_f32_bits(inner[1].y),
                    norm_f32_bits(inner[2].x),
                    norm_f32_bits(inner[2].y),
                    norm_f32_bits(inner[3].x),
                    norm_f32_bits(inner[3].y),
                ],
                rel_xform_bits: mat2d_bits(rel_clip),
            });
        }
        if let Some(plan_slot) = clip_plans.get_mut(slot) {
            *plan_slot = Some(StaticLeafImageClipPlan {
                clip_box,
                inner,
                axes,
                rel_xform: rel_clip,
                inv_rel_xform: inv_rel_clip,
            });
        }
    }

    let flight_blur = flights.render_override(node).and_then(|o| o.filter_blur);
    let dpi = pixel_ratio.max(1.0);
    let max_dim = host.borrow().max_canvas_dim().max(1);
    let (base_w, base_h) = shader_node_dimensions(tree, layout, transforms, node);
    let Some(entry) = filters.entry(filter_id) else {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    };
    let raw_local_bounds = compute_static_leaf_image_local_bounds(
        tree,
        layout,
        transforms,
        shapes,
        node,
        matched.image_node,
        (asset_rc.width(), asset_rc.height()),
        owner_to_img,
        combined_img_local,
        base_w,
        base_h,
    );
    let Some(geom) = finalize_element_filter_capture_geometry(
        transforms,
        node,
        entry,
        raw_local_bounds,
        dpi,
        max_dim,
        flight_blur,
        inside_active_capture,
    ) else {
        // Temporarily clipped completely offscreen — retain cached texture until idle TTL.
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: false };
    };
    let Some(spec) = entry.build_element_spec(geom.sx, geom.sy, flight_blur) else {
        return StaticLeafImageCacheOutcome::Ineligible { invalidate: true };
    };

    let key = StaticLeafImageFilterKey {
        ore_context: Rc::downgrade(&ore),
        asset_id: img_entry.asset_id,
        asset_revision: media.asset_revision(img_entry.asset_id),
        image_identity: asset_rc.image_identity(),
        image_dims: (asset_rc.width(), asset_rc.height()),
        image_weak: Rc::downgrade(&asset_rc),
        img_local_xform_bits: mat2d_bits(combined_img_local),
        sampler: img_entry.sampler,
        blend_mode: img_entry.blend_mode,
        img_capture_opacity_bits: norm_f32_bits(img_capture_opacity),
        capture_bounds_bits: [
            norm_f32_bits(geom.min_x),
            norm_f32_bits(geom.min_y),
            norm_f32_bits(geom.w),
            norm_f32_bits(geom.h),
        ],
        exact_px: (geom.exact_w, geom.exact_h),
        clip_boxes: clip_keys,
        filter_spec: CachedCssFilterSpecKey::from_spec(&spec),
    };

    if let Some(output) =
        filters.try_hit_static_image_filter(filter_id, &ore, &asset_rc, &key, pool, factory)
    {
        return StaticLeafImageCacheOutcome::Hit(CachedStaticImageHit {
            output,
            host,
            w: geom.w,
            h: geom.h,
            world: geom.world,
            composite_opacity,
        });
    }
    StaticLeafImageCacheOutcome::MissEligible(Box::new(StaticLeafImageMissPlan {
        key,
        host,
        asset: asset_rc,
        img_local_xform: combined_img_local,
        sampler: img_entry.sampler,
        blend_mode: img_entry.blend_mode,
        img_capture_opacity,
        clips: clip_plans,
        geom,
        flight_blur,
        composite_opacity,
    }))
}

fn composite_cached_static_image_filter(
    hit: &CachedStaticImageHit,
    effect_stack: &mut [ActiveOffscreenCapture],
    root_renderer: &mut dyn Renderer,
    factory: &mut dyn Factory,
    static_path_cache: &mut StaticPathCache,
    stats: &mut DrawStats,
) {
    let img = hit
        .host
        .borrow_mut()
        .content_canvas_image(&hit.output.canvas)
        .unwrap_or_else(|| hit.output.canvas.borrow().render_image());
    let renderer = active_renderer(effect_stack, root_renderer);
    draw_subrect_image_with_clip_cache(
        factory,
        renderer,
        img.as_ref(),
        hit.output.active_width,
        hit.output.active_height,
        hit.w,
        hit.h,
        hit.world,
        hit.composite_opacity,
        Some(static_path_cache),
    );
    stats.images_drawn = stats.images_drawn.saturating_add(1);
    stats.filters_applied = stats.filters_applied.saturating_add(1);
    stats.static_filter_cache_hits = stats.static_filter_cache_hits.saturating_add(1);
}

struct StaticLeafBoxMissPlan {
    key: StaticLeafBoxFilterKey,
    host: DeferredCanvasHostHandle,
    box_id: BoxId,
    rect_w: f32,
    rect_h: f32,
    border: [f32; 4],
    radii: Radii,
    box_capture_opacity: f32,
    geom: ElementFilterCaptureGeometry,
    flight_blur: Option<f32>,
    composite_opacity: f32,
}

enum StaticLeafBoxCacheOutcome {
    Hit(CachedStaticImageHit),
    MissEligible(Box<StaticLeafBoxMissPlan>),
    Ineligible { invalidate: bool },
}

#[allow(clippy::too_many_arguments)]
fn try_resolve_static_leaf_box_filter<'p>(
    pixel_ratio: f32,
    node: NodeIdx,
    filter_id: FilterId,
    inner_ops: &[DrawOp],
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    shaders: &ShaderTable,
    filters: &mut FilterTable,
    input: &InputTable,
    flights: &FlightTable,
    effect_stack: &[ActiveOffscreenCapture],
    pool: Option<&mut (dyn nux_render_api::RenderCanvasPool + 'p)>,
    factory: &mut dyn Factory,
) -> StaticLeafBoxCacheOutcome {
    let flags = tree.flags(node);
    if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: false };
    }
    if tree.kind(node) != NodeKind::Box {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    }
    let Some(ore): Option<OreContextHandle> = factory.ore() else {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    };
    let Some(host) = factory.canvas_content_host() else {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    };
    let top_cap = top_active_capture(effect_stack);
    let inside_active_capture = top_cap.is_some();
    let supports_interleaved = host.borrow().supports_interleaved_ore();
    if (inside_active_capture && !supports_interleaved)
        || !collect_direct_shader_effects(tree, shaders, node).is_empty()
        || filters
            .active_backdrop_filter_for(
                node,
                tree,
                flights.render_override(node).and_then(|o| o.backdrop_blur),
            )
            .is_some()
        || subtree_has_active_ore_dependency(tree, shaders, filters, node, supports_interleaved)
    {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    }

    // Match pure leaf `<box>` inner ops: exactly one `DrawOp::BoxPaint` for `node`
    // itself (plus optional no-op clips/boxes on `node`, zero painted children).
    let mut matched_box_id: Option<BoxId> = None;
    let mut clip_depth = 0usize;
    for &op in inner_ops {
        match op {
            DrawOp::BoxPaint {
                node: paint_node,
                box_id,
            } => {
                if paint_node == node && matched_box_id.is_none() && clip_depth == 0 {
                    matched_box_id = Some(box_id);
                } else if !box_paint_is_guaranteed_noop(
                    paint_node, box_id, tree, layout, shaders, filters, input, flights,
                ) {
                    return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
                }
            }
            DrawOp::PushClipBox {
                node: clip_node, ..
            } if clip_node == node => {
                clip_depth = clip_depth.saturating_add(1);
            }
            DrawOp::PopClip if clip_depth > 0 => {
                clip_depth = clip_depth.saturating_sub(1);
            }
            _ => return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true },
        }
    }
    let Some(box_id) = matched_box_id else {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    };
    if clip_depth != 0 {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    }
    if !node_is_drawable(tree, node)
        || layout.press_amount(box_id) > 0.0
        || layout.is_hovered(box_id)
        || layout.fade_outside(box_id) >= 2
        || shaders.owner_paint_awake(node, tree).is_some()
        || flights
            .render_override(node)
            .is_some_and(|o| o.shadow.is_some() || o.opacity.is_some())
        || input.focused_node().is_some_and(|focused| {
            (focused == node || (tree.is_idx_alive(focused) && tree.parent(focused) == node))
                && layout.focus_ring_color(box_id).is_some()
        })
    {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    }

    let (_, composite_opacity, _) =
        compute_group_opacity(tree, transforms, layout, flights, effect_stack, node);
    if composite_opacity <= 0.0 {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: false };
    }
    // Inside a filter isolation capture, `DrawOp::BoxPaint` paints the owner
    // box at `effective_hover_opacity` (the element/ancestor opacity is applied
    // once when compositing the filtered output at `composite_opacity`).
    let box_capture_opacity = layout.effective_hover_opacity(tree, node);
    if !box_capture_opacity.is_finite() || box_capture_opacity <= 0.0 {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    }

    let rect = layout.solved_rect(box_id);
    if !rect.width.is_finite()
        || !rect.height.is_finite()
        || rect.width <= 0.0
        || rect.height <= 0.0
    {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    }

    let border = layout.solved_border(box_id);
    let radii = layout.box_radii(box_id);
    let box_paints = layout.box_paints(box_id);
    let mut paint_keys = Vec::with_capacity(box_paints.len());
    for &paint_id in box_paints {
        let Some(paint) = shapes.paint(paint_id) else {
            return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
        };
        if !paint.visible {
            continue;
        }
        let PaintKind::Fill { fill_rule } = paint.kind else {
            return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
        };
        if paint.gradient.is_some()
            || paint.feather.is_some()
            || paint.shadow_spread.abs() > 1e-4
        {
            return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
        }
        if paint.has_box_border {
            // Only cache solid borders (dashed/dotted mark paths fall back cleanly).
            if paint.box_border_style != 0 {
                return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
            }
            let sides = (paint.box_border_sides as u8) & 15;
            let has_width = (0..4).any(|s| {
                (sides & (1 << s)) != 0 && border.get(s).copied().unwrap_or(0.0) > 0.0
            });
            if sides == 0 || !has_width {
                continue;
            }
            paint_keys.push(CachedBoxPaintLayerKey {
                color: paint.color,
                blend_mode: paint.blend_mode,
                fill_rule: u8::from(fill_rule == FillRule::EvenOdd),
                is_border: true,
                border_sides: sides,
                border_style: paint.box_border_style as u8,
            });
        } else {
            if paint.render_paint.is_none() {
                continue;
            }
            paint_keys.push(CachedBoxPaintLayerKey {
                color: paint.color,
                blend_mode: paint.blend_mode,
                fill_rule: u8::from(fill_rule == FillRule::EvenOdd),
                is_border: false,
                border_sides: 0,
                border_style: 0,
            });
        }
    }
    if paint_keys.is_empty() {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    }

    let flight_blur = flights.render_override(node).and_then(|o| o.filter_blur);
    let dpi = pixel_ratio.max(1.0);
    let max_dim = host.borrow().max_canvas_dim().max(1);
    let Some(entry) = filters.entry(filter_id) else {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    };
    let (pad_l, pad_t, pad_r, pad_b) = entry.element_halo_outset_pt(flight_blur);
    let max_pad = pad_l.max(pad_t).max(pad_r).max(pad_b);
    let raw_local_bounds = (0.0f32, 0.0f32, rect.width, rect.height);
    let padded_bounds = (
        raw_local_bounds.0 - pad_l,
        raw_local_bounds.1 - pad_t,
        raw_local_bounds.2 + pad_r,
        raw_local_bounds.3 + pad_b,
    );
    // Still cull completely off-screen boxes without invalidating cached textures.
    if !inside_active_capture
        && clamp_bounds_to_viewport(transforms, node, padded_bounds, max_pad).is_none()
    {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: false };
    }
    // Use unclamped owner-local padded bounds whenever the whole blurred box fits
    // within `max_dim` and the 64 MiB filter target budget so animating ancestors
    // (translate/rotate/scale across viewport edges) never jitter capture pixel
    // dimensions or invalidate the cached blurred texture.
    let unclamped_w = (padded_bounds.2 - padded_bounds.0).max(0.0);
    let unclamped_h = (padded_bounds.3 - padded_bounds.1).max(0.0);
    let unclamped_px_w = (unclamped_w * dpi).ceil();
    let unclamped_px_h = (unclamped_h * dpi).ceil();
    let use_unclamped = unclamped_px_w.is_finite()
        && unclamped_px_h.is_finite()
        && unclamped_px_w >= 1.0
        && unclamped_px_h >= 1.0
        && unclamped_px_w <= max_dim as f32
        && unclamped_px_h <= max_dim as f32
        && {
            let ew = unclamped_px_w as u32;
            let eh = unclamped_px_h as u32;
            let src_bytes = u64::from(ew).saturating_mul(u64::from(eh)).saturating_mul(4);
            let retained = filters.estimate_element_retained_bytes(
                filter_id,
                ew,
                eh,
                ew as f32 / unclamped_w.max(1e-3),
                eh as f32 / unclamped_h.max(1e-3),
                flight_blur,
            );
            src_bytes.saturating_add(retained)
                <= nux_render_api::MAX_SHADER_AGGREGATE_TARGET_BYTES
        };
    let Some(entry) = filters.entry(filter_id) else {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    };
    let Some(geom) = finalize_element_filter_capture_geometry(
        transforms,
        node,
        entry,
        Some(raw_local_bounds),
        dpi,
        max_dim,
        flight_blur,
        inside_active_capture || use_unclamped,
    ) else {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: false };
    };
    let Some(spec) = entry.build_element_spec(geom.sx, geom.sy, flight_blur) else {
        return StaticLeafBoxCacheOutcome::Ineligible { invalidate: true };
    };

    let key = StaticLeafBoxFilterKey {
        ore_context: Rc::downgrade(&ore),
        rect_bits: [norm_f32_bits(rect.width), norm_f32_bits(rect.height)],
        border_bits: [
            norm_f32_bits(border[0]),
            norm_f32_bits(border[1]),
            norm_f32_bits(border[2]),
            norm_f32_bits(border[3]),
        ],
        radii_bits: [
            norm_f32_bits(radii[0].x),
            norm_f32_bits(radii[0].y),
            norm_f32_bits(radii[1].x),
            norm_f32_bits(radii[1].y),
            norm_f32_bits(radii[2].x),
            norm_f32_bits(radii[2].y),
            norm_f32_bits(radii[3].x),
            norm_f32_bits(radii[3].y),
        ],
        box_capture_opacity_bits: norm_f32_bits(box_capture_opacity),
        paints: paint_keys,
        capture_bounds_bits: [
            norm_f32_bits(geom.min_x),
            norm_f32_bits(geom.min_y),
            norm_f32_bits(geom.w),
            norm_f32_bits(geom.h),
        ],
        exact_px: (geom.exact_w, geom.exact_h),
        filter_spec: CachedCssFilterSpecKey::from_spec(&spec),
    };

    if let Some(output) = filters.try_hit_static_box_filter(filter_id, &ore, &key, pool, factory) {
        return StaticLeafBoxCacheOutcome::Hit(CachedStaticImageHit {
            output,
            host,
            w: geom.w,
            h: geom.h,
            world: geom.world,
            composite_opacity,
        });
    }
    StaticLeafBoxCacheOutcome::MissEligible(Box::new(StaticLeafBoxMissPlan {
        key,
        host,
        box_id,
        rect_w: rect.width,
        rect_h: rect.height,
        border,
        radii,
        box_capture_opacity,
        geom,
        flight_blur,
        composite_opacity,
    }))
}

/// Walks the leading prefix of `StackingCtxId::ROOT` (descending into leading
/// child contexts and axis-aligned unrounded `PushClipBox`es while no screen
/// pixel has been painted yet) and collects consecutive direct-to-screen
/// eligible `<shader>` layers to execute inside one merged `targetView()` pass.
#[allow(clippy::too_many_arguments)]
fn collect_leading_direct_screen_shaders(
    ctxs: &[StackingCtx],
    ctx_id: StackingCtxId,
    screen_ctx: &ScreenTargetContext,
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    input: &InputTable,
    flights: &FlightTable,
    clip_stack: &mut Vec<[f32; 4]>,
    visited_ctxs: &mut Vec<StackingCtxId>,
    out: &mut Vec<DirectScreenShaderRequest>,
    keep_scanning: &mut bool,
) {
    let Some(ctx) = ctxs.get(ctx_id.as_usize()).filter(|c| c.alive) else {
        return;
    };
    visited_ctxs.push(ctx_id);
    let screen_mat = Mat2D::new(
        screen_ctx.transform[0],
        screen_ctx.transform[1],
        screen_ctx.transform[2],
        screen_ctx.transform[3],
        screen_ctx.transform[4],
        screen_ctx.transform[5],
    );
    let target_w = screen_ctx.width_px as f32;
    let target_h = screen_ctx.height_px as f32;
    let mut pushed_clips = 0usize;

    for &op in &ctx.items {
        if !*keep_scanning {
            break;
        }
        match op {
            DrawOp::BoxPaint { node, box_id } => {
                if !node_is_drawable(tree, node)
                    || box_paint_is_guaranteed_noop(
                        node, box_id, tree, layout, shaders, filters, input, flights,
                    )
                {
                    continue;
                }
                *keep_scanning = false;
                break;
            }
            DrawOp::PushClipBox { node, box_id } => {
                if !node_is_drawable(tree, node) {
                    *keep_scanning = false;
                    break;
                }
                let (clip_box, inner, (clip_x, clip_y)) = compute_clip_box_geometry(layout, box_id);
                let has_rounded_corner = inner
                    .iter()
                    .any(|r| r.x.abs() > 1e-4 || r.y.abs() > 1e-4);
                if has_rounded_corner {
                    *keep_scanning = false;
                    break;
                }
                #[allow(clippy::arithmetic_side_effects)]
                let m = screen_mat * transforms.world(node);
                let mv = m.values();
                let max_clip_x = clip_box.min_x.abs().max(clip_box.max_x.abs());
                let max_clip_y = clip_box.min_y.abs().max(clip_box.max_y.abs());
                if !mv.iter().all(|v| v.is_finite())
                    || (mv[1].abs() * max_clip_x) > 1e-3
                    || (mv[2].abs() * max_clip_y) > 1e-3
                    || mv[0] <= 0.0
                    || mv[3] <= 0.0
                {
                    *keep_scanning = false;
                    break;
                }
                let cur = clip_stack
                    .last()
                    .copied()
                    .unwrap_or([0.0, 0.0, target_w, target_h]);
                let raw_x0 = if clip_x {
                    cur[0].max(mv[4] + clip_box.min_x * mv[0])
                } else {
                    cur[0]
                };
                let raw_y0 = if clip_y {
                    cur[1].max(mv[5] + clip_box.min_y * mv[3])
                } else {
                    cur[1]
                };
                let raw_x1 = if clip_x {
                    cur[2].min(mv[4] + clip_box.max_x * mv[0])
                } else {
                    cur[2]
                };
                let raw_y1 = if clip_y {
                    cur[3].min(mv[5] + clip_box.max_y * mv[3])
                } else {
                    cur[3]
                };
                if raw_x1 <= raw_x0 || raw_y1 <= raw_y0 {
                    clip_stack.push([0.0, 0.0, 0.0, 0.0]);
                    pushed_clips = pushed_clips.saturating_add(1);
                } else {
                    let nx0 = raw_x0.clamp(0.0, target_w);
                    let ny0 = raw_y0.clamp(0.0, target_h);
                    let nx1 = raw_x1.clamp(0.0, target_w);
                    let ny1 = raw_y1.clamp(0.0, target_h);
                    // Require pixel-aligned clip boundaries so hardware integer
                    // scissor matches Rive's anti-aliased path clip bit-for-bit.
                    if (nx0 - nx0.round()).abs() > 1e-3
                        || (ny0 - ny0.round()).abs() > 1e-3
                        || (nx1 - nx1.round()).abs() > 1e-3
                        || (ny1 - ny1.round()).abs() > 1e-3
                    {
                        *keep_scanning = false;
                        break;
                    }
                    clip_stack.push([nx0.round(), ny0.round(), nx1.round(), ny1.round()]);
                    pushed_clips = pushed_clips.saturating_add(1);
                }
            }
            DrawOp::PopClip => {
                if pushed_clips > 0 {
                    let _ = clip_stack.pop();
                    pushed_clips = pushed_clips.saturating_sub(1);
                } else {
                    *keep_scanning = false;
                    break;
                }
            }
            DrawOp::ChildCtx(child_cid) => {
                collect_leading_direct_screen_shaders(
                    ctxs,
                    child_cid,
                    screen_ctx,
                    tree,
                    transforms,
                    layout,
                    shaders,
                    filters,
                    input,
                    flights,
                    clip_stack,
                    visited_ctxs,
                    out,
                    keep_scanning,
                );
            }
            DrawOp::Shader { node, shader_id } => {
                if !node_is_drawable(tree, node) {
                    continue;
                }
                let opacity = transforms.render_opacity(node)
                    * layout.effective_hover_opacity(tree, node);
                if opacity <= 0.0 {
                    continue;
                }
                if (opacity - 1.0).abs() > 1e-4
                    || !shaders.is_direct_screen_surface_eligible(shader_id)
                    || out.iter().any(|r| r.shader_id == shader_id)
                {
                    *keep_scanning = false;
                    break;
                }
                let Some(entry_dpi) = shaders.shader(shader_id).map(|e| e.dpi.max(1.0)) else {
                    *keep_scanning = false;
                    break;
                };
                let (w, h) = shader_node_dimensions(tree, layout, transforms, node);
                if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 {
                    *keep_scanning = false;
                    break;
                }
                let node_world = transforms.world(node);
                // Preserve artboard viewport cropping: if the normal `DrawOp::Shader`
                // path would crop this shader against the root artboard viewport
                // (e.g. when the physical target is larger than the artboard), fall
                // back cleanly rather than painting pixels outside the artboard.
                if let Some((lx0, ly0, lx1, ly1)) =
                    compute_shader_visible_local_bounds(transforms, node_world, w, h)
                    && (lx0 > 1e-3 || ly0 > 1e-3 || lx1 < w - 1e-3 || ly1 < h - 1e-3)
                {
                    *keep_scanning = false;
                    break;
                }
                let raw_off_w = (w * entry_dpi).round();
                let raw_off_h = (h * entry_dpi).round();
                if !raw_off_w.is_finite()
                    || !raw_off_h.is_finite()
                    || raw_off_w < 1.0
                    || raw_off_h < 1.0
                    || raw_off_w > 4096.0
                    || raw_off_h > 4096.0
                {
                    *keep_scanning = false;
                    break;
                }
                let off_w = raw_off_w as u32;
                let off_h = raw_off_h as u32;
                #[allow(clippy::arithmetic_side_effects)]
                let m = screen_mat * node_world;
                let mv = m.values();
                if !mv.iter().all(|v| v.is_finite())
                    || (mv[1].abs() * w) > 1e-3
                    || (mv[2].abs() * h) > 1e-3
                    || mv[0] <= 0.0
                    || mv[3] <= 0.0
                {
                    *keep_scanning = false;
                    break;
                }
                let vx0 = mv[4];
                let vy0 = mv[5];
                let vw = w * mv[0];
                let vh = h * mv[3];
                // Require exact origin `(0, 0)` placement and exact raster match
                // to the offscreen `RenderCanvas` dimensions (`round(w * dpi)`)
                // within `targetView()` so BOTH `in.uv` and `@builtin(position).xy` /
                // derivatives match the offscreen path bit-for-bit across all backends.
                if vx0.abs() > 1e-3
                    || vy0.abs() > 1e-3
                    || (vw - off_w as f32).abs() > 1e-2
                    || (vh - off_h as f32).abs() > 1e-2
                    || off_w > screen_ctx.width_px
                    || off_h > screen_ctx.height_px
                {
                    *keep_scanning = false;
                    break;
                }
                let cur_clip = clip_stack
                    .last()
                    .copied()
                    .unwrap_or([0.0, 0.0, target_w, target_h]);
                let ix0 = 0.0f32.max(cur_clip[0]);
                let iy0 = 0.0f32.max(cur_clip[1]);
                let ix1 = (off_w as f32).min(cur_clip[2]);
                let iy1 = (off_h as f32).min(cur_clip[3]);
                let scissor = if ix1 <= ix0 || iy1 <= iy0 {
                    [0, 0, 0, 0]
                } else {
                    if (ix0 - ix0.round()).abs() > 1e-3
                        || (iy0 - iy0.round()).abs() > 1e-3
                        || (ix1 - ix1.round()).abs() > 1e-3
                        || (iy1 - iy1.round()).abs() > 1e-3
                    {
                        *keep_scanning = false;
                        break;
                    }
                    let sx0 = ix0.round().max(0.0) as u32;
                    let sy0 = iy0.round().max(0.0) as u32;
                    let sx1 = ix1.round().max(0.0) as u32;
                    let sy1 = iy1.round().max(0.0) as u32;
                    [sx0, sy0, sx1.saturating_sub(sx0), sy1.saturating_sub(sy0)]
                };
                out.push(DirectScreenShaderRequest {
                    shader_id,
                    width: w,
                    height: h,
                    viewport: [0.0, 0.0, off_w as f32, off_h as f32],
                    scissor,
                });
            }
            _ => {
                *keep_scanning = false;
                break;
            }
        }
    }
    for _ in 0..pushed_clips {
        let _ = clip_stack.pop();
    }
}

/// Returns `true` when `owner` or any awake descendant requires ORE execution
/// (other than `owner`'s own `BoxFilter`), used to bypass nested/ORE-dependent
/// offscreen captures before Phase 2 interleaved ORE replay lands.
fn subtree_has_active_ore_dependency(
    tree: &TreeTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    owner: NodeIdx,
    allow_nested_filters: bool,
) -> bool {
    if shaders.owner_paint_awake(owner, tree).is_some()
        || !collect_direct_shader_effects(tree, shaders, owner).is_empty()
    {
        return true;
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
        let kind = tree.kind(node);
        match kind {
            NodeKind::ShaderDrawable
            | NodeKind::ShaderPaint
            | NodeKind::Model3d
            | NodeKind::Scene3d => return true,
            NodeKind::ShaderEffect => {
                if shaders.is_effect_active(ShaderId(tree.payload(node))) {
                    return true;
                }
            }
            NodeKind::Box => {
                if shaders.owner_paint_awake(node, tree).is_some()
                    || !collect_direct_shader_effects(tree, shaders, node).is_empty()
                    || (!allow_nested_filters
                        && filters
                            .active_element_filter_for(node, tree, None)
                            .is_some())
                {
                    return true;
                }
            }
            _ => {}
        }
        let mut child = tree.first_child(node);
        while child.is_some() {
            stack.push(child);
            child = tree.next_sibling(child);
        }
    }
    false
}

/// Returns `true` when any descendant inside `owner`'s captured subtree hosts a
/// lifted flight (including through nested child stacking contexts).
fn subtree_has_hosted_flight(
    tree: &TreeTable,
    layout: &LayoutTable,
    plan: &LiftedFlightPlan,
    owner: NodeIdx,
    owner_is_full: bool,
) -> bool {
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
        if !owner_is_full
            && tree.kind(node) == NodeKind::Box
            && layout.fade_outside(BoxId(tree.payload(node))) == 3
        {
            // Above-list subtrees paint outside `PushIsolation`..`PopIsolation`.
            continue;
        }
        if !plan.before(node).is_empty()
            || !plan.at_or_after(node).is_empty()
            || !plan.end_of_container(node).is_empty()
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

/// Returns `true` when `owner` requires an offscreen group-opacity target
/// (`>= 2` potentially overlapping visible painted primitives, no
/// `fade_outside == 2` escape, and no ORE-dependent draws that would precede ORE
/// execution on deferred replay). Single-primitive and pairwise-disjoint
/// translucent subtrees skip offscreen allocation because direct SrcOver opacity
/// multiplication is mathematically pixel-identical.
#[allow(clippy::too_many_arguments)]
fn subtree_needs_opacity_isolation(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    shapes: &ShapeTable,
    texts: &TextTable,
    media: &MediaTable,
    videos: &VideoTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    flights: &FlightTable,
    owner: NodeIdx,
    owner_is_full: bool,
    allow_nested_filters: bool,
) -> bool {
    const MAX_DISJOINT_PRIMS: usize = 24;
    let mut aabbs: Vec<(f32, f32, f32, f32)> = Vec::new();
    let mut has_overlap = false;

    let push_world_aabb = |aabbs: &mut Vec<(f32, f32, f32, f32)>,
                           has_overlap: &mut bool,
                           world: Mat2D,
                           local: (f32, f32, f32, f32),
                           pad: f32| {
        if *has_overlap {
            return;
        }
        if aabbs.len() >= MAX_DISJOINT_PRIMS {
            *has_overlap = true;
            return;
        }
        let m = world.values();
        let (lx0, ly0, lx1, ly1) = local;
        if !lx0.is_finite()
            || !ly0.is_finite()
            || !lx1.is_finite()
            || !ly1.is_finite()
            || lx1 <= lx0
            || ly1 <= ly0
        {
            *has_overlap = true;
            return;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for (lx, ly) in [(lx0, ly0), (lx1, ly0), (lx0, ly1), (lx1, ly1)] {
            let px = m[0] * lx + m[2] * ly + m[4];
            let py = m[1] * lx + m[3] * ly + m[5];
            if !px.is_finite() || !py.is_finite() {
                *has_overlap = true;
                return;
            }
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
        }
        let b = (min_x - pad, min_y - pad, max_x + pad, max_y + pad);
        for &prev in aabbs.iter() {
            if b.0 < prev.2 && b.2 > prev.0 && b.1 < prev.3 && b.3 > prev.1 {
                *has_overlap = true;
                return;
            }
        }
        aabbs.push(b);
    };

    let mut stack = vec![owner];
    while let Some(node) = stack.pop() {
        let flags = tree.flags(node);
        if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0)) {
            continue;
        }
        if node != owner && transforms.effective_opacity(node) <= 0.0 {
            continue;
        }
        let kind = tree.kind(node);
        if kind == NodeKind::Box {
            let box_id = BoxId(tree.payload(node));
            let fo = layout.fade_outside(box_id);
            if node != owner {
                if fo == 3 {
                    // For non-full owners, `fade_outside == 3` paints outside `PushIsolation`.
                    // For full/viewport owners, it remains inside the owner's bracket so
                    // bypass isolation to avoid fading an above-list overlay.
                    if owner_is_full {
                        return false;
                    }
                    continue;
                }
                if fo == 2 {
                    // Held lower backdrop intentionally bypasses ancestor opacity.
                    return false;
                }
            }
            // When the host does not support interleaved ORE replay, canvas segments
            // execute before `open_screen_and_ore`, so capturing an ORE-backed subtree
            // into an isolation canvas would sample stale/uninitialized output.
            // Interleaved ORE hosts flush ORE segments before sampling inside captures.
            let flight_ov = flights.render_override(node);
            let flight_filter_blur = flight_ov.and_then(|o| o.filter_blur);
            let flight_backdrop_blur = flight_ov.and_then(|o| o.backdrop_blur);
            let has_flight_shadow = flight_ov.is_some_and(|o| o.shadow.is_some());
            let has_shader_paint = shaders.owner_paint_awake(node, tree).is_some();
            let has_shader_effect = !collect_direct_shader_effects(tree, shaders, node).is_empty();
            let has_elem_filter = filters
                .active_element_filter_for(node, tree, flight_filter_blur)
                .is_some();
            if !allow_nested_filters && (has_shader_paint || has_shader_effect || has_elem_filter) {
                return false;
            }
            if has_shader_effect || has_elem_filter {
                has_overlap = true;
            }
            if tree.node_is_css_visible(node) {
                let mut box_paint_count = 0u32;
                let mut non_src_over = false;
                let mut has_solid_fill = false;
                for &pid in layout.box_paints(box_id) {
                    if let Some(p) = shapes.paint(pid)
                        && p.visible
                    {
                        box_paint_count = box_paint_count.saturating_add(1);
                        if p.blend_mode != BlendMode::SrcOver {
                            non_src_over = true;
                        }
                        if matches!(p.kind, PaintKind::Fill { .. })
                            && p.gradient.is_none()
                            && p.feather.is_none()
                            && p.shadow_spread.abs() <= 1e-4
                            && !p.has_box_border
                        {
                            has_solid_fill = true;
                        }
                    }
                }
                if has_shader_paint {
                    box_paint_count = box_paint_count.saturating_add(1);
                }
                if !has_solid_fill
                    && (layout.press_bg_color(box_id).is_some()
                        || layout.hover_bg_color(box_id).is_some())
                {
                    box_paint_count = box_paint_count.saturating_add(1);
                }
                if layout.focus_ring_color(box_id).is_some() {
                    box_paint_count = box_paint_count.saturating_add(1);
                }
                let has_backdrop = filters
                    .active_backdrop_filter_for(node, tree, flight_backdrop_blur)
                    .is_some();
                if has_backdrop {
                    box_paint_count = box_paint_count.saturating_add(1);
                }
                if box_paint_count >= 2
                    || non_src_over
                    || has_backdrop
                    || has_flight_shadow
                {
                    has_overlap = true;
                } else if box_paint_count == 1 && !has_overlap {
                    let r = layout.solved_rect(box_id);
                    let local = box_local_paint_bounds_with_shadows(
                        tree, layout, shapes, node, r.width, r.height,
                    );
                    let world = box_effective_world(transforms, layout, node, box_id);
                    push_world_aabb(&mut aabbs, &mut has_overlap, world, local, 0.5);
                }
            }
        } else if kind == NodeKind::ShaderEffect {
            if shaders.is_effect_active(ShaderId(tree.payload(node))) {
                if !allow_nested_filters {
                    return false;
                }
                has_overlap = true;
            }
        } else if matches!(
            kind,
            NodeKind::ShaderDrawable
                | NodeKind::ShaderPaint
                | NodeKind::Model3d
                | NodeKind::Scene3d
        ) {
            if !allow_nested_filters {
                return false;
            }
            if tree.node_is_css_visible(node) && !has_overlap {
                match kind {
                    NodeKind::ShaderDrawable | NodeKind::Model3d => {
                        let (sw, sh) = shader_node_dimensions(tree, layout, transforms, node);
                        if sw > 0.0 && sh > 0.0 {
                            push_world_aabb(
                                &mut aabbs,
                                &mut has_overlap,
                                transforms.world(node),
                                (0.0, 0.0, sw, sh),
                                0.5,
                            );
                        }
                    }
                    NodeKind::Scene3d => {
                        let (sw, sh) = crate::scene3d::resolve_scene3d_dimensions(
                            tree, layout, transforms, node,
                        );
                        if sw > 0.0 && sh > 0.0 {
                            push_world_aabb(
                                &mut aabbs,
                                &mut has_overlap,
                                transforms.world(node),
                                (0.0, 0.0, sw, sh),
                                0.5,
                            );
                        }
                    }
                    NodeKind::ShaderPaint => {
                        // Accounted for on its owning `Box`, `Shape`, or `Text` node.
                    }
                    _ => {}
                }
            }
        } else if tree.node_is_css_visible(node) {
            match kind {
                NodeKind::ScriptedDrawable | NodeKind::ScriptedLayout | NodeKind::TextInput => {
                    // Scripts and TextInput (selection + glyphs + caret) can emit
                    // multiple overlapping primitives in one draw.
                    has_overlap = true;
                }
                NodeKind::Shape => {
                    let shader_paint = shaders.owner_paint_awake(node, tree);
                    if !allow_nested_filters && shader_paint.is_some() {
                        return false;
                    }
                    let shape_id = ShapeId(tree.payload(node));
                    let (mut shape_paints, mut non_src_over) =
                        shapes.shape(shape_id).map_or((0u32, false), |s| {
                            let mut count = 0u32;
                            let mut non_so = false;
                            for &pid in &s.paints {
                                if let Some(p) = shapes.paint(pid)
                                    && p.visible
                                {
                                    count = count.saturating_add(1);
                                    if p.blend_mode != BlendMode::SrcOver {
                                        non_so = true;
                                    }
                                }
                            }
                            (count, non_so)
                        });
                    if let Some(sp_id) = shader_paint {
                        shape_paints = shape_paints.saturating_add(1);
                        if shape_shader_paint_stroke_ribbon(shapes, shaders, shape_id, sp_id)
                            .is_some()
                        {
                            non_src_over = true;
                        }
                    }
                    if shape_paints >= 2 || non_src_over {
                        has_overlap = true;
                    } else if shape_paints == 1 && !has_overlap {
                        if let Some(local) = shape_local_paint_bounds(shapes, shape_id) {
                            push_world_aabb(
                                &mut aabbs,
                                &mut has_overlap,
                                transforms.world(node),
                                local,
                                0.5,
                            );
                        } else {
                            has_overlap = true;
                        }
                    }
                }
                NodeKind::Text => {
                    let has_shader_paint = shaders.owner_paint_awake(node, tree).is_some();
                    if !allow_nested_filters && has_shader_paint {
                        return false;
                    }
                    let tid = TextId(tree.payload(node));
                    let (max_style_paints, requires_iso) =
                        texts.text(tid).map_or((1u32, false), |t| {
                            let mut max_p = 1u32;
                            let mut force = !t.modifier_groups.is_empty()
                                || t.render_styles.len() >= 2
                                || has_shader_paint;
                            for &sid in &t.styles {
                                if let Some(st) = texts.style(sid) {
                                    let mut p_cnt = 0u32;
                                    for &pid in &st.paints {
                                        if let Some(p) = shapes.paint(pid)
                                            && p.visible
                                        {
                                            p_cnt = p_cnt.saturating_add(1);
                                            if p.blend_mode != BlendMode::SrcOver
                                                || matches!(p.kind, PaintKind::Stroke { .. })
                                                || p.feather.is_some_and(|f| f.enabled)
                                            {
                                                force = true;
                                            }
                                        }
                                    }
                                    max_p = max_p.max(p_cnt);
                                }
                            }
                            (max_p, force)
                        });
                    if max_style_paints >= 2 || requires_iso {
                        has_overlap = true;
                    } else if !has_overlap {
                        let r = layout.leaf_solved_rect(node);
                        let (tw, th) = if r.width > 0.0 && r.height > 0.0 {
                            (r.width, r.height)
                        } else if let Some(t) = texts.text(tid) {
                            (t.width.max(0.0), t.height.max(0.0))
                        } else {
                            (0.0, 0.0)
                        };
                        if tw > 0.0 && th > 0.0 {
                            push_world_aabb(
                                &mut aabbs,
                                &mut has_overlap,
                                transforms.world(node),
                                (0.0, 0.0, tw, th),
                                0.5,
                            );
                        } else {
                            has_overlap = true;
                        }
                    }
                }
                NodeKind::Image => {
                    let img_id = ImageId(tree.payload(node));
                    if let Some(entry) = media.image(img_id) {
                        if entry.blend_mode != BlendMode::SrcOver {
                            has_overlap = true;
                        } else if !has_overlap
                            && let Some((asset, draw_world)) =
                                media.draw_transform(img_id, transforms.world(node))
                        {
                            let nat_w = asset.width() as f32;
                            let nat_h = asset.height() as f32;
                            push_world_aabb(
                                &mut aabbs,
                                &mut has_overlap,
                                draw_world,
                                (0.0, 0.0, nat_w, nat_h),
                                0.5,
                            );
                        }
                    }
                }
                NodeKind::Video => {
                    let vid_id = VideoId(tree.payload(node));
                    if let Some(entry) = videos.video(vid_id) {
                        if entry.blend_mode != BlendMode::SrcOver {
                            has_overlap = true;
                        } else if !has_overlap
                            && let Some((asset, draw_world)) =
                                videos.draw_transform(vid_id, transforms.world(node))
                        {
                            let nat_w = asset.width() as f32;
                            let nat_h = asset.height() as f32;
                            push_world_aabb(
                                &mut aabbs,
                                &mut has_overlap,
                                draw_world,
                                (0.0, 0.0, nat_w, nat_h),
                                0.5,
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        let mut ch = tree.first_child(node);
        while ch.is_some() {
            stack.push(ch);
            ch = tree.next_sibling(ch);
        }
    }
    has_overlap
}

/// Projects the root viewport `[0..vw, 0..vh]` into a shader's local space and
/// clamps to `[0..w, 0..h]`. Returns `None` when the root viewport is uninitialized
/// (synthetic unit tests) or `world` is singular.
fn compute_shader_visible_local_bounds(
    transforms: &TransformTable,
    world: Mat2D,
    w: f32,
    h: f32,
) -> Option<(f32, f32, f32, f32)> {
    let vw = transforms
        .width
        .get(NodeIdx::ROOT.as_usize())
        .copied()
        .unwrap_or(0.0);
    let vh = transforms
        .height
        .get(NodeIdx::ROOT.as_usize())
        .copied()
        .unwrap_or(0.0);
    if vw <= 0.0 || vh <= 0.0 {
        return None;
    }
    let mut inv = Mat2D::default();
    if !world.invert(&mut inv) {
        return None;
    }
    let m = inv.values();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (vx, vy) in [(0.0, 0.0), (vw, 0.0), (0.0, vh), (vw, vh)] {
        let lx = m[0] * vx + m[2] * vy + m[4];
        let ly = m[1] * vx + m[3] * vy + m[5];
        if !lx.is_finite() || !ly.is_finite() {
            return None;
        }
        min_x = min_x.min(lx);
        min_y = min_y.min(ly);
        max_x = max_x.max(lx);
        max_y = max_y.max(ly);
    }
    let cx0 = min_x.clamp(0.0, w);
    let cy0 = min_y.clamp(0.0, h);
    let cx1 = max_x.clamp(0.0, w);
    let cy1 = max_y.clamp(0.0, h);
    Some((cx0, cy0, cx1, cy1))
}

/// Returns `true` if `PushClipBox` for `(node, box_id)` is guaranteed to cover
/// the entire world-space rectangle `rect` (`[rx0, ry0, rx1, ry1]`) on every
/// clipped axis, with no rounded inner corner quadrant intersecting `rect` and
/// accounting for sub-pixel antialiasing headroom on fractional clip edges.
#[allow(clippy::too_many_arguments)]
fn clip_box_covers_world_rect(
    transforms: &TransformTable,
    layout: &LayoutTable,
    node: NodeIdx,
    box_id: BoxId,
    rect: [f32; 4],
    scene_sx: f32,
    scene_sy: f32,
) -> bool {
    let world = transforms.world(node);
    let m = world.values();
    if m[1].abs() > 1e-5 || m[2].abs() > 1e-5 {
        return false;
    }
    let clip_axes = layout.box_overflow_axes(box_id);
    let axes = if clip_axes.0 || clip_axes.1 {
        clip_axes
    } else {
        (true, true)
    };
    let border = layout.solved_border(box_id);
    let radii = layout.box_radii(box_id);
    let (clip_box, inner) = if layout.clips_to_content_box(box_id) {
        let pad = layout.solved_padding(box_id);
        let inset = [
            border[0] + pad[0],
            border[1] + pad[1],
            border[2] + pad[2],
            border[3] + pad[3],
        ];
        (layout.box_content_box(box_id), inner_radii(radii, inset))
    } else {
        (layout.box_padding_box(box_id), inner_radii(radii, border))
    };
    let px_pad_x = 1.0 / scene_sx.max(1e-3);
    let px_pad_y = 1.0 / scene_sy.max(1e-3);
    let mut cx0 = f32::NEG_INFINITY;
    let mut cx1 = f32::INFINITY;
    let mut cy0 = f32::NEG_INFINITY;
    let mut cy1 = f32::INFINITY;
    if axes.0 {
        if clip_box.max_x <= clip_box.min_x {
            return false;
        }
        let x0 = m[0] * clip_box.min_x + m[4];
        let x1 = m[0] * clip_box.max_x + m[4];
        if !x0.is_finite() || !x1.is_finite() {
            return false;
        }
        cx0 = x0.min(x1);
        cx1 = x0.max(x1);
        let lo_margin = if (cx0 * scene_sx - (cx0 * scene_sx).round()).abs() <= 1e-3 {
            0.0
        } else {
            px_pad_x
        };
        let hi_margin = if (cx1 * scene_sx - (cx1 * scene_sx).round()).abs() <= 1e-3 {
            0.0
        } else {
            px_pad_x
        };
        if cx0 + lo_margin > rect[0] || cx1 - hi_margin < rect[2] {
            return false;
        }
    }
    if axes.1 {
        if clip_box.max_y <= clip_box.min_y {
            return false;
        }
        let y0 = m[3] * clip_box.min_y + m[5];
        let y1 = m[3] * clip_box.max_y + m[5];
        if !y0.is_finite() || !y1.is_finite() {
            return false;
        }
        cy0 = y0.min(y1);
        cy1 = y0.max(y1);
        let lo_margin = if (cy0 * scene_sy - (cy0 * scene_sy).round()).abs() <= 1e-3 {
            0.0
        } else {
            px_pad_y
        };
        let hi_margin = if (cy1 * scene_sy - (cy1 * scene_sy).round()).abs() <= 1e-3 {
            0.0
        } else {
            px_pad_y
        };
        if cy0 + lo_margin > rect[1] || cy1 - hi_margin < rect[3] {
            return false;
        }
    }
    if axes.0 && axes.1 && !inner.iter().all(|r| r.x <= 0.0 || r.y <= 0.0) {
        if m[0] < 0.0 || m[3] < 0.0 {
            return false;
        }
        let sx = m[0];
        let sy = m[3];
        let corner_boxes = [
            (
                inner[0],
                [
                    cx0,
                    cy0,
                    cx0 + inner[0].x * sx + px_pad_x,
                    cy0 + inner[0].y * sy + px_pad_y,
                ],
            ),
            (
                inner[1],
                [
                    cx1 - inner[1].x * sx - px_pad_x,
                    cy0,
                    cx1,
                    cy0 + inner[1].y * sy + px_pad_y,
                ],
            ),
            (
                inner[2],
                [
                    cx1 - inner[2].x * sx - px_pad_x,
                    cy1 - inner[2].y * sy - px_pad_y,
                    cx1,
                    cy1,
                ],
            ),
            (
                inner[3],
                [
                    cx0,
                    cy1 - inner[3].y * sy - px_pad_y,
                    cx0 + inner[3].x * sx + px_pad_x,
                    cy1,
                ],
            ),
        ];
        for (r, cbox) in corner_boxes {
            if r.x > 0.0 && r.y > 0.0 && rects_overlap(cbox, rect) {
                return false;
            }
        }
    }
    true
}

/// Returns `true` if `PushClipBox` for `(node, box_id)` is guaranteed to cover
/// the entire root viewport `[0..vw, 0..vh]` on every clipped axis with zero
/// inner corner radii. Mirrors [`DrawOrder::apply_clip_box`] exactly: uses
/// `transforms.world(node)` (not `box_effective_world`), `box_content_box` vs
/// `box_padding_box`, `inner_radii`, and `box_overflow_axes`.
fn clip_box_covers_full_viewport(
    transforms: &TransformTable,
    layout: &LayoutTable,
    node: NodeIdx,
    box_id: BoxId,
    vw: f32,
    vh: f32,
) -> bool {
    let world = transforms.world(node);
    let m = world.values();
    if m[1].abs() > 1e-5 || m[2].abs() > 1e-5 {
        return false;
    }
    let clip_axes = layout.box_overflow_axes(box_id);
    let axes = if clip_axes.0 || clip_axes.1 {
        clip_axes
    } else {
        (true, true)
    };
    let border = layout.solved_border(box_id);
    let radii = layout.box_radii(box_id);
    let (clip_box, inner) = if layout.clips_to_content_box(box_id) {
        let pad = layout.solved_padding(box_id);
        let inset = [
            border[0] + pad[0],
            border[1] + pad[1],
            border[2] + pad[2],
            border[3] + pad[3],
        ];
        (layout.box_content_box(box_id), inner_radii(radii, inset))
    } else {
        (layout.box_padding_box(box_id), inner_radii(radii, border))
    };
    if axes.0 && axes.1 && !inner.iter().all(|r| r.x <= 0.0 || r.y <= 0.0) {
        return false;
    }
    if axes.0 {
        if clip_box.max_x <= clip_box.min_x {
            return false;
        }
        let x0 = m[0] * clip_box.min_x + m[4];
        let x1 = m[0] * clip_box.max_x + m[4];
        if !x0.is_finite() || !x1.is_finite() || x0.min(x1) > 0.0 || x0.max(x1) < vw {
            return false;
        }
    }
    if axes.1 {
        if clip_box.max_y <= clip_box.min_y {
            return false;
        }
        let y0 = m[3] * clip_box.min_y + m[5];
        let y1 = m[3] * clip_box.max_y + m[5];
        if !y0.is_finite() || !y1.is_finite() || y0.min(y1) > 0.0 || y0.max(y1) < vh {
            return false;
        }
    }
    true
}

/// Returns `true` if `box_id` at `node` covers the entire root viewport
/// `[0..vw, 0..vh]` as an axis-aligned rectangle with zero border-radius.
fn box_covers_full_viewport_rect(
    transforms: &TransformTable,
    layout: &LayoutTable,
    node: NodeIdx,
    box_id: BoxId,
    vw: f32,
    vh: f32,
) -> bool {
    if !layout
        .box_radii(box_id)
        .iter()
        .all(|r| r.x <= 0.0 || r.y <= 0.0)
    {
        return false;
    }
    let rect = layout.solved_rect(box_id);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return false;
    }
    let world = box_effective_world(transforms, layout, node, box_id);
    let m = world.values();
    if m[1].abs() > 1e-5 || m[2].abs() > 1e-5 {
        return false;
    }
    let x0 = m[4];
    let x1 = m[0] * rect.width + m[4];
    let y0 = m[5];
    let y1 = m[3] * rect.height + m[5];
    if !x0.is_finite() || !x1.is_finite() || !y0.is_finite() || !y1.is_finite() {
        return false;
    }
    x0.min(x1) <= 0.0 && x0.max(x1) >= vw && y0.min(y1) <= 0.0 && y0.max(y1) >= vh
}

#[allow(clippy::too_many_arguments)]
fn box_is_full_viewport_opaque_occluder(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    flights: &FlightTable,
    node: NodeIdx,
    box_id: BoxId,
    vw: f32,
    vh: f32,
) -> bool {
    if !node_is_drawable(tree, node) {
        return false;
    }
    let opacity =
        effective_box_draw_opacity(tree, transforms, layout, flights, node, box_id, 1.0, None);
    if opacity < 1.0 - (0.5 / 255.0) {
        return false;
    }
    if !box_covers_full_viewport_rect(transforms, layout, node, box_id, vw, vh) {
        return false;
    }
    if layout
        .press_bg_color(box_id)
        .is_some_and(|c| (c >> 24) < 0xFF)
        || layout
            .hover_bg_color(box_id)
            .is_some_and(|c| (c >> 24) < 0xFF)
    {
        return false;
    }
    layout.box_paints(box_id).iter().any(|&pid| {
        shapes.paint(pid).is_some_and(|p| {
            p.visible
                && matches!(p.kind, PaintKind::Fill { .. })
                && p.gradient.is_none()
                && p.feather.is_none()
                && !p.has_box_border
                && p.shadow_spread.abs() <= 1e-4
                && p.blend_mode == BlendMode::SrcOver
                && (p.color >> 24) == 0xFF
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn ctx_contains_full_viewport_occluder(
    ctxs: &[StackingCtx],
    ctx_id: StackingCtxId,
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    flights: &FlightTable,
    vw: f32,
    vh: f32,
    depth: u8,
) -> bool {
    if depth >= 8 {
        return false;
    }
    let Some(ctx) = ctxs.get(ctx_id.as_usize()).filter(|c| c.alive) else {
        return false;
    };
    let mut blocked_stack: Vec<bool> = Vec::new();
    let mut blocked_count = 0usize;
    for &op in &ctx.items {
        match op {
            DrawOp::PushIsolation { node } => {
                let opaque = node_is_drawable(tree, node)
                    && transforms.render_opacity(node) >= 1.0 - (0.5 / 255.0)
                    && flights
                        .render_override(node)
                        .and_then(|o| o.opacity)
                        .unwrap_or(1.0)
                        >= 1.0 - (0.5 / 255.0);
                let blocks = !opaque;
                if blocks {
                    blocked_count = blocked_count.saturating_add(1);
                }
                blocked_stack.push(blocks);
            }
            DrawOp::PushClipBox { node, box_id } => {
                let covers = node_is_drawable(tree, node)
                    && clip_box_covers_full_viewport(transforms, layout, node, box_id, vw, vh);
                let blocks = !covers;
                if blocks {
                    blocked_count = blocked_count.saturating_add(1);
                }
                blocked_stack.push(blocks);
            }
            DrawOp::PushShapeClip { .. }
            | DrawOp::PushFilter { .. }
            | DrawOp::PushShaderEffect { .. }
            | DrawOp::PushBackdropRoot { .. } => {
                blocked_count = blocked_count.saturating_add(1);
                blocked_stack.push(true);
            }
            DrawOp::PopClip
            | DrawOp::PopIsolation { .. }
            | DrawOp::PopFilter { .. }
            | DrawOp::PopShaderEffect { .. }
            | DrawOp::PopBackdropRoot { .. } => {
                if let Some(was_blocked) = blocked_stack.pop()
                    && was_blocked
                {
                    blocked_count = blocked_count.saturating_sub(1);
                }
            }
            DrawOp::BoxPaint { node, box_id } if blocked_count == 0 => {
                if box_is_full_viewport_opaque_occluder(
                    tree, transforms, layout, shapes, flights, node, box_id, vw, vh,
                ) {
                    return true;
                }
            }
            DrawOp::ChildCtx(child_id)
                if blocked_count == 0
                    && ctx_contains_full_viewport_occluder(
                        ctxs,
                        child_id,
                        tree,
                        transforms,
                        layout,
                        shapes,
                        flights,
                        vw,
                        vh,
                        depth.saturating_add(1),
                    ) =>
            {
                return true;
            }
            _ => {}
        }
    }
    false
}

/// Finds the latest top-level item index in `ctx_id` that is guaranteed to paint
/// an opaque full-viewport rectangle covering `[0..vw, 0..vh]`. Sibling items
/// strictly before this index (with no lifted flights, scripts, or feedback
/// shaders) are completely occluded and skipped.
fn find_ctx_full_viewport_occluder(
    ctxs: &[StackingCtx],
    ctx_id: StackingCtxId,
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    flights: &FlightTable,
) -> usize {
    let vw = transforms
        .width
        .get(NodeIdx::ROOT.as_usize())
        .copied()
        .unwrap_or(0.0);
    let vh = transforms
        .height
        .get(NodeIdx::ROOT.as_usize())
        .copied()
        .unwrap_or(0.0);
    if vw <= 0.0 || vh <= 0.0 {
        return 0;
    }
    let Some(ctx) = ctxs.get(ctx_id.as_usize()).filter(|c| c.alive) else {
        return 0;
    };
    if ctx.items.len() < 2 {
        return 0;
    }
    let mut bracket_depth = 0usize;
    let mut best_idx = 0usize;
    for (idx, &op) in ctx.items.iter().enumerate() {
        match op {
            DrawOp::PushClipBox { .. }
            | DrawOp::PushShapeClip { .. }
            | DrawOp::PushIsolation { .. }
            | DrawOp::PushFilter { .. }
            | DrawOp::PushShaderEffect { .. }
            | DrawOp::PushBackdropRoot { .. } => {
                bracket_depth = bracket_depth.saturating_add(1);
            }
            DrawOp::PopClip
            | DrawOp::PopIsolation { .. }
            | DrawOp::PopFilter { .. }
            | DrawOp::PopShaderEffect { .. }
            | DrawOp::PopBackdropRoot { .. } => {
                bracket_depth = bracket_depth.saturating_sub(1);
            }
            DrawOp::BoxPaint { node, box_id } if bracket_depth == 0 && idx > 0 => {
                if box_is_full_viewport_opaque_occluder(
                    tree, transforms, layout, shapes, flights, node, box_id, vw, vh,
                ) {
                    best_idx = idx;
                }
            }
            DrawOp::ChildCtx(cid)
                if bracket_depth == 0
                    && idx > 0
                    && ctx_contains_full_viewport_occluder(
                        ctxs, cid, tree, transforms, layout, shapes, flights, vw, vh, 0,
                    ) =>
            {
                best_idx = idx;
            }
            _ => {}
        }
    }
    best_idx
}

#[inline]
fn node_has_feedback_shader_paint(shaders: &ShaderTable, node: NodeIdx) -> bool {
    shaders
        .owner_paint(node)
        .is_some_and(|sp| shaders.shader_uses_feedback(sp))
}

fn ctx_safe_to_occlude(
    ctxs: &[StackingCtx],
    ctx_id: StackingCtxId,
    shaders: &ShaderTable,
    depth: u8,
) -> bool {
    if depth >= 16 {
        return false;
    }
    let Some(ctx) = ctxs.get(ctx_id.as_usize()).filter(|c| c.alive) else {
        return true;
    };
    for &op in &ctx.items {
        match op {
            DrawOp::LiftedFlight(_) | DrawOp::Scripted { .. } => return false,
            DrawOp::BoxPaint { node, .. }
            | DrawOp::Shape { node, .. }
            | DrawOp::Text { node, .. }
                if node_has_feedback_shader_paint(shaders, node) =>
            {
                return false;
            }
            DrawOp::Shader { shader_id, .. }
            | DrawOp::PushShaderEffect { shader_id, .. }
            | DrawOp::PopShaderEffect { shader_id, .. } => {
                if shaders.shader_uses_feedback(shader_id) {
                    return false;
                }
            }
            DrawOp::ChildCtx(child_id)
                if !ctx_safe_to_occlude(ctxs, child_id, shaders, depth.saturating_add(1)) =>
            {
                return false;
            }
            _ => {}
        }
    }
    true
}

fn op_safe_to_occlude(ctxs: &[StackingCtx], op: DrawOp, shaders: &ShaderTable) -> bool {
    match op {
        DrawOp::BoxPaint { node, .. }
        | DrawOp::Shape { node, .. }
        | DrawOp::Text { node, .. } => !node_has_feedback_shader_paint(shaders, node),
        DrawOp::TextInput { .. }
        | DrawOp::Image { .. }
        | DrawOp::Video { .. }
        | DrawOp::Model3d { .. }
        | DrawOp::Scene3d { .. } => true,
        DrawOp::Shader { shader_id, .. } => !shaders.shader_uses_feedback(shader_id),
        DrawOp::ChildCtx(cid) => ctx_safe_to_occlude(ctxs, cid, shaders, 0),
        _ => false,
    }
}

/// If `items[start]` is a `PushClipBox` / `PushShapeClip` whose matching `PopClip`
/// occurs strictly before `occluded_before` and every op inside the clip span is
/// safe to occlude (no lifted flights, scripts, feedback shaders, or offscreen
/// effect brackets), returns the index of the matching `PopClip` so the entire
/// clipped span can be skipped cleanly.
fn find_occludable_clip_span_end(
    ctxs: &[StackingCtx],
    items: &[DrawOp],
    start: usize,
    occluded_before: usize,
    shaders: &ShaderTable,
) -> Option<usize> {
    let mut depth = 0usize;
    let end = occluded_before.min(items.len());
    for (idx, &op) in items.iter().enumerate().take(end).skip(start) {
        match op {
            DrawOp::PushClipBox { .. } | DrawOp::PushShapeClip { .. } => {
                depth = depth.saturating_add(1);
            }
            DrawOp::PopClip => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some(idx);
                }
            }
            DrawOp::PushIsolation { .. }
            | DrawOp::PopIsolation { .. }
            | DrawOp::PushFilter { .. }
            | DrawOp::PopFilter { .. }
            | DrawOp::PushShaderEffect { .. }
            | DrawOp::PopShaderEffect { .. }
            | DrawOp::PushBackdropRoot { .. }
            | DrawOp::PopBackdropRoot { .. } => return None,
            _ => {
                if !op_safe_to_occlude(ctxs, op, shaders) {
                    return None;
                }
            }
        }
    }
    None
}

/// Returns the world transform of a CSS box including any active `:active`
/// `pressScale` center-scaling, used consistently by both `BoxPaint` and
/// `backdrop-filter` ROI calculation.
fn box_effective_world(
    transforms: &TransformTable,
    layout: &LayoutTable,
    node: NodeIdx,
    box_id: BoxId,
) -> Mat2D {
    let mut world = transforms.world(node);
    let press_amount = layout.press_amount(box_id);
    if press_amount > 0.0
        && let Some(ps) = layout.press_scale(box_id)
    {
        let scale = 1.0 + (ps - 1.0) * press_amount;
        if (scale - 1.0).abs() > 1e-6 {
            let rect = layout.solved_rect(box_id);
            let cx = rect.width * 0.5;
            let cy = rect.height * 0.5;
            let scale_about_center = Mat2D::new(
                scale,
                0.0,
                0.0,
                scale,
                cx * (1.0 - scale),
                cy * (1.0 - scale),
            );
            world = world * scale_about_center;
        }
    }
    world
}

/// Computes the effective draw opacity of a CSS box (matching `DrawOp::BoxPaint`),
/// including flight overrides, hover opacity, press opacity, and isolation divisor.
#[allow(clippy::too_many_arguments)]
fn effective_box_draw_opacity(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    flights: &FlightTable,
    node: NodeIdx,
    box_id: BoxId,
    capture_opacity_divisor: f32,
    active_isolation_owner: Option<NodeIdx>,
) -> f32 {
    let press_amount = layout.press_amount(box_id);
    let press_opacity = if press_amount > 0.0
        && let Some(po) = layout.press_opacity(box_id)
    {
        (1.0 + (po - 1.0) * press_amount).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let flight_override = flights.render_override(node);
    let base_opacity = if active_isolation_owner == Some(node) {
        layout.effective_hover_opacity(tree, node)
    } else if let Some(fo) = flight_override.and_then(|o| o.opacity) {
        let raw = fo * layout.effective_hover_opacity(tree, node);
        if capture_opacity_divisor < 1.0 && capture_opacity_divisor > 0.0 {
            (raw / capture_opacity_divisor).clamp(0.0, 1.0)
        } else {
            raw
        }
    } else if layout.fade_outside(box_id) >= 2 {
        let raw = transforms.effective_opacity(node) * layout.effective_hover_opacity(tree, node);
        if capture_opacity_divisor < 1.0 && capture_opacity_divisor > 0.0 {
            (raw / capture_opacity_divisor).clamp(0.0, 1.0)
        } else {
            raw
        }
    } else {
        let raw = transforms.render_opacity(node) * layout.effective_hover_opacity(tree, node);
        if capture_opacity_divisor < 1.0 && capture_opacity_divisor > 0.0 {
            (raw / capture_opacity_divisor).clamp(0.0, 1.0)
        } else {
            raw
        }
    };
    base_opacity * press_opacity
}

/// Returns the effective Backdrop Root nesting depth for `node`, accounting for
/// both captured Backdrop Roots and non-capturing depth-limit sentinels while
/// skipping any capture owned by `node` itself.
fn effective_backdrop_depth(stack: &[ActiveOffscreenCapture], node: NodeIdx) -> u8 {
    stack
        .iter()
        .rev()
        .find(|c| match c.kind {
            CaptureKind::BackdropRoot { node: owner }
            | CaptureKind::Isolation(owner)
            | CaptureKind::Filter { node: owner, .. }
            | CaptureKind::ShaderEffect { node: owner, .. } => owner != node,
        })
        .map_or(0, |c| c.backdrop_depth)
}

/// Returns the index of the innermost active Backdrop Root capture for `node`
/// (skipping any capture owned by `node` itself so a box with `opacity < 1`,
/// `filter:`, `ShaderEffect`, or nested `BackdropRoot` still samples its
/// enclosing Backdrop Root).
fn find_backdrop_root_index(stack: &[ActiveOffscreenCapture], node: NodeIdx) -> Option<usize> {
    stack.iter().rposition(|c| {
        if c.canvas.is_none() {
            return false;
        }
        match c.kind {
            CaptureKind::BackdropRoot { node: owner }
            | CaptureKind::Isolation(owner)
            | CaptureKind::Filter { node: owner, .. }
            | CaptureKind::ShaderEffect { node: owner, .. } => owner != node,
        }
    })
}

/// Returns `Some((box_id, filter_id))` when `owner` is a visible `NodeKind::Box`
/// eligible for sibling backdrop coalescing (active `backdrop-filter:`, no
/// separate element `filter:`, `ShaderEffect`, `opacity < 1` capture, or nested
/// descendant `backdrop-filter`).
fn coalesceable_backdrop_owner(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    flights: &FlightTable,
    owner: NodeIdx,
) -> Option<(BoxId, FilterId)> {
    if owner == NodeIdx::ROOT || tree.kind(owner) != NodeKind::Box {
        return None;
    }
    let flags = tree.flags(owner);
    if flags.intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0))
        || !tree.node_is_css_visible(owner)
    {
        return None;
    }
    let box_id = BoxId(tree.payload(owner));
    if effective_box_draw_opacity(tree, transforms, layout, flights, owner, box_id, 1.0, None)
        <= 0.0
    {
        return None;
    }
    if !collect_direct_shader_effects(tree, shaders, owner).is_empty()
        || filters
            .active_element_filter_for(
                owner,
                tree,
                flights.render_override(owner).and_then(|o| o.filter_blur),
            )
            .is_some()
        || node_has_opacity_isolation(tree, layout, transforms, owner)
        || filters.subtree_has_active_backdrop_filter(owner, tree, flights)
    {
        return None;
    }
    let fid = filters.active_backdrop_filter_for(
        owner,
        tree,
        flights.render_override(owner).and_then(|o| o.backdrop_blur),
    )?;
    Some((box_id, fid))
}

/// Maps a box's local rect `(0..w, 0..h)` into capture device pixels `[x0, y0, x1, y1]`.
fn backdrop_box_capture_rect(
    transforms: &TransformTable,
    layout: &LayoutTable,
    node: NodeIdx,
    box_id: BoxId,
    capture_xform: Mat2D,
) -> Option<[f32; 4]> {
    let rect = layout.solved_rect(box_id);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    let xform = capture_xform * box_effective_world(transforms, layout, node, box_id);
    let m = xform.values();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (lx, ly) in [
        (0.0, 0.0),
        (rect.width, 0.0),
        (0.0, rect.height),
        (rect.width, rect.height),
    ] {
        let px = m[0] * lx + m[2] * ly + m[4];
        let py = m[1] * lx + m[3] * ly + m[5];
        if px.is_finite() && py.is_finite() {
            min_x = min_x.min(px);
            min_y = min_y.min(py);
            max_x = max_x.max(px);
            max_y = max_y.max(py);
        }
    }
    if min_x < max_x && min_y < max_y {
        Some([min_x, min_y, max_x, max_y])
    } else {
        None
    }
}

/// Computes the `2^k` device-pixel grid-snapped ROI (`halo = ceil(blur_px * 1.5)`)
/// inside the active region `(act_w, act_h)` of a capture whose backing texture
/// has dimensions `(cap_w, cap_h)`, so scrolling glass elements have zero sub-pixel
/// shimmer and never sample into bucketed spare capacity.
#[allow(clippy::too_many_arguments)]
fn compute_backdrop_capture_roi(
    transforms: &TransformTable,
    layout: &LayoutTable,
    node: NodeIdx,
    box_id: BoxId,
    blur_pt: f32,
    min_decimation_k: u32,
    capture_xform: Mat2D,
    act_w: u32,
    act_h: u32,
    cap_w: u32,
    cap_h: u32,
    capture_scale: f32,
) -> Option<([f32; 4], [f32; 4], u32, u32)> {
    let [raw_x0, raw_y0, raw_x1, raw_y1] =
        backdrop_box_capture_rect(transforms, layout, node, box_id, capture_xform)?;
    let aw = act_w.min(cap_w) as f32;
    let ah = act_h.min(cap_h) as f32;
    let cw = cap_w as f32;
    let ch = cap_h as f32;
    if raw_x1 <= 0.0 || raw_y1 <= 0.0 || raw_x0 >= aw || raw_y0 >= ah {
        return None;
    }
    let blur_px = blur_pt * capture_scale.max(0.01);
    let schedule = nux_render_api::plan_gaussian_schedule(blur_px, min_decimation_k);
    let halo_px = (blur_px * 1.5).ceil();
    let step = (1u32 << schedule.decimation_k) as f32;
    let px0 = (((raw_x0 - halo_px) / step).floor() * step).clamp(0.0, aw);
    let py0 = (((raw_y0 - halo_px) / step).floor() * step).clamp(0.0, ah);
    let px1 = (((raw_x1 + halo_px) / step).ceil() * step).clamp(0.0, aw);
    let py1 = (((raw_y1 + halo_px) / step).ceil() * step).clamp(0.0, ah);
    let rw = px1 - px0;
    let rh = py1 - py0;
    if rw < 1.0 || rh < 1.0 {
        return None;
    }
    let roi_uv = [px0 / cw, py0 / ch, rw / cw, rh / ch];
    let out_w = rw.ceil().max(1.0) as u32;
    let out_h = rh.ceil().max(1.0) as u32;
    Some(([px0, py0, px1, py1], roi_uv, out_w, out_h))
}

/// Returns `true` when `DrawOp::BoxPaint { node, box_id }` is guaranteed to
/// emit zero pixels and zero `backdrop-filter:` composites (mirroring the
/// early-out conditions of `DrawOp::BoxPaint`).
#[allow(clippy::too_many_arguments)]
fn box_is_non_painting(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    input: &InputTable,
    flights: &FlightTable,
    node: NodeIdx,
    box_id: BoxId,
    capture_opacity_divisor: f32,
    active_isolation_owner: Option<NodeIdx>,
) -> bool {
    if !node_is_drawable(tree, node) {
        return true;
    }
    if effective_box_draw_opacity(
        tree,
        transforms,
        layout,
        flights,
        node,
        box_id,
        capture_opacity_divisor,
        active_isolation_owner,
    ) <= 0.0
    {
        return true;
    }
    let flight_bb = flights.render_override(node).and_then(|o| o.backdrop_blur);
    if filters
        .active_backdrop_filter_for(node, tree, flight_bb)
        .is_some()
    {
        return false;
    }
    if shaders.owner_paint_awake(node, tree).is_some() {
        return false;
    }
    let press_amount = layout.press_amount(box_id);
    if press_amount > 0.0 && layout.press_bg_color(box_id).is_some() {
        return false;
    }
    if layout.is_hovered(box_id) && layout.hover_bg_color(box_id).is_some() {
        return false;
    }
    if input.focused_node().is_some_and(|focused| {
        focused == node || (tree.is_idx_alive(focused) && tree.parent(focused) == node)
    }) && layout.focus_ring_color(box_id).is_some()
    {
        return false;
    }
    !layout
        .box_paints(box_id)
        .iter()
        .any(|&pid| shapes.paint(pid).is_some_and(|p| p.visible))
}

#[inline]
fn world_aabb_of_local(world: Mat2D, local: (f32, f32, f32, f32), pad: f32) -> Option<[f32; 4]> {
    let (lx0, ly0, lx1, ly1) = local;
    if !lx0.is_finite()
        || !ly0.is_finite()
        || !lx1.is_finite()
        || !ly1.is_finite()
        || lx1 < lx0
        || ly1 < ly0
    {
        return None;
    }
    let m = world.values();
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (lx, ly) in [(lx0, ly0), (lx1, ly0), (lx0, ly1), (lx1, ly1)] {
        let px = m[0] * lx + m[2] * ly + m[4];
        let py = m[1] * lx + m[3] * ly + m[5];
        if !px.is_finite() || !py.is_finite() {
            return None;
        }
        min_x = min_x.min(px);
        min_y = min_y.min(py);
        max_x = max_x.max(px);
        max_y = max_y.max(py);
    }
    if min_x <= max_x && min_y <= max_y {
        Some([min_x - pad, min_y - pad, max_x + pad, max_y + pad])
    } else {
        None
    }
}

/// Conservative world-space AABB of a single `BoxPaint`'s own painted surface
/// (border-box, visible shadows, focus ring, and active `LiveFlight` shadow).
fn box_own_world_aabb(
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    flights: &FlightTable,
    node: NodeIdx,
    box_id: BoxId,
) -> Option<[f32; 4]> {
    let rect = layout.solved_rect(box_id);
    let (mut min_x, mut min_y, mut max_x, mut max_y) =
        box_local_paint_bounds_with_shadows(tree, layout, shapes, node, rect.width, rect.height);
    if let Some(fs) = flights.render_override(node).and_then(|o| o.shadow) {
        let max_spread = layout
            .box_paints(box_id)
            .iter()
            .filter_map(|&pid| shapes.paint(pid))
            .filter(|p| p.visible)
            .map(|p| p.shadow_spread.max(0.0))
            .fold(0.0f32, f32::max);
        let expand = max_spread + fs.blur.max(0.0) * 3.0;
        min_x = min_x.min(fs.offset_x - expand);
        min_y = min_y.min(fs.offset_y - expand);
        max_x = max_x.max(rect.width.max(0.0) + fs.offset_x + expand);
        max_y = max_y.max(rect.height.max(0.0) + fs.offset_y + expand);
    }
    let world = box_effective_world(transforms, layout, node, box_id);
    world_aabb_of_local(world, (min_x, min_y, max_x, max_y), 1.0)
}

/// Checks whether a producer's world transform, logical dimensions, and active
/// pixel dimensions match the root `SceneTex` coordinate grid (`1:1` texel
/// density, strictly axis-aligned with positive scale, integer-aligned viewport
/// pixel origin). Returns `Some((world_rect, ox_px, oy_px))` when eligible.
#[allow(clippy::too_many_arguments)]
fn check_direct_ore_producer_transform(
    world: Mat2D,
    w: f32,
    h: f32,
    act_w: u32,
    act_h: u32,
    scene_sx: f32,
    scene_sy: f32,
) -> Option<([f32; 4], f32, f32)> {
    if !w.is_finite() || !h.is_finite() || w <= 0.0 || h <= 0.0 || act_w == 0 || act_h == 0 {
        return None;
    }
    let m = world.values();
    if !m.iter().all(|v| v.is_finite()) {
        return None;
    }
    // Reject any rotation, skew, or negative flip so separable H/V blur axes
    // and texel orientation match `SceneTex` identically.
    if m[1].abs() > 1e-5 || m[2].abs() > 1e-5 || m[0] <= 1e-5 || m[3] <= 1e-5 {
        return None;
    }
    let prod_world_w = w * m[0];
    let prod_world_h = h * m[3];
    if !prod_world_w.is_finite()
        || !prod_world_h.is_finite()
        || prod_world_w <= 0.0
        || prod_world_h <= 0.0
    {
        return None;
    }
    let expected_scene_w = prod_world_w * scene_sx;
    let expected_scene_h = prod_world_h * scene_sy;
    if !expected_scene_w.is_finite()
        || !expected_scene_h.is_finite()
        || (act_w as f32 - expected_scene_w).abs() > 1e-2
        || (act_h as f32 - expected_scene_h).abs() > 1e-2
    {
        return None;
    }
    let raw_ox = m[4] * scene_sx;
    let raw_oy = m[5] * scene_sy;
    let ox = raw_ox.round();
    let oy = raw_oy.round();
    if (raw_ox - ox).abs() > 1e-2 || (raw_oy - oy).abs() > 1e-2 {
        return None;
    }
    Some(([m[4], m[5], m[4] + prod_world_w, m[5] + prod_world_h], ox, oy))
}

struct DirectOreCandidate {
    key: DirectOreProducerKey,
    world_rect: [f32; 4],
    origin_px: (f32, f32),
    expected_active: (u32, u32),
    capture_target_px: Option<(u32, u32)>,
    capture_bucket_cap: Option<u64>,
    scene3d_dims: Option<(Scene3dId, f32, f32)>,
    needs_opaque_precheck: bool,
    provably_opaque: bool,
    clips_at_draw: Vec<ActiveClip>,
    painted_idx_before: usize,
    painted_idx_after: usize,
}

struct DirectOreBackdropPlanner<'a> {
    ctxs: &'a [StackingCtx],
    tree: &'a TreeTable,
    transforms: &'a TransformTable,
    layout: &'a LayoutTable,
    shapes: &'a ShapeTable,
    texts: &'a TextTable,
    media: &'a MediaTable,
    videos: &'a VideoTable,
    shaders: &'a ShaderTable,
    filters: &'a FilterTable,
    models: &'a Model3dTable,
    scene3d: &'a Scene3dTable,
    input: &'a InputTable,
    flights: &'a FlightTable,
    dpi: f32,
    max_dim: u32,
    scene_w: u32,
    scene_h: u32,
    scene_sx: f32,
    scene_sy: f32,
    scene_xform: Mat2D,
    scene_scale: f32,
    min_decimation_k: u32,
    active_clips: Vec<ActiveClip>,
    painted_draws: Vec<Option<[f32; 4]>>,
    candidates: Vec<DirectOreCandidate>,
    jobs: Vec<(NodeIdx, DirectOreBackdropJob)>,
    seen_shaders: Vec<ShaderId>,
    seen_scene3ds: Vec<Scene3dId>,
    seen_models: Vec<Model3dId>,
    isolation_stack: Vec<NodeIdx>,
}

impl DirectOreBackdropPlanner<'_> {
    fn register_shader_seen(&mut self, id: ShaderId) -> bool {
        if self.seen_shaders.contains(&id) {
            return false;
        }
        self.seen_shaders.push(id);
        true
    }

    fn register_scene3d_seen(&mut self, id: Scene3dId) -> bool {
        if self.seen_scene3ds.contains(&id) {
            return false;
        }
        self.seen_scene3ds.push(id);
        true
    }

    fn register_model_seen(&mut self, id: Model3dId) -> bool {
        if self.seen_models.contains(&id) {
            return false;
        }
        self.seen_models.push(id);
        true
    }

    /// Returns `true` if `ops` (recursing into any `ChildCtx`) contain any
    /// `LiftedFlight` or active visible `backdrop-filter` box (or exceed recursion depth).
    fn ops_have_disqualifying_nested_op(&self, ops: &[DrawOp], depth: u8) -> bool {
        if depth >= 32 {
            return true;
        }
        for &op in ops {
            match op {
                DrawOp::LiftedFlight(_)
                | DrawOp::PushBackdropRoot { .. }
                | DrawOp::PopBackdropRoot { .. } => return true,
                DrawOp::BoxPaint { node, box_id } => {
                    if node_is_drawable(self.tree, node)
                        && effective_box_draw_opacity(
                            self.tree,
                            self.transforms,
                            self.layout,
                            self.flights,
                            node,
                            box_id,
                            1.0,
                            None,
                        ) > 0.0
                        && self
                            .filters
                            .active_backdrop_filter_for(
                                node,
                                self.tree,
                                self.flights
                                    .render_override(node)
                                    .and_then(|o| o.backdrop_blur),
                            )
                            .is_some()
                    {
                        return true;
                    }
                }
                DrawOp::ChildCtx(cid) => {
                    let Some(child_ctx) = self.ctxs.get(cid.as_usize()).filter(|c| c.alive) else {
                        continue;
                    };
                    if self.ops_have_disqualifying_nested_op(
                        &child_ctx.items,
                        depth.saturating_add(1),
                    ) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn shape_world_aabb(&self, node: NodeIdx, shape_id: ShapeId) -> Option<[f32; 4]> {
        let mut bounds = shape_local_paint_bounds(self.shapes, shape_id)?;
        if let Some(sp_id) = self.shaders.owner_paint_awake(node, self.tree)
            && let Some((stroke_pid, thickness)) =
                shape_shader_paint_stroke_ribbon(self.shapes, self.shaders, shape_id, sp_id)
            && thickness.is_finite()
            && thickness > 0.0
            && let Some(shape) = self.shapes.shape(shape_id)
        {
            let (cap, join) = stroke_pid
                .and_then(|pid| self.shapes.paint(pid))
                .map_or(
                    (
                        nux_render_api::StrokeCap::Butt,
                        nux_render_api::StrokeJoin::Miter,
                    ),
                    |p| match p.kind {
                        PaintKind::Stroke { cap, join, .. } => (cap, join),
                        PaintKind::Fill { .. } => (
                            nux_render_api::StrokeCap::Butt,
                            nux_render_api::StrokeJoin::Miter,
                        ),
                    },
                );
            let stroke_params = nux_render_api::StrokeParams {
                thickness,
                join,
                cap,
                position: nux_render_api::StrokePosition::Center,
            };
            let outset = nux_render_api::paint_outset::paint_bounds_outset(
                Some(&stroke_params),
                0.0,
            );
            let sb = shape.bounds;
            bounds.0 = bounds.0.min(sb.min_x - outset);
            bounds.1 = bounds.1.min(sb.min_y - outset);
            bounds.2 = bounds.2.max(sb.max_x + outset);
            bounds.3 = bounds.3.max(sb.max_y + outset);
        }
        world_aabb_of_local(self.transforms.world(node), bounds, 1.0)
    }

    /// Returns `true` if `ops` (recursing into any `ChildCtx`) contain any
    /// drawable op that uses a non-`SrcOver` blend mode or `DrawOp::Scripted`
    /// (which may issue arbitrary blend modes against the active target).
    fn ops_have_non_src_over_or_scripted(&self, ops: &[DrawOp], depth: u8) -> bool {
        if depth >= 32 {
            return true;
        }
        for &op in ops {
            match op {
                DrawOp::BoxPaint { node, box_id } => {
                    if node_is_drawable(self.tree, node)
                        && effective_box_draw_opacity(
                            self.tree,
                            self.transforms,
                            self.layout,
                            self.flights,
                            node,
                            box_id,
                            1.0,
                            None,
                        ) > 0.0
                        && self.box_has_non_src_over(box_id)
                    {
                        return true;
                    }
                }
                DrawOp::Shape { node, shape_id } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                        && self.shape_has_non_src_over(shape_id)
                    {
                        return true;
                    }
                }
                DrawOp::Text { node, text_id } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                        && self.text_has_non_src_over(node, text_id)
                    {
                        return true;
                    }
                }
                DrawOp::TextInput { node, .. } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                        && self.text_input_has_non_src_over(node)
                    {
                        return true;
                    }
                }
                DrawOp::Image { node, image_id } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                        && self
                            .media
                            .image(image_id)
                            .is_some_and(|e| e.blend_mode != BlendMode::SrcOver)
                    {
                        return true;
                    }
                }
                DrawOp::Video { node, video_id } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                        && self
                            .videos
                            .video(video_id)
                            .is_some_and(|e| e.blend_mode != BlendMode::SrcOver)
                    {
                        return true;
                    }
                }
                DrawOp::Scripted { node, .. } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                    {
                        return true;
                    }
                }
                DrawOp::ChildCtx(cid) => {
                    let Some(child_ctx) = self.ctxs.get(cid.as_usize()).filter(|c| c.alive) else {
                        continue;
                    };
                    if self.ops_have_non_src_over_or_scripted(
                        &child_ctx.items,
                        depth.saturating_add(1),
                    ) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn box_has_non_src_over(&self, box_id: BoxId) -> bool {
        self.layout.box_paints(box_id).iter().any(|&pid| {
            self.shapes
                .paint(pid)
                .is_some_and(|p| p.visible && p.blend_mode != BlendMode::SrcOver)
        })
    }

    fn shape_has_non_src_over(&self, shape_id: ShapeId) -> bool {
        self.shapes.shape(shape_id).is_some_and(|s| {
            s.paints.iter().any(|&pid| {
                self.shapes
                    .paint(pid)
                    .is_some_and(|p| p.visible && p.blend_mode != BlendMode::SrcOver)
            })
        })
    }

    fn text_has_non_src_over(&self, node: NodeIdx, text_id: TextId) -> bool {
        let Some(t) = self.texts.text(text_id) else {
            return false;
        };
        let has_shader_paint = self.shaders.owner_paint_awake(node, self.tree).is_some();
        let hover_text_color = self.layout.effective_hover_text_color(self.tree, node);
        if hover_text_color.is_some() && !has_shader_paint {
            return false;
        }
        t.styles.iter().any(|&sid| {
            self.texts.style(sid).is_some_and(|st| {
                st.paints.iter().any(|&pid| {
                    self.shapes
                        .paint(pid)
                        .is_some_and(|p| p.visible && p.blend_mode != BlendMode::SrcOver)
                })
            })
        })
    }

    fn text_input_has_non_src_over(&self, node: NodeIdx) -> bool {
        self.tree.children(node).any(|c| {
            matches!(
                self.tree.kind(c),
                NodeKind::TextInputText
                    | NodeKind::TextInputSelection
                    | NodeKind::TextInputCursor
            ) && self.tree.children(c).any(|p| {
                self.tree.kind(p) == NodeKind::Paint
                    && self
                        .shapes
                        .paint(PaintId(self.tree.payload(p)))
                        .is_some_and(|paint| {
                            paint.visible && paint.blend_mode != BlendMode::SrcOver
                        })
            })
        })
    }

    fn text_world_aabb(
        &self,
        node: NodeIdx,
        text_id: TextId,
        has_shader_paint: bool,
        has_hover_color: bool,
    ) -> Option<[f32; 4]> {
        let t = self.texts.text(text_id)?;
        if t.is_paths_dirty() {
            return None;
        }
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut found_any = false;
        for rs in &t.render_styles {
            if !rs.has_glyphs || rs.raw.empty() {
                continue;
            }
            let b = rs.raw.bounds();
            if !b.min_x.is_finite()
                || !b.min_y.is_finite()
                || !b.max_x.is_finite()
                || !b.max_y.is_finite()
            {
                return None;
            }
            if has_shader_paint || has_hover_color {
                min_x = min_x.min(b.min_x);
                min_y = min_y.min(b.min_y);
                max_x = max_x.max(b.max_x);
                max_y = max_y.max(b.max_y);
                found_any = true;
            }
            if let Some(st) = self.texts.style(rs.style_id) {
                for &pid in &st.paints {
                    let Some(p) = self.shapes.paint(pid) else {
                        continue;
                    };
                    if !p.visible {
                        continue;
                    }
                    let stroke_params = match p.kind {
                        PaintKind::Stroke {
                            thickness,
                            cap,
                            join,
                            ..
                        } => Some(nux_render_api::StrokeParams {
                            thickness: thickness.max(0.0),
                            join,
                            cap,
                            position: nux_render_api::StrokePosition::Center,
                        }),
                        PaintKind::Fill { .. } => None,
                    };
                    let feather_strength = match p.feather {
                        Some(f) if f.enabled => f.strength.max(0.0),
                        _ => 0.0,
                    };
                    let outset = nux_render_api::paint_outset::paint_bounds_outset(
                        stroke_params.as_ref(),
                        feather_strength,
                    );
                    // `draw_style_paints` renders text at the unshifted `world`
                    // transform (ignoring feather offset), so keep unshifted glyph bounds.
                    min_x = min_x.min(b.min_x - outset);
                    min_y = min_y.min(b.min_y - outset);
                    max_x = max_x.max(b.max_x + outset);
                    max_y = max_y.max(b.max_y + outset);
                    found_any = true;
                }
            }
        }
        if !found_any {
            return None;
        }
        world_aabb_of_local(
            self.transforms.world(node),
            (min_x, min_y, max_x, max_y),
            1.0,
        )
    }

    fn resolve_backdrop_box(
        &mut self,
        node: NodeIdx,
        box_id: BoxId,
        bf_id: FilterId,
    ) -> bool {
        // Strict ancestor offscreen capture establishes its own Backdrop Root,
        // so fall back to standard capture semantics. Only root-depth boxes (or
        // a box wrapped solely in its own `PushIsolation(node)`) sample root.
        if self.isolation_stack.len() > 1
            || (self.isolation_stack.len() == 1
                && self.isolation_stack.first().copied() != Some(node))
        {
            return false;
        }
        if self.jobs.iter().any(|(n, _)| *n == node) {
            return false;
        }
        let Some(entry) = self.filters.entry(bf_id) else {
            return true;
        };
        let flight_bb = self
            .flights
            .render_override(node)
            .and_then(|o| o.backdrop_blur);
        let blur_pt = crate::filter::clamp_blur_pt(flight_bb.unwrap_or(entry.backdrop_blur));
        let Some((s_px_rect, _, out_w, out_h)) = compute_backdrop_capture_roi(
            self.transforms,
            self.layout,
            node,
            box_id,
            blur_pt,
            self.min_decimation_k,
            self.scene_xform,
            self.scene_w,
            self.scene_h,
            self.scene_w,
            self.scene_h,
            self.scene_scale,
        ) else {
            // Completely offscreen backdrop box performs no blur pass.
            return true;
        };
        let roi_world = [
            s_px_rect[0] / self.scene_sx,
            s_px_rect[1] / self.scene_sy,
            s_px_rect[2] / self.scene_sx,
            s_px_rect[3] / self.scene_sy,
        ];

        // Scan preceding retained ORE candidates from newest to oldest.
        let mut matched: Option<(usize, f32, f32, bool)> = None;
        for (cand_idx, cand) in self.candidates.iter().enumerate().rev() {
            // 1. Producer must completely cover the expanded blur ROI in both
            //    world coordinates and ORE active texel coordinates.
            if cand.world_rect[0] > roi_world[0] + 1e-4
                || cand.world_rect[1] > roi_world[1] + 1e-4
                || cand.world_rect[2] < roi_world[2] - 1e-4
                || cand.world_rect[3] < roi_world[3] - 1e-4
            {
                continue;
            }
            let o_px0 = s_px_rect[0] - cand.origin_px.0;
            let o_py0 = s_px_rect[1] - cand.origin_px.1;
            let o_px1 = s_px_rect[2] - cand.origin_px.0;
            let o_py1 = s_px_rect[3] - cand.origin_px.1;
            if o_px0 < -1e-3
                || o_py0 < -1e-3
                || o_px1 > cand.expected_active.0 as f32 + 1e-3
                || o_py1 > cand.expected_active.1 as f32 + 1e-3
                || out_w > cand.expected_active.0
                || out_h > cand.expected_active.1
            {
                continue;
            }
            // 2. Every clip active when the producer rendered must cover `roi_world`
            //    with zero shape clips and zero rounded corners cutting into `roi_world`.
            let clips_ok = cand.clips_at_draw.iter().all(|clip| match *clip {
                ActiveClip::Box {
                    node: cn,
                    box_id: cb,
                } => clip_box_covers_world_rect(
                    self.transforms,
                    self.layout,
                    cn,
                    cb,
                    roi_world,
                    self.scene_sx,
                    self.scene_sy,
                ),
                ActiveClip::Shape { .. } => false,
            });
            if !clips_ok {
                continue;
            }
            // 3. Zero painted draws AFTER the producer may overlap `roi_world`.
            let after_clear = self
                .painted_draws
                .get(cand.painted_idx_after..)
                .is_some_and(|spans| {
                    spans
                        .iter()
                        .all(|span| span.is_some_and(|r| !rects_overlap(r, roi_world)))
                });
            if !after_clear {
                continue;
            }
            // 4. Unless the producer is provably opaque (e.g. `<scene3d>` with opaque
            //    background and built-in PBR only), zero painted draws BEFORE the
            //    producer may overlap `roi_world` (so transparent ORE pixels cannot
            //    reveal painted background beneath the ORE texture). When an opaque
            //    `Scene3d` relies on occluding earlier overlapping paint, mark it for
            //    guaranteed pre-render validation before eliding `SceneTex`.
            let before_clear = self
                .painted_draws
                .get(..cand.painted_idx_before)
                .is_some_and(|spans| {
                    spans
                        .iter()
                        .all(|span| span.is_some_and(|r| !rects_overlap(r, roi_world)))
                });
            if !before_clear && !cand.provably_opaque {
                continue;
            }
            matched = Some((
                cand_idx,
                o_px0.max(0.0),
                o_py0.max(0.0),
                !before_clear && cand.provably_opaque,
            ));
            break;
        }
        let Some((cand_idx, ore_ox, ore_oy, needs_precheck)) = matched else {
            return false;
        };
        if needs_precheck && let Some(cand_mut) = self.candidates.get_mut(cand_idx) {
            cand_mut.needs_opaque_precheck = true;
        }
        self.jobs.push((
            node,
            DirectOreBackdropJob {
                producer_idx: cand_idx,
                scene_px_rect: s_px_rect,
                ore_px_origin: (ore_ox, ore_oy),
                out_w,
                out_h,
            },
        ));
        true
    }

    fn walk_ctx(&mut self, ctx_id: StackingCtxId, depth: u8) -> bool {
        if depth >= 32 {
            return false;
        }
        let Some(ctx) = self.ctxs.get(ctx_id.as_usize()).filter(|c| c.alive) else {
            return true;
        };
        let items = &ctx.items;
        let mut i = 0usize;
        while let Some(&op) = items.get(i) {
            match op {
                DrawOp::LiftedFlight(_)
                | DrawOp::PushBackdropRoot { .. }
                | DrawOp::PopBackdropRoot { .. } => return false,
                DrawOp::PushClipBox { node, box_id } => {
                    self.active_clips.push(ActiveClip::Box { node, box_id });
                }
                DrawOp::PushShapeClip {
                    source_node,
                    source_shape_id,
                } => {
                    self.active_clips.push(ActiveClip::Shape {
                        source_node,
                        source_shape_id,
                    });
                }
                DrawOp::PopClip => {
                    self.active_clips.pop();
                }
                DrawOp::PushShaderEffect { node, shader_id } => {
                    if !node_is_drawable(self.tree, node) || !self.shaders.is_effect_active(shader_id)
                    {
                        i = i.saturating_add(1);
                        continue;
                    }
                    let next_i = i.saturating_add(1);
                    let Some(pop_rel) = items.get(next_i..).and_then(|tail| {
                        tail.iter()
                            .position(|&p| p == DrawOp::PopShaderEffect { node, shader_id })
                    }) else {
                        return false;
                    };
                    let pop_idx = next_i.saturating_add(pop_rel);
                    let Some(inner_ops) = items.get(next_i..pop_idx) else {
                        return false;
                    };
                    if self.ops_have_disqualifying_nested_op(inner_ops, depth.saturating_add(1)) {
                        return false;
                    }
                    if !self.register_shader_seen(shader_id) {
                        return false;
                    }
                    let pad = self.shaders.effect_sample_offset(shader_id);
                    let res_scale = self.shaders.effect_resolution_scale(shader_id);
                    let (base_w, base_h) =
                        shader_node_dimensions(self.tree, self.layout, self.transforms, node);
                    let owner_clip_axes = box_clip_axes(self.tree, self.layout, node);
                    let Some((b_min_x, b_min_y, b_max_x, b_max_y)) =
                        compute_subtree_local_painted_bounds(
                            self.tree,
                            self.layout,
                            self.transforms,
                            self.shapes,
                            self.texts,
                            self.media,
                            self.videos,
                            self.shaders,
                            self.filters,
                            node,
                            base_w,
                            base_h,
                            owner_clip_axes,
                            true,
                        )
                    else {
                        return false;
                    };
                    let min_x = b_min_x - pad;
                    let min_y = b_min_y - pad;
                    let max_x = b_max_x + pad;
                    let max_y = b_max_y + pad;
                    let w = (max_x - min_x).max(0.0);
                    let h = (max_y - min_y).max(0.0);
                    #[allow(clippy::arithmetic_side_effects)]
                    let world = self.transforms.world(node) * Mat2D::from_translate(min_x, min_y);
                    let snap_ceil_px = |v: f32| -> f32 {
                        if v <= 1.0 { v.ceil() } else { (v - 1e-3).ceil() }
                    };
                    let req_w = snap_ceil_px(w * self.dpi * res_scale);
                    let req_h = snap_ceil_px(h * self.dpi * res_scale);
                    if w <= 0.0
                        || h <= 0.0
                        || req_w > self.max_dim as f32
                        || req_h > self.max_dim as f32
                    {
                        return false;
                    }
                    let target_w = req_w.max(1.0) as u32;
                    let target_h = req_h.max(1.0) as u32;
                    let total_bytes = self
                        .shaders
                        .effect_total_target_bytes(shader_id, w, h, target_w, target_h);
                    if total_bytes > crate::shader::MAX_SHADER_AGGREGATE_TARGET_BYTES {
                        return false;
                    }
                    let painted_idx_before = self.painted_draws.len();
                    let world_opacity = self.transforms.render_opacity(node);
                    if world_opacity > 0.0 {
                        self.painted_draws
                            .push(world_aabb_of_local(world, (0.0, 0.0, w, h), 1.0));
                    }
                    let painted_idx_after = self.painted_draws.len();
                    if self.isolation_stack.is_empty()
                        && world_opacity >= 1.0 - (0.5 / 255.0)
                        && let Some((act_w, act_h)) = self
                            .shaders
                            .predict_direct_backdrop_pixel_size(
                                shader_id,
                                w,
                                h,
                                Some((target_w, target_h)),
                            )
                        && target_w == act_w
                        && target_h == act_h
                        && let Some((world_rect, ox, oy)) = check_direct_ore_producer_transform(
                            world,
                            w,
                            h,
                            act_w,
                            act_h,
                            self.scene_sx,
                            self.scene_sy,
                        )
                    {
                        let capture_bucket_cap =
                            self.shaders.effect_supports_bucketed_layer(shader_id).then(|| {
                                let exact_capture_bytes = u64::from(target_w)
                                    .saturating_mul(u64::from(target_h))
                                    .saturating_mul(4);
                                let shader_retained_bytes =
                                    total_bytes.saturating_sub(exact_capture_bytes);
                                crate::shader::MAX_SHADER_AGGREGATE_TARGET_BYTES
                                    .saturating_sub(shader_retained_bytes)
                            });
                        self.candidates.push(DirectOreCandidate {
                            key: DirectOreProducerKey::ShaderEffect { node, shader_id },
                            world_rect,
                            origin_px: (ox, oy),
                            expected_active: (act_w, act_h),
                            capture_target_px: Some((target_w, target_h)),
                            capture_bucket_cap,
                            scene3d_dims: None,
                            needs_opaque_precheck: false,
                            provably_opaque: false,
                            clips_at_draw: self.active_clips.clone(),
                            painted_idx_before,
                            painted_idx_after,
                        });
                    }
                    i = pop_idx.saturating_add(1);
                    continue;
                }
                DrawOp::PopShaderEffect { .. } => {
                    // Only reached when matching `PushShaderEffect` was inactive/non-drawable.
                }
                DrawOp::PushFilter { node, filter_id } => {
                    let flags = self.tree.flags(node);
                    if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED)
                    {
                        i = i.saturating_add(1);
                        continue;
                    }
                    let next_i = i.saturating_add(1);
                    let Some(pop_rel) = items.get(next_i..).and_then(|tail| {
                        tail.iter()
                            .position(|&p| p == DrawOp::PopFilter { node, filter_id })
                    }) else {
                        return false;
                    };
                    let pop_idx = next_i.saturating_add(pop_rel);
                    let Some(inner_ops) = items.get(next_i..pop_idx) else {
                        return false;
                    };
                    if self.ops_have_disqualifying_nested_op(inner_ops, depth.saturating_add(1))
                        || self.ops_have_non_src_over_or_scripted(
                            inner_ops,
                            depth.saturating_add(1),
                        )
                    {
                        return false;
                    }
                    let (base_w, base_h) =
                        shader_node_dimensions(self.tree, self.layout, self.transforms, node);
                    let owner_clip_axes = box_clip_axes(self.tree, self.layout, node);
                    let flight_blur = self
                        .flights
                        .render_override(node)
                        .and_then(|o| o.filter_blur);
                    let (pad_l, pad_t, pad_r, pad_b) = self
                        .filters
                        .entry(filter_id)
                        .map_or((0.0, 0.0, 0.0, 0.0), |e| {
                            e.element_halo_outset_pt(flight_blur)
                        });
                    let aabb = compute_subtree_local_painted_bounds(
                        self.tree,
                        self.layout,
                        self.transforms,
                        self.shapes,
                        self.texts,
                        self.media,
                        self.videos,
                        self.shaders,
                        self.filters,
                        node,
                        base_w,
                        base_h,
                        owner_clip_axes,
                        true,
                    )
                    .and_then(|(x0, y0, x1, y1)| {
                        world_aabb_of_local(
                            self.transforms.world(node),
                            (x0 - pad_l, y0 - pad_t, x1 + pad_r, y1 + pad_b),
                            1.0,
                        )
                    });
                    self.painted_draws.push(aabb);
                    i = pop_idx.saturating_add(1);
                    continue;
                }
                DrawOp::PopFilter { .. } => {}
                DrawOp::PushIsolation { node } => {
                    let flags = self.tree.flags(node);
                    if !flags.intersects(NodeFlags::ASLEEP)
                        && !flags.intersects(NodeFlags::COLLAPSED)
                    {
                        self.isolation_stack.push(node);
                    }
                }
                DrawOp::PopIsolation { node } => {
                    let flags = self.tree.flags(node);
                    if !flags.intersects(NodeFlags::ASLEEP)
                        && !flags.intersects(NodeFlags::COLLAPSED)
                        && self.isolation_stack.pop() != Some(node)
                    {
                        return false;
                    }
                }
                DrawOp::BoxPaint { node, box_id } => {
                    if !node_is_drawable(self.tree, node) {
                        i = i.saturating_add(1);
                        continue;
                    }
                    let op_opacity = effective_box_draw_opacity(
                        self.tree,
                        self.transforms,
                        self.layout,
                        self.flights,
                        node,
                        box_id,
                        1.0,
                        None,
                    );
                    if op_opacity <= 0.0 {
                        i = i.saturating_add(1);
                        continue;
                    }
                    if self.box_has_non_src_over(box_id) {
                        return false;
                    }
                    let flight_bb = self
                        .flights
                        .render_override(node)
                        .and_then(|o| o.backdrop_blur);
                    if let Some(bf_id) =
                        self.filters
                            .active_backdrop_filter_for(node, self.tree, flight_bb)
                    {
                        if !self.resolve_backdrop_box(node, box_id, bf_id) {
                            return false;
                        }
                        self.painted_draws.push(box_own_world_aabb(
                            self.tree,
                            self.transforms,
                            self.layout,
                            self.shapes,
                            self.flights,
                            node,
                            box_id,
                        ));
                    } else if !box_is_non_painting(
                        self.tree,
                        self.transforms,
                        self.layout,
                        self.shapes,
                        self.shaders,
                        self.filters,
                        self.input,
                        self.flights,
                        node,
                        box_id,
                        1.0,
                        None,
                    ) {
                        self.painted_draws.push(box_own_world_aabb(
                            self.tree,
                            self.transforms,
                            self.layout,
                            self.shapes,
                            self.flights,
                            node,
                            box_id,
                        ));
                    }
                }
                DrawOp::Shape { node, shape_id } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                    {
                        if self.shape_has_non_src_over(shape_id) {
                            return false;
                        }
                        let has_paint = self.shapes.shape(shape_id).is_some_and(|s| {
                            s.paints
                                .iter()
                                .any(|&pid| self.shapes.paint(pid).is_some_and(|p| p.visible))
                        }) || self.shaders.owner_paint_awake(node, self.tree).is_some();
                        if has_paint {
                            self.painted_draws
                                .push(self.shape_world_aabb(node, shape_id));
                        }
                    }
                }
                DrawOp::Text { node, text_id } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                    {
                        if self.text_has_non_src_over(node, text_id) {
                            return false;
                        }
                        let Some(t) = self.texts.text(text_id) else {
                            i = i.saturating_add(1);
                            continue;
                        };
                        let has_shader_paint =
                            self.shaders.owner_paint_awake(node, self.tree).is_some();
                        let has_hover_color = self
                            .layout
                            .effective_hover_text_color(self.tree, node)
                            .is_some();
                        if t.is_paths_dirty() {
                            self.painted_draws.push(None);
                        } else {
                            let has_visible_glyphs = t.render_styles.iter().any(|rs| {
                                rs.has_glyphs
                                    && !rs.raw.empty()
                                    && (has_hover_color
                                        || self.texts.style(rs.style_id).is_some_and(|st| {
                                            st.paints.iter().any(|&pid| {
                                                self.shapes.paint(pid).is_some_and(|p| p.visible)
                                            })
                                        }))
                            });
                            if has_shader_paint || has_visible_glyphs {
                                self.painted_draws.push(self.text_world_aabb(
                                    node,
                                    text_id,
                                    has_shader_paint,
                                    has_hover_color,
                                ));
                            }
                        }
                    }
                }
                DrawOp::TextInput { node, .. } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                    {
                        if self.text_input_has_non_src_over(node) {
                            return false;
                        }
                        self.painted_draws.push(None);
                    }
                }
                DrawOp::Scripted { node, .. } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                    {
                        return false;
                    }
                }
                DrawOp::Image { node, image_id } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                    {
                        if self
                            .media
                            .image(image_id)
                            .is_some_and(|e| e.blend_mode != BlendMode::SrcOver)
                        {
                            return false;
                        }
                        if let Some((img, xform)) =
                            self.media.draw_transform(image_id, self.transforms.world(node))
                        {
                            self.painted_draws.push(world_aabb_of_local(
                                xform,
                                (0.0, 0.0, img.width() as f32, img.height() as f32),
                                1.0,
                            ));
                        }
                    }
                }
                DrawOp::Video { node, video_id } => {
                    if node_is_drawable(self.tree, node)
                        && self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node)
                            > 0.0
                    {
                        if self
                            .videos
                            .video(video_id)
                            .is_some_and(|e| e.blend_mode != BlendMode::SrcOver)
                        {
                            return false;
                        }
                        if let Some((img, xform)) = self
                            .videos
                            .draw_transform(video_id, self.transforms.world(node))
                        {
                            self.painted_draws.push(world_aabb_of_local(
                                xform,
                                (0.0, 0.0, img.width() as f32, img.height() as f32),
                                1.0,
                            ));
                        }
                    }
                }
                DrawOp::Shader { node, shader_id } => {
                    if node_is_drawable(self.tree, node) {
                        let opacity = self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node);
                        if opacity > 0.0 {
                            if !self.register_shader_seen(shader_id) {
                                return false;
                            }
                            let (w, h) = shader_node_dimensions(
                                self.tree,
                                self.layout,
                                self.transforms,
                                node,
                            );
                            let world = self.transforms.world(node);
                            let painted_idx_before = self.painted_draws.len();
                            self.painted_draws
                                .push(world_aabb_of_local(world, (0.0, 0.0, w, h), 1.0));
                            let painted_idx_after = self.painted_draws.len();
                            if self.isolation_stack.is_empty()
                                && opacity >= 1.0 - (0.5 / 255.0)
                                && let Some((act_w, act_h)) = self
                                    .shaders
                                    .predict_direct_backdrop_pixel_size(shader_id, w, h, None)
                                && let Some((world_rect, ox, oy)) =
                                    check_direct_ore_producer_transform(
                                        world,
                                        w,
                                        h,
                                        act_w,
                                        act_h,
                                        self.scene_sx,
                                        self.scene_sy,
                                    )
                            {
                                self.candidates.push(DirectOreCandidate {
                                    key: DirectOreProducerKey::Shader { node, shader_id },
                                    world_rect,
                                    origin_px: (ox, oy),
                                    expected_active: (act_w, act_h),
                                    capture_target_px: None,
                                    capture_bucket_cap: None,
                                    scene3d_dims: None,
                                    needs_opaque_precheck: false,
                                    provably_opaque: false,
                                    clips_at_draw: self.active_clips.clone(),
                                    painted_idx_before,
                                    painted_idx_after,
                                });
                            }
                        }
                    }
                }
                DrawOp::Scene3d { node, scene3d_id } => {
                    if node_is_drawable(self.tree, node) {
                        let opacity = self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node);
                        if opacity > 0.0 {
                            if !self.register_scene3d_seen(scene3d_id) {
                                return false;
                            }
                            let (w, h) = crate::scene3d::resolve_scene3d_dimensions(
                                self.tree,
                                self.layout,
                                self.transforms,
                                node,
                            );
                            let world = self.transforms.world(node);
                            let painted_idx_before = self.painted_draws.len();
                            self.painted_draws
                                .push(world_aabb_of_local(world, (0.0, 0.0, w, h), 1.0));
                            let painted_idx_after = self.painted_draws.len();
                            if self.isolation_stack.is_empty()
                                && opacity >= 1.0 - (0.5 / 255.0)
                                && let Some((act_w, act_h, provably_opaque)) =
                                    self.scene3d.predict_direct_backdrop_info(scene3d_id, w, h)
                                && let Some((world_rect, ox, oy)) =
                                    check_direct_ore_producer_transform(
                                        world,
                                        w,
                                        h,
                                        act_w,
                                        act_h,
                                        self.scene_sx,
                                        self.scene_sy,
                                    )
                            {
                                self.candidates.push(DirectOreCandidate {
                                    key: DirectOreProducerKey::Scene3d { node, scene3d_id },
                                    world_rect,
                                    origin_px: (ox, oy),
                                    expected_active: (act_w, act_h),
                                    capture_target_px: None,
                                    capture_bucket_cap: None,
                                    scene3d_dims: Some((scene3d_id, w, h)),
                                    needs_opaque_precheck: false,
                                    provably_opaque,
                                    clips_at_draw: self.active_clips.clone(),
                                    painted_idx_before,
                                    painted_idx_after,
                                });
                            }
                        }
                    }
                }
                DrawOp::Model3d { node, model_id } => {
                    if node_is_drawable(self.tree, node) {
                        let opacity = self.transforms.render_opacity(node)
                            * self.layout.effective_hover_opacity(self.tree, node);
                        if opacity > 0.0 {
                            if !self.register_model_seen(model_id) {
                                return false;
                            }
                            let (w, h) = shader_node_dimensions(
                                self.tree,
                                self.layout,
                                self.transforms,
                                node,
                            );
                            let world = self.transforms.world(node);
                            let painted_idx_before = self.painted_draws.len();
                            self.painted_draws
                                .push(world_aabb_of_local(world, (0.0, 0.0, w, h), 1.0));
                            let painted_idx_after = self.painted_draws.len();
                            if self.isolation_stack.is_empty()
                                && opacity >= 1.0 - (0.5 / 255.0)
                                && let Some((act_w, act_h)) =
                                    self.models.predict_direct_backdrop_pixel_size(model_id, w, h)
                                && let Some((world_rect, ox, oy)) =
                                    check_direct_ore_producer_transform(
                                        world,
                                        w,
                                        h,
                                        act_w,
                                        act_h,
                                        self.scene_sx,
                                        self.scene_sy,
                                    )
                            {
                                self.candidates.push(DirectOreCandidate {
                                    key: DirectOreProducerKey::Model3d { node, model_id },
                                    world_rect,
                                    origin_px: (ox, oy),
                                    expected_active: (act_w, act_h),
                                    capture_target_px: None,
                                    capture_bucket_cap: None,
                                    scene3d_dims: None,
                                    needs_opaque_precheck: false,
                                    provably_opaque: false,
                                    clips_at_draw: self.active_clips.clone(),
                                    painted_idx_before,
                                    painted_idx_after,
                                });
                            }
                        }
                    }
                }
                DrawOp::ChildCtx(child_ctx) => {
                    let child_owner = self
                        .ctxs
                        .get(child_ctx.as_usize())
                        .filter(|c| c.alive)
                        .map(|c| c.owner);
                    if let Some(owner) = child_owner {
                        let nested_backdrop_root = owner != NodeIdx::ROOT
                            && collect_direct_shader_effects(self.tree, self.shaders, owner)
                                .is_empty()
                            && self
                                .filters
                                .active_element_filter_for(
                                    owner,
                                    self.tree,
                                    self.flights
                                        .render_override(owner)
                                        .and_then(|o| o.filter_blur),
                                )
                                .is_none()
                            && !node_has_opacity_isolation(
                                self.tree,
                                self.layout,
                                self.transforms,
                                owner,
                            )
                            && self
                                .filters
                                .active_backdrop_filter_for(
                                    owner,
                                    self.tree,
                                    self.flights
                                        .render_override(owner)
                                        .and_then(|o| o.backdrop_blur),
                                )
                                .is_some()
                            && self.filters.subtree_has_active_backdrop_filter(
                                owner,
                                self.tree,
                                self.flights,
                            );
                        if nested_backdrop_root {
                            return false;
                        }
                    }
                    if !self.walk_ctx(child_ctx, depth.saturating_add(1)) {
                        return false;
                    }
                }
            }
            i = i.saturating_add(1);
        }
        true
    }
}

/// Collects a batch of consecutive non-overlapping sibling `backdrop-filter`
/// contexts starting at `first_cid` so they share one mid-canvas Backdrop Root
/// split (`UNIV-5890`). Skips pure non-painting layout containers (empty
/// `box`/`row`/`stack` wrappers with no background, border, shadow, clip,
/// filter, shader-effect, isolation, or painted children) so glass buttons
/// wrapped in separate layout containers coalesce into one split. Uses the
/// exact snapped capture ROI (including Android Vulkan `min_decimation_k`) to
/// reject offscreen owners early and prevent halo/grid-snapping overlap misses.
#[allow(clippy::too_many_arguments)]
fn collect_coalesced_backdrop_batch(
    ctxs: &[StackingCtx],
    first_cid: StackingCtxId,
    remaining_ops: &[DrawOp],
    tree: &TreeTable,
    transforms: &TransformTable,
    layout: &LayoutTable,
    shapes: &ShapeTable,
    texts: &TextTable,
    media: &MediaTable,
    videos: &VideoTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    input: &InputTable,
    flights: &FlightTable,
    factory: &dyn Factory,
    effect_stack: &[ActiveOffscreenCapture],
    stats: &DrawStats,
) -> Option<Vec<(NodeIdx, BoxId, FilterId)>> {
    if filters.reduce_transparency() || stats.backdrop_splits >= MAX_BACKDROP_SPLITS_PER_FRAME {
        return None;
    }
    let top_idx = effect_stack.iter().rposition(|c| c.canvas.is_some())?;
    let top = effect_stack.get(top_idx)?;
    let root_canvas = top.canvas.as_ref()?;
    let (cap_w, cap_h) = {
        let c = root_canvas.borrow();
        (c.width(), c.height())
    };
    if cap_w == 0 || cap_h == 0 {
        return None;
    }
    let (act_w, act_h) = top
        .bucket_clip_px
        .map_or((cap_w, cap_h), |(aw, ah)| (aw.min(cap_w), ah.min(cap_h)));
    let scale = (top.capture_scale_x + top.capture_scale_y) * 0.5;
    let min_decimation_k = if factory.gpu_canvas_shader_profile()
        == nux_render_api::GpuCanvasShaderProfile::TrustedVulkanSpirV
    {
        2
    } else {
        0
    };
    let capture_opacity_divisor = top.world_opacity;
    let active_isolation_owner = match top.kind {
        CaptureKind::Isolation(n) | CaptureKind::Filter { node: n, .. } => Some(n),
        CaptureKind::BackdropRoot { .. } | CaptureKind::ShaderEffect { .. } => None,
    };

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum BatchScan {
        Continue,
        Stop,
    }

    #[allow(clippy::too_many_arguments)]
    fn scan_ctx(
        ctxs: &[StackingCtx],
        cid: StackingCtxId,
        depth: u8,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        shapes: &ShapeTable,
        texts: &TextTable,
        media: &MediaTable,
        videos: &VideoTable,
        shaders: &ShaderTable,
        filters: &FilterTable,
        input: &InputTable,
        flights: &FlightTable,
        effect_stack: &[ActiveOffscreenCapture],
        top_idx: usize,
        top: &ActiveOffscreenCapture,
        act_w: u32,
        act_h: u32,
        cap_w: u32,
        cap_h: u32,
        scale: f32,
        min_decimation_k: u32,
        capture_opacity_divisor: f32,
        active_isolation_owner: Option<NodeIdx>,
        batch: &mut Vec<(NodeIdx, BoxId, FilterId)>,
        prior_rects: &mut Vec<[f32; 4]>,
    ) -> BatchScan {
        if depth >= 8 {
            return BatchScan::Stop;
        }
        let Some(ctx) = ctxs.get(cid.as_usize()).filter(|c| c.alive) else {
            return BatchScan::Stop;
        };
        let owner = ctx.owner;
        if let Some((box_id, fid)) =
            coalesceable_backdrop_owner(tree, layout, transforms, shaders, filters, flights, owner)
        {
            if top.coalesced_backdrops.contains_key(&owner)
                || find_backdrop_root_index(effect_stack, owner) != Some(top_idx)
                || effective_backdrop_depth(effect_stack, owner) >= MAX_BACKDROP_NESTING_DEPTH
            {
                return BatchScan::Stop;
            }
            let blur_pt = filters.entry(fid).map_or(0.0, |e| {
                let fb = flights.render_override(owner).and_then(|o| o.backdrop_blur);
                crate::filter::clamp_blur_pt(fb.unwrap_or(e.backdrop_blur))
            });
            let roi_opt = compute_backdrop_capture_roi(
                transforms,
                layout,
                owner,
                box_id,
                blur_pt,
                min_decimation_k,
                top.capture_xform,
                act_w,
                act_h,
                cap_w,
                cap_h,
                scale,
            );
            let Some((snapped_roi, _, _, _)) = roi_opt else {
                // Reject offscreen first owners immediately so they never scan or re-batch siblings;
                // skip offscreen subsequent siblings unless their painted subtree cannot be bounded.
                if batch.is_empty() {
                    return BatchScan::Stop;
                }
                let Some(painted) = backdrop_painted_capture_rect(
                    tree,
                    layout,
                    transforms,
                    shapes,
                    texts,
                    media,
                    videos,
                    shaders,
                    filters,
                    flights,
                    owner,
                    box_id,
                    top.capture_xform,
                ) else {
                    return BatchScan::Stop;
                };
                prior_rects.push(painted);
                return BatchScan::Continue;
            };
            if prior_rects.iter().any(|r| rects_overlap(*r, snapped_roi)) {
                return BatchScan::Stop;
            }
            let Some(painted) = backdrop_painted_capture_rect(
                tree,
                layout,
                transforms,
                shapes,
                texts,
                media,
                videos,
                shaders,
                filters,
                flights,
                owner,
                box_id,
                top.capture_xform,
            ) else {
                // Preserve existing behavior: if the very first owner's subtree bounds cannot
                // be established, still run it solo without scanning further siblings.
                if batch.is_empty() {
                    batch.push((owner, box_id, fid));
                }
                return BatchScan::Stop;
            };
            prior_rects.push(painted);
            batch.push((owner, box_id, fid));
            return BatchScan::Continue;
        }

        // Otherwise, only traverse through a pure non-painting layout container
        // (no background/border/shadow/hover/press/focus/shader-paint, no clip,
        // no filter/backdrop-filter/shader-effect/isolation, no lifted flight).
        if owner == NodeIdx::ROOT
            || tree.kind(owner) != NodeKind::Box
            || tree
                .flags(owner)
                .intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0))
            || !collect_direct_shader_effects(tree, shaders, owner).is_empty()
            || filters
                .active_element_filter_for(
                    owner,
                    tree,
                    flights.render_override(owner).and_then(|o| o.filter_blur),
                )
                .is_some()
            || filters
                .active_backdrop_filter_for(
                    owner,
                    tree,
                    flights.render_override(owner).and_then(|o| o.backdrop_blur),
                )
                .is_some()
            || node_has_opacity_isolation(tree, layout, transforms, owner)
        {
            return BatchScan::Stop;
        }

        for &inner_op in &ctx.items {
            match inner_op {
                DrawOp::BoxPaint { node, box_id }
                    if box_is_non_painting(
                        tree,
                        transforms,
                        layout,
                        shapes,
                        shaders,
                        filters,
                        input,
                        flights,
                        node,
                        box_id,
                        capture_opacity_divisor,
                        active_isolation_owner,
                    ) => {}
                DrawOp::ChildCtx(child_cid) => {
                    if scan_ctx(
                        ctxs,
                        child_cid,
                        depth.saturating_add(1),
                        tree,
                        transforms,
                        layout,
                        shapes,
                        texts,
                        media,
                        videos,
                        shaders,
                        filters,
                        input,
                        flights,
                        effect_stack,
                        top_idx,
                        top,
                        act_w,
                        act_h,
                        cap_w,
                        cap_h,
                        scale,
                        min_decimation_k,
                        capture_opacity_divisor,
                        active_isolation_owner,
                        batch,
                        prior_rects,
                    ) == BatchScan::Stop
                    {
                        return BatchScan::Stop;
                    }
                }
                _ => return BatchScan::Stop,
            }
        }
        BatchScan::Continue
    }

    let mut batch = Vec::new();
    let mut prior_rects = Vec::new();
    let first_status = scan_ctx(
        ctxs,
        first_cid,
        0,
        tree,
        transforms,
        layout,
        shapes,
        texts,
        media,
        videos,
        shaders,
        filters,
        input,
        flights,
        effect_stack,
        top_idx,
        top,
        act_w,
        act_h,
        cap_w,
        cap_h,
        scale,
        min_decimation_k,
        capture_opacity_divisor,
        active_isolation_owner,
        &mut batch,
        &mut prior_rects,
    );
    if batch.is_empty() {
        return None;
    }
    if first_status == BatchScan::Continue {
        for &next_op in remaining_ops {
            match next_op {
                DrawOp::BoxPaint { node, box_id }
                    if box_is_non_painting(
                        tree,
                        transforms,
                        layout,
                        shapes,
                        shaders,
                        filters,
                        input,
                        flights,
                        node,
                        box_id,
                        capture_opacity_divisor,
                        active_isolation_owner,
                    ) => {}
                DrawOp::ChildCtx(next_cid) => {
                    if scan_ctx(
                        ctxs,
                        next_cid,
                        0,
                        tree,
                        transforms,
                        layout,
                        shapes,
                        texts,
                        media,
                        videos,
                        shaders,
                        filters,
                        input,
                        flights,
                        effect_stack,
                        top_idx,
                        top,
                        act_w,
                        act_h,
                        cap_w,
                        cap_h,
                        scale,
                        min_decimation_k,
                        capture_opacity_divisor,
                        active_isolation_owner,
                        &mut batch,
                        &mut prior_rects,
                    ) == BatchScan::Stop
                    {
                        break;
                    }
                }
                _ => break,
            }
        }
    }
    Some(batch)
}

/// Maps an owner box's full local painted bounds (including box shadows, active
/// flight shadows, press-scale transform on the owner box itself, and unclipped
/// descendants in unscaled world space) into capture device pixels
/// `[x0, y0, x1, y1]`. Returns `None` when conservative painted bounds cannot
/// be established so sibling coalescing stops conservatively.
#[allow(clippy::too_many_arguments)]
fn backdrop_painted_capture_rect(
    tree: &TreeTable,
    layout: &LayoutTable,
    transforms: &TransformTable,
    shapes: &ShapeTable,
    texts: &TextTable,
    media: &MediaTable,
    videos: &VideoTable,
    shaders: &ShaderTable,
    filters: &FilterTable,
    flights: &FlightTable,
    node: NodeIdx,
    box_id: BoxId,
    capture_xform: Mat2D,
) -> Option<[f32; 4]> {
    let rect = layout.solved_rect(box_id);
    if rect.width <= 0.0 || rect.height <= 0.0 {
        return None;
    }
    let owner_clip_axes = box_clip_axes(tree, layout, node);
    let subtree_local = compute_subtree_local_painted_bounds(
        tree,
        layout,
        transforms,
        shapes,
        texts,
        media,
        videos,
        shaders,
        filters,
        node,
        rect.width,
        rect.height,
        owner_clip_axes,
        true,
    )?;
    let (mut own_min_x, mut own_min_y, mut own_max_x, mut own_max_y) =
        box_local_paint_bounds_with_shadows(tree, layout, shapes, node, rect.width, rect.height);
    if let Some(fs) = flights.render_override(node).and_then(|o| o.shadow) {
        let max_spread = layout
            .box_paints(box_id)
            .iter()
            .filter_map(|&pid| shapes.paint(pid))
            .filter(|p| p.visible)
            .map(|p| p.shadow_spread.max(0.0))
            .fold(0.0f32, f32::max);
        let expand = max_spread + fs.blur.max(0.0) * 3.0;
        own_min_x = own_min_x.min(fs.offset_x - expand);
        own_min_y = own_min_y.min(fs.offset_y - expand);
        own_max_x = own_max_x.max(rect.width.max(0.0) + fs.offset_x + expand);
        own_max_y = own_max_y.max(rect.height.max(0.0) + fs.offset_y + expand);
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut include_transformed = |xform: Mat2D, (lx0, ly0, lx1, ly1): (f32, f32, f32, f32)| {
        let m = xform.values();
        for (lx, ly) in [(lx0, ly0), (lx1, ly0), (lx0, ly1), (lx1, ly1)] {
            let px = m[0] * lx + m[2] * ly + m[4];
            let py = m[1] * lx + m[3] * ly + m[5];
            if px.is_finite() && py.is_finite() {
                min_x = min_x.min(px);
                min_y = min_y.min(py);
                max_x = max_x.max(px);
                max_y = max_y.max(py);
            }
        }
    };
    // Descendants render with unscaled `transforms.world(node)`, while the owner
    // `BoxPaint` itself renders with `box_effective_world` (including `press_scale`).
    #[allow(clippy::arithmetic_side_effects)]
    let subtree_xform = capture_xform * transforms.world(node);
    #[allow(clippy::arithmetic_side_effects)]
    let owner_xform = capture_xform * box_effective_world(transforms, layout, node, box_id);
    include_transformed(subtree_xform, subtree_local);
    include_transformed(owner_xform, (own_min_x, own_min_y, own_max_x, own_max_y));
    if min_x < max_x && min_y < max_y {
        Some([min_x, min_y, max_x, max_y])
    } else {
        None
    }
}

#[inline]
fn node_has_awake_box_filter(tree: &TreeTable, node: NodeIdx) -> bool {
    let mut ch = tree.first_child(node);
    while ch.is_some() {
        if tree.kind(ch) == NodeKind::BoxFilter
            && !tree
                .flags(ch)
                .intersects(NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0))
        {
            return true;
        }
        ch = tree.next_sibling(ch);
    }
    false
}

#[inline]
fn rects_overlap(a: [f32; 4], b: [f32; 4]) -> bool {
    a[0] < b[2] && a[2] > b[0] && a[1] < b[3] && a[3] > b[1]
}

#[cfg(test)]
mod perf_opt_tests {
    use super::*;

    #[test]
    fn compute_shader_visible_local_bounds_clips_partial_and_offscreen() {
        let mut transforms = TransformTable::default();
        transforms.width = vec![440.0];
        transforms.height = vec![956.0];

        // Shader at x=31, y=30 with size 580x580 (overhangs right edge by 171pt).
        let world = Mat2D::from_translate(31.0, 30.0);
        let vis = compute_shader_visible_local_bounds(&transforms, world, 580.0, 580.0);
        assert!(vis.is_some(), "expected valid visible bounds");
        if let Some(vis) = vis {
            assert!((vis.0 - 0.0).abs() < 1e-4);
            assert!((vis.1 - 0.0).abs() < 1e-4);
            assert!((vis.2 - 409.0).abs() < 1e-4);
            assert!((vis.3 - 580.0).abs() < 1e-4);
        }

        // Shader completely off-screen right: empty clamped X span.
        let off = compute_shader_visible_local_bounds(
            &transforms,
            Mat2D::from_translate(500.0, 10.0),
            200.0,
            200.0,
        );
        assert!(off.is_some(), "expected clamped empty bounds");
        if let Some(off) = off {
            assert!(off.2 <= off.0, "expected empty x range, got {off:?}");
        }
    }

    #[test]
    fn occludable_clip_span_skips_safe_spans_and_protects_flights_and_effects() {
        let ctxs = Vec::new();
        let shaders = ShaderTable::new();

        // Safe clipped shader span strictly before occluder index 4.
        let safe_ops = vec![
            DrawOp::PushClipBox {
                node: NodeIdx(1),
                box_id: BoxId(1),
            },
            DrawOp::Shader {
                node: NodeIdx(2),
                shader_id: ShaderId(0),
            },
            DrawOp::PopClip,
            DrawOp::BoxPaint {
                node: NodeIdx(3),
                box_id: BoxId(2),
            },
        ];
        assert_eq!(
            find_occludable_clip_span_end(&ctxs, &safe_ops, 0, 3, &shaders),
            Some(2)
        );
        // Clip closing at or after occluder index must NOT be skipped.
        assert_eq!(
            find_occludable_clip_span_end(&ctxs, &safe_ops, 0, 2, &shaders),
            None
        );

        // Clip containing a LiftedFlight must NEVER be occluded.
        let with_flight = vec![
            DrawOp::PushClipBox {
                node: NodeIdx(1),
                box_id: BoxId(1),
            },
            DrawOp::LiftedFlight(NodeIdx(5)),
            DrawOp::PopClip,
        ];
        assert_eq!(
            find_occludable_clip_span_end(&ctxs, &with_flight, 0, 3, &shaders),
            None
        );

        // Clip containing PushIsolation must NOT be skipped as a clip span.
        let with_iso = vec![
            DrawOp::PushClipBox {
                node: NodeIdx(1),
                box_id: BoxId(1),
            },
            DrawOp::PushIsolation { node: NodeIdx(2) },
            DrawOp::PopIsolation { node: NodeIdx(2) },
            DrawOp::PopClip,
        ];
        assert_eq!(
            find_occludable_clip_span_end(&ctxs, &with_iso, 0, 4, &shaders),
            None
        );
    }

    #[test]
    fn clip_box_with_border_or_padding_inset_does_not_cover_full_viewport() {
        use nux_kernels::css_layout::{CssRole, keys};

        let mut tree = TreeTable::new(1);
        let mut transforms = TransformTable::new();
        let mut layout = LayoutTable::new();
        let mut texts = TextTable::new();
        let mut media = MediaTable::new();
        let mut videos = VideoTable::new();
        let mut scripts = ScriptTable::new();
        let input = InputTable::new();

        // Root viewport 400x800, child box 400x800 at (0, 0) with overflow: hidden.
        let clip_node = tree
            .create_node(
                NodeIdx::ROOT,
                None,
                NodeKind::Box,
                409,
                1,
                StackingCtxId::ROOT,
            )
            .idx;
        let clip_box = layout.alloc_box(clip_node, CssRole::Box);
        tree.set_payload(clip_node, clip_box.0);
        layout.mark_children_dirty(BoxId::ROOT);

        transforms.ensure_and_reset_slot(clip_node);
        if let Some(w) = transforms.width.get_mut(NodeIdx::ROOT.as_usize()) {
            *w = 400.0;
        }
        if let Some(h) = transforms.height.get_mut(NodeIdx::ROOT.as_usize()) {
            *h = 800.0;
        }
        if let Some(m) = transforms.world.get_mut(clip_node.as_usize()) {
            *m = Mat2D::default();
        }

        // width = 400px (kind=1 Length), height = 800px, overflow-x/y = 2 (Hidden).
        layout.set_css_property(clip_box, keys::WIDTH_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            clip_box,
            keys::WIDTH_KIND.saturating_add(1),
            BorrowedValue::Number(400.0),
        );
        layout.set_css_property(clip_box, keys::HEIGHT_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            clip_box,
            keys::HEIGHT_KIND.saturating_add(1),
            BorrowedValue::Number(800.0),
        );
        layout.set_css_property(clip_box, keys::OVERFLOW_X, BorrowedValue::Unsigned(2));
        layout.set_css_property(clip_box, keys::OVERFLOW_Y, BorrowedValue::Unsigned(2));

        // 1. Zero border + zero padding: padding box is [0..400, 0..800] -> covers full viewport.
        let _ = layout.solve(
            &mut tree,
            &mut transforms,
            &mut texts,
            &mut media,
            &mut videos,
            &mut scripts,
            &input,
        );
        if let Some(m) = transforms.world.get_mut(clip_node.as_usize()) {
            *m = Mat2D::default();
        }
        assert!(clip_box_covers_full_viewport(
            &transforms,
            &layout,
            clip_node,
            clip_box,
            400.0,
            800.0,
        ));

        // 2. Adding a 10px top border insets the padding clip to y=[10..800] -> MUST NOT cover viewport!
        layout.set_css_property(clip_box, keys::BORDER_TOP, BorrowedValue::Number(10.0));
        let _ = layout.solve(
            &mut tree,
            &mut transforms,
            &mut texts,
            &mut media,
            &mut videos,
            &mut scripts,
            &input,
        );
        if let Some(m) = transforms.world.get_mut(clip_node.as_usize()) {
            *m = Mat2D::default();
        }
        assert!(!clip_box_covers_full_viewport(
            &transforms,
            &layout,
            clip_node,
            clip_box,
            400.0,
            800.0,
        ));

        // 3. Zero border + 8px top padding with `clip_content_box = true` insets content clip -> MUST NOT cover viewport!
        layout.set_css_property(clip_box, keys::BORDER_TOP, BorrowedValue::Number(0.0));
        layout.set_css_property(clip_box, keys::PADDING_TOP, BorrowedValue::Number(8.0));
        layout.set_clip_content_box(clip_box, true);
        let _ = layout.solve(
            &mut tree,
            &mut transforms,
            &mut texts,
            &mut media,
            &mut videos,
            &mut scripts,
            &input,
        );
        if let Some(m) = transforms.world.get_mut(clip_node.as_usize()) {
            *m = Mat2D::default();
        }
        assert!(!clip_box_covers_full_viewport(
            &transforms,
            &layout,
            clip_node,
            clip_box,
            400.0,
            800.0,
        ));
    }

    #[test]
    fn subtree_needs_opacity_isolation_checks_image_blend_and_text_stroke_or_feather() {
        use crate::shape::{FeatherSpec, PaintOwner};
        use crate::text::{PROP_TEXT_HEIGHT, PROP_TEXT_WIDTH};
        use nux_kernels::css_layout::CssRole;
        use nux_render_api::{RenderImageSizeState, StrokeCap, StrokeJoin};
        use std::rc::Rc;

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

        let mut tree = TreeTable::new(1);
        let mut transforms = TransformTable::new();
        let mut layout = LayoutTable::new();
        let mut shapes = ShapeTable::new();
        let mut texts = TextTable::new();
        let mut media = MediaTable::new();
        let videos = VideoTable::new();
        let shaders = ShaderTable::new();
        let filters = FilterTable::new();
        let flights = FlightTable::new();

        let owner_node = tree
            .create_node(
                NodeIdx::ROOT,
                None,
                NodeKind::Box,
                409,
                1,
                StackingCtxId::ROOT,
            )
            .idx;
        let owner_box = layout.alloc_box(owner_node, CssRole::Box);
        tree.set_payload(owner_node, owner_box.0);

        // Child 1: Image at (0, 0) with 40x40 asset.
        let img_node = tree
            .create_node(
                owner_node,
                None,
                NodeKind::Image,
                100,
                2,
                StackingCtxId::ROOT,
            )
            .idx;
        let img_id = media.alloc_image(img_node);
        tree.set_payload(img_node, img_id.0);
        media.register_image(1, Rc::new(StubImg(40, 40, RenderImageSizeState::default())));
        media.set_image_property(
            img_id,
            crate::media::PROP_IMAGE_ASSET_ID,
            BorrowedValue::Unsigned(1),
        );
        media.set_solved_size(img_id, 40.0, 40.0);

        // Child 2: Disjoint Text at (200, 0) with 60x20 bounds.
        let txt_node = tree
            .create_node(
                owner_node,
                None,
                NodeKind::Text,
                134,
                3,
                StackingCtxId::ROOT,
            )
            .idx;
        let txt_id = texts.alloc_text(txt_node);
        tree.set_payload(txt_node, txt_id.0);
        let style_node = tree
            .create_node(
                txt_node,
                None,
                NodeKind::TextStyle,
                573,
                4,
                StackingCtxId::ROOT,
            )
            .idx;
        let style_id = texts.alloc_style(txt_id, style_node);
        let paint_node = tree
            .create_node(
                style_node,
                None,
                NodeKind::Paint,
                20,
                5,
                StackingCtxId::ROOT,
            )
            .idx;
        let paint_id = shapes.alloc_paint(
            PaintOwner::TextStyle(style_id),
            txt_node,
            paint_node,
            PaintKind::Fill {
                fill_rule: FillRule::NonZero,
            },
        );
        texts.attach_style_paint(style_id, paint_id);
        texts.set_text_property(txt_id, PROP_TEXT_WIDTH, BorrowedValue::Number(60.0));
        texts.set_text_property(txt_id, PROP_TEXT_HEIGHT, BorrowedValue::Number(20.0));

        transforms.ensure_and_reset_slot(paint_node);
        if let Some(m) = transforms.world.get_mut(owner_node.as_usize()) {
            *m = Mat2D::default();
        }
        if let Some(m) = transforms.world.get_mut(img_node.as_usize()) {
            *m = Mat2D::default();
        }
        if let Some(m) = transforms.world.get_mut(txt_node.as_usize()) {
            *m = Mat2D::from_translate(200.0, 0.0);
        }

        // Baseline: disjoint SrcOver image + SrcOver filled text -> skips isolation!
        assert!(!subtree_needs_opacity_isolation(
            &tree, &layout, &transforms, &shapes, &texts, &media, &videos, &shaders, &filters,
            &flights, owner_node, false, true,
        ));

        // 1. Non-SrcOver blend mode on Image must require isolation.
        if let Some(img) = media.image_mut(img_id) {
            img.blend_mode = BlendMode::Multiply;
        }
        assert!(subtree_needs_opacity_isolation(
            &tree, &layout, &transforms, &shapes, &texts, &media, &videos, &shaders, &filters,
            &flights, owner_node, false, true,
        ));
        if let Some(img) = media.image_mut(img_id) {
            img.blend_mode = BlendMode::SrcOver;
        }

        // 2. Stroked Text paint must require isolation.
        if let Some(p) = shapes.paint_mut(paint_id) {
            p.kind = PaintKind::Stroke {
                thickness: 2.0,
                cap: StrokeCap::Butt,
                join: StrokeJoin::Miter,
                transform_affects_stroke: true,
            };
        }
        assert!(subtree_needs_opacity_isolation(
            &tree, &layout, &transforms, &shapes, &texts, &media, &videos, &shaders, &filters,
            &flights, owner_node, false, true,
        ));

        // 3. Feathered Text fill paint must require isolation.
        if let Some(p) = shapes.paint_mut(paint_id) {
            p.kind = PaintKind::Fill {
                fill_rule: FillRule::NonZero,
            };
            p.feather = Some(FeatherSpec {
                enabled: true,
                inner: false,
                strength: 4.0,
                offset_x: 0.0,
                offset_y: 2.0,
            });
        }
        assert!(subtree_needs_opacity_isolation(
            &tree, &layout, &transforms, &shapes, &texts, &media, &videos, &shaders, &filters,
            &flights, owner_node, false, true,
        ));
    }

    #[test]
    fn occlusion_culling_protects_feedback_shader_paint_on_box_shape_and_text() {
        use crate::shader::{PROP_SHADER_DRAWABLE_HAS_FEEDBACK, ShaderNodeRole};

        let mut shaders = ShaderTable::new();
        let owner_box_node = NodeIdx(10);
        let owner_shape_node = NodeIdx(11);
        let owner_text_node = NodeIdx(12);
        let plain_box_node = NodeIdx(13);

        for (i, owner) in [owner_box_node, owner_shape_node, owner_text_node]
            .into_iter()
            .enumerate()
        {
            let sp = shaders.alloc_shader(
                NodeIdx(100u32.saturating_add(i as u32)),
                owner,
                ShaderNodeRole::Paint,
            );
            shaders.set_shader_property(
                sp,
                PROP_SHADER_DRAWABLE_HAS_FEEDBACK,
                BorrowedValue::Bool(true),
            );
        }

        let ctxs = Vec::new();
        assert!(!op_safe_to_occlude(
            &ctxs,
            DrawOp::BoxPaint {
                node: owner_box_node,
                box_id: BoxId(1),
            },
            &shaders,
        ));
        assert!(!op_safe_to_occlude(
            &ctxs,
            DrawOp::Shape {
                node: owner_shape_node,
                shape_id: ShapeId(1),
            },
            &shaders,
        ));
        assert!(!op_safe_to_occlude(
            &ctxs,
            DrawOp::Text {
                node: owner_text_node,
                text_id: TextId(1),
            },
            &shaders,
        ));
        assert!(op_safe_to_occlude(
            &ctxs,
            DrawOp::BoxPaint {
                node: plain_box_node,
                box_id: BoxId(2),
            },
            &shaders,
        ));

        // Nested ChildCtx containing a feedback ShaderPaint owner must also stay protected.
        let nested = vec![StackingCtx {
            alive: true,
            owner: NodeIdx(50),
            z_index: 0,
            fade_outside: 0,
            above_rank: 0.0,
            items: vec![DrawOp::BoxPaint {
                node: owner_box_node,
                box_id: BoxId(1),
            }],
            dirty: false,
        }];
        assert!(!ctx_safe_to_occlude(&nested, StackingCtxId(0), &shaders, 0));
    }

    #[test]
    fn draw_subrect_image_uses_clamped_mesh_only_for_oversized_backing() {
        use nux_render_api::{RecordingFactory, RenderImageSizeState};
        use std::rc::Rc;

        struct FakeImg(u32, u32, RenderImageSizeState);
        impl RenderImage for FakeImg {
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
                Rc::new(FakeImg(self.0, self.1, RenderImageSizeState::default()))
            }
            fn image_identity(&self) -> usize {
                std::ptr::from_ref(self) as usize
            }
        }

        // Exact backing (100x100 active inside 100x100 backing) -> fast drawImage path.
        let mut factory = RecordingFactory::new();
        let mut renderer = factory.make_renderer();
        let exact_img = FakeImg(100, 100, RenderImageSizeState::default());
        draw_subrect_image(
            &mut factory,
            &mut renderer,
            &exact_img,
            100,
            100,
            100.0,
            100.0,
            Mat2D::default(),
            1.0,
        );
        let exact_log = factory.stream();
        assert!(
            exact_log.contains("drawImage "),
            "expected drawImage: {exact_log}"
        );
        assert!(
            !exact_log.contains("drawImageMesh"),
            "exact backing must not allocate mesh buffers: {exact_log}"
        );

        // Oversized backing (100x100 active inside 128x128 backing) -> 3x3 clamped mesh (9 verts, 24 indices).
        let mut factory2 = RecordingFactory::new();
        let mut renderer2 = factory2.make_renderer();
        let oversized_img = FakeImg(128, 128, RenderImageSizeState::default());
        draw_subrect_image(
            &mut factory2,
            &mut renderer2,
            &oversized_img,
            100,
            100,
            100.0,
            100.0,
            Mat2D::default(),
            1.0,
        );
        let mesh_log = factory2.stream();
        assert!(
            mesh_log.contains("drawImageMesh"),
            "oversized backing must use clamped drawImageMesh: {mesh_log}"
        );
    }

    #[test]
    fn subtree_needs_opacity_isolation_gates_ore_draws_on_allow_nested_filters() {
        use crate::shader::ShaderNodeRole;
        use crate::shape::PaintOwner;
        use nux_kernels::css_layout::{CssRole, keys};

        let solve_box = |tree: &mut TreeTable,
                         transforms: &mut TransformTable,
                         layout: &mut LayoutTable,
                         box_id: BoxId,
                         w: f32,
                         h: f32| {
            let mut texts = TextTable::new();
            let mut media = MediaTable::new();
            let mut videos = VideoTable::new();
            let mut scripts = ScriptTable::new();
            let input = InputTable::new();
            layout.mark_children_dirty(BoxId::ROOT);
            layout.set_css_property(box_id, keys::DISPLAY, BorrowedValue::Unsigned(1));
            layout.set_css_property(box_id, keys::WIDTH_KIND, BorrowedValue::Unsigned(1));
            layout.set_css_property(
                box_id,
                keys::WIDTH_KIND.saturating_add(1),
                BorrowedValue::Number(w),
            );
            layout.set_css_property(box_id, keys::HEIGHT_KIND, BorrowedValue::Unsigned(1));
            layout.set_css_property(
                box_id,
                keys::HEIGHT_KIND.saturating_add(1),
                BorrowedValue::Number(h),
            );
            let _ = layout.solve(
                tree,
                transforms,
                &mut texts,
                &mut media,
                &mut videos,
                &mut scripts,
                &input,
            );
        };

        let mut tree = TreeTable::new(1);
        let mut transforms = TransformTable::new();
        let mut layout = LayoutTable::new();
        let mut shapes = ShapeTable::new();
        let texts = TextTable::new();
        let media = MediaTable::new();
        let videos = VideoTable::new();
        let mut shaders = ShaderTable::new();
        let filters = FilterTable::new();
        let flights = FlightTable::new();

        // Translucent container box (200x200) with a lone ShaderDrawable (no fill):
        // single-leaf fast path must skip isolation even when interleaved ORE is supported.
        let owner_node = tree
            .create_node(
                NodeIdx::ROOT,
                None,
                NodeKind::Box,
                409,
                1,
                StackingCtxId::ROOT,
            )
            .idx;
        let owner_box = layout.alloc_box(owner_node, CssRole::Box);
        tree.set_payload(owner_node, owner_box.0);
        transforms.ensure_and_reset_slot(owner_node);
        solve_box(&mut tree, &mut transforms, &mut layout, owner_box, 200.0, 200.0);

        let shader_node = tree
            .create_node(
                owner_node,
                None,
                NodeKind::ShaderDrawable,
                63000,
                2,
                StackingCtxId::ROOT,
            )
            .idx;
        let sid = shaders.alloc_shader(shader_node, owner_node, ShaderNodeRole::Surface);
        tree.set_payload(shader_node, sid.0);
        transforms.ensure_and_reset_slot(shader_node);
        if let Some(w) = transforms.width.get_mut(shader_node.as_usize()) {
            *w = 200.0;
        }
        if let Some(h) = transforms.height.get_mut(shader_node.as_usize()) {
            *h = 100.0;
        }
        if let Some(m) = transforms.world.get_mut(shader_node.as_usize()) {
            *m = Mat2D::from_translate(0.0, 50.0);
        }

        assert!(
            !subtree_needs_opacity_isolation(
                &tree, &layout, &transforms, &shapes, &texts, &media, &videos, &shaders, &filters,
                &flights, owner_node, false, true,
            ),
            "lone ShaderDrawable without overlapping layers must keep zero-overhead fast path"
        );

        // Adding a dark fill on the container overlaps the partial ShaderDrawable ->
        // must isolate when allow_nested_filters==true and stay skipped when false.
        let fill_node = tree
            .create_node(
                owner_node,
                None,
                NodeKind::Paint,
                20,
                3,
                StackingCtxId::ROOT,
            )
            .idx;
        let fill_id = shapes.alloc_paint(
            PaintOwner::Box(owner_box),
            owner_node,
            fill_node,
            PaintKind::Fill {
                fill_rule: FillRule::NonZero,
            },
        );
        layout.attach_box_paint(owner_box, fill_id);
        transforms.ensure_and_reset_slot(fill_node);

        assert!(
            subtree_needs_opacity_isolation(
                &tree, &layout, &transforms, &shapes, &texts, &media, &videos, &shaders, &filters,
                &flights, owner_node, false, true,
            ),
            "fill + overlapping ShaderDrawable must isolate when interleaved ORE is supported"
        );
        assert!(
            !subtree_needs_opacity_isolation(
                &tree, &layout, &transforms, &shapes, &texts, &media, &videos, &shaders, &filters,
                &flights, owner_node, false, false,
            ),
            "fill + overlapping ShaderDrawable must stay bypassed when interleaved ORE is unsupported"
        );

        // Same gating for Model3d and Scene3d.
        for kind in [NodeKind::Model3d, NodeKind::Scene3d] {
            let mut t2 = TreeTable::new(1);
            let mut tr2 = TransformTable::new();
            let mut l2 = LayoutTable::new();
            let mut sh2 = ShapeTable::new();
            let o2 = t2
                .create_node(NodeIdx::ROOT, None, NodeKind::Box, 409, 1, StackingCtxId::ROOT)
                .idx;
            let ob2 = l2.alloc_box(o2, CssRole::Box);
            t2.set_payload(o2, ob2.0);
            tr2.ensure_and_reset_slot(o2);
            solve_box(&mut t2, &mut tr2, &mut l2, ob2, 120.0, 120.0);
            let p2_node = t2
                .create_node(o2, None, NodeKind::Paint, 20, 2, StackingCtxId::ROOT)
                .idx;
            let p2 = sh2.alloc_paint(
                PaintOwner::Box(ob2),
                o2,
                p2_node,
                PaintKind::Fill {
                    fill_rule: FillRule::NonZero,
                },
            );
            l2.attach_box_paint(ob2, p2);
            let ore_node = t2
                .create_node(o2, None, kind, 63014, 3, StackingCtxId::ROOT)
                .idx;
            tr2.ensure_and_reset_slot(ore_node);
            if let Some(w) = tr2.width.get_mut(ore_node.as_usize()) {
                *w = 80.0;
            }
            if let Some(h) = tr2.height.get_mut(ore_node.as_usize()) {
                *h = 80.0;
            }
            assert!(
                subtree_needs_opacity_isolation(
                    &t2, &l2, &tr2, &sh2, &texts, &media, &videos, &shaders, &filters, &flights,
                    o2, false, true,
                ),
                "{kind:?} overlapping fill must isolate when allow_nested_filters=true"
            );
            assert!(
                !subtree_needs_opacity_isolation(
                    &t2, &l2, &tr2, &sh2, &texts, &media, &videos, &shaders, &filters, &flights,
                    o2, false, false,
                ),
                "{kind:?} must bypass isolation when allow_nested_filters=false"
            );
        }

        // Box with both solid fill AND awake ShaderPaint must isolate only when allow_nested_filters=true.
        let mut t3 = TreeTable::new(1);
        let mut tr3 = TransformTable::new();
        let mut l3 = LayoutTable::new();
        let mut sh3 = ShapeTable::new();
        let mut s3 = ShaderTable::new();
        let o3 = t3
            .create_node(NodeIdx::ROOT, None, NodeKind::Box, 409, 1, StackingCtxId::ROOT)
            .idx;
        let ob3 = l3.alloc_box(o3, CssRole::Box);
        t3.set_payload(o3, ob3.0);
        tr3.ensure_and_reset_slot(o3);
        solve_box(&mut t3, &mut tr3, &mut l3, ob3, 100.0, 100.0);
        let p3_node = t3
            .create_node(o3, None, NodeKind::Paint, 20, 2, StackingCtxId::ROOT)
            .idx;
        let p3 = sh3.alloc_paint(
            PaintOwner::Box(ob3),
            o3,
            p3_node,
            PaintKind::Fill {
                fill_rule: FillRule::NonZero,
            },
        );
        l3.attach_box_paint(ob3, p3);
        let sp_node = t3
            .create_node(o3, None, NodeKind::ShaderPaint, 63002, 3, StackingCtxId::ROOT)
            .idx;
        let sp_id = s3.alloc_shader(sp_node, o3, ShaderNodeRole::Paint);
        t3.set_payload(sp_node, sp_id.0);
        tr3.ensure_and_reset_slot(sp_node);
        assert!(subtree_needs_opacity_isolation(
            &t3, &l3, &tr3, &sh3, &texts, &media, &videos, &s3, &filters, &flights, o3, false,
            true,
        ));
        assert!(!subtree_needs_opacity_isolation(
            &t3, &l3, &tr3, &sh3, &texts, &media, &videos, &s3, &filters, &flights, o3, false,
            false,
        ));

        // Implicit stroke-only Shape + ShaderPaint (invisible stroke supplying ribbon thickness,
        // shader does NOT read stroke_uv): capture bounds MUST include ribbon outset and
        // subtree_needs_opacity_isolation MUST isolate when interleaved ORE is supported.
        let mut t4 = TreeTable::new(1);
        let mut tr4 = TransformTable::new();
        let mut l4 = LayoutTable::new();
        let mut sh4 = ShapeTable::new();
        let mut s4 = ShaderTable::new();
        let o4 = t4
            .create_node(NodeIdx::ROOT, None, NodeKind::Box, 409, 1, StackingCtxId::ROOT)
            .idx;
        let ob4 = l4.alloc_box(o4, CssRole::Box);
        t4.set_payload(o4, ob4.0);
        tr4.ensure_and_reset_slot(o4);
        solve_box(&mut t4, &mut tr4, &mut l4, ob4, 20.0, 20.0);
        let shape_node = t4
            .create_node(o4, None, NodeKind::Shape, 3, 2, StackingCtxId::ROOT)
            .idx;
        let shape_id = sh4.alloc_shape(shape_node);
        t4.set_payload(shape_node, shape_id.0);
        let path_node = t4
            .create_node(shape_node, None, NodeKind::Path, 4, 20, StackingCtxId::ROOT)
            .idx;
        let path_id = sh4.alloc_path(
            shape_id,
            path_node,
            crate::shape::PathKind::Ellipse {
                width: 20.0,
                height: 20.0,
                origin_x: 0.0,
                origin_y: 0.0,
            },
        );
        t4.set_payload(path_node, path_id.0);
        let stroke_node = t4
            .create_node(shape_node, None, NodeKind::Paint, 24, 3, StackingCtxId::ROOT)
            .idx;
        let stroke_id = sh4.alloc_paint(
            PaintOwner::Shape(shape_id),
            shape_node,
            stroke_node,
            PaintKind::Stroke {
                thickness: 12.0,
                cap: nux_render_api::StrokeCap::Round,
                join: nux_render_api::StrokeJoin::Round,
                transform_affects_stroke: true,
            },
        );
        if let Some(p) = sh4.paint_mut(stroke_id) {
            p.visible = false; // invisible authored stroke supplying implicit ribbon thickness
        }
        let sp4_node = t4
            .create_node(shape_node, None, NodeKind::ShaderPaint, 63002, 4, StackingCtxId::ROOT)
            .idx;
        let sp4_id = s4.alloc_shader(sp4_node, shape_node, ShaderNodeRole::Paint);
        t4.set_payload(sp4_node, sp4_id.0);
        tr4.ensure_and_reset_slot(sp4_node);
        let rigs4 = crate::rig::RigTable::new();
        let mut fac4 = nux_render_api::NullFactory;
        sh4.rebuild_dirty(&t4, &tr4, &rigs4, &mut fac4);

        assert!(subtree_needs_opacity_isolation(
            &t4, &l4, &tr4, &sh4, &texts, &media, &videos, &s4, &filters, &flights, o4, false,
            true,
        ));
        let ribbon_bounds = compute_subtree_local_painted_bounds(
            &t4,
            &l4,
            &tr4,
            &sh4,
            &texts,
            &media,
            &videos,
            &s4,
            &filters,
            o4,
            20.0,
            20.0,
            (false, false),
            true,
        )
        .expect("implicit stroke ribbon shape must compute capture bounds");
        assert!(
            ribbon_bounds.0 <= -6.0
                && ribbon_bounds.1 <= -6.0
                && ribbon_bounds.2 >= 26.0
                && ribbon_bounds.3 >= 26.0,
            "implicit stroke ribbon capture bounds must include >= half-thickness (6pt) outset, got {ribbon_bounds:?}"
        );

        // Rotated 45-degree descendant with ShaderEffect (pad=10pt): owner-axis capture
        // expansion must transform the padding box (~14.14pt per axis, NOT unrotated 10pt).
        let mut t5 = TreeTable::new(1);
        let mut tr5 = TransformTable::new();
        let mut l5 = LayoutTable::new();
        let sh5 = ShapeTable::new();
        let mut s5 = ShaderTable::new();
        {
            use nux_render_api::shader_asset::{
                NUX_INTERFACE_SECTION, RSTB_MAGIC, RSTB_VERSION, WGSL_BINDING_MAP_TARGET,
                WGSL_SOURCE_TARGET,
            };
            use nux_render_api::{
                Material3dFlags, ShaderGeometryKind, ShaderHookKind, ShaderInterface,
                ShaderReadFlags, encode_shader_interface,
            };
            let iface = ShaderInterface {
                hook_kind: ShaderHookKind::LayerEffect,
                geometry: ShaderGeometryKind::Quad,
                reads: ShaderReadFlags::default(),
                ubo_size: 0,
                fields: Vec::new(),
                textures: Vec::new(),
                passes: Vec::new(),
                material_flags: Material3dFlags::default(),
            };
            let nxif = encode_shader_interface(&iface).unwrap_or_default();
            let mut rstb = vec![0u8];
            rstb.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
            rstb.extend_from_slice(&RSTB_VERSION.to_le_bytes());
            rstb.push(2u8); // variants
            rstb.push(1u8); // sections
            rstb.push(WGSL_SOURCE_TARGET);
            rstb.extend_from_slice(&0u32.to_le_bytes());
            rstb.extend_from_slice(&4u32.to_le_bytes());
            rstb.push(WGSL_BINDING_MAP_TARGET);
            rstb.extend_from_slice(&4u32.to_le_bytes());
            rstb.extend_from_slice(&2u32.to_le_bytes());
            rstb.push(NUX_INTERFACE_SECTION);
            rstb.extend_from_slice(&(nxif.len() as u16).to_le_bytes());
            rstb.extend_from_slice(&nxif);
            rstb.extend_from_slice(b"wgsl{}");
            s5.register_shader_asset(1, "fx/blur.wgsl", rstb)
                .expect("register layer effect");
        }
        let o5 = t5
            .create_node(NodeIdx::ROOT, None, NodeKind::Box, 409, 1, StackingCtxId::ROOT)
            .idx;
        let ob5 = l5.alloc_box(o5, CssRole::Box);
        t5.set_payload(o5, ob5.0);
        tr5.ensure_and_reset_slot(o5);
        solve_box(&mut t5, &mut tr5, &mut l5, ob5, 20.0, 20.0);
        let rot_node = t5
            .create_node(o5, None, NodeKind::Box, 409, 2, StackingCtxId::ROOT)
            .idx;
        let rot_box = l5.alloc_box(rot_node, CssRole::Box);
        t5.set_payload(rot_node, rot_box.0);
        tr5.ensure_and_reset_slot(rot_node);
        l5.mark_children_dirty(ob5);
        solve_box(&mut t5, &mut tr5, &mut l5, rot_box, 20.0, 20.0);
        let eff_node = t5
            .create_node(rot_node, None, NodeKind::ShaderEffect, 63001, 3, StackingCtxId::ROOT)
            .idx;
        let eff_id = s5.alloc_shader(eff_node, rot_node, ShaderNodeRole::Effect);
        t5.set_payload(eff_node, eff_id.0);
        s5.set_shader_property(
            eff_id,
            crate::shader::PROP_SHADER_EFFECT_ASSET_ID,
            BorrowedValue::Unsigned(1),
        );
        s5.set_shader_property(
            eff_id,
            crate::shader::PROP_SHADER_EFFECT_MAX_SAMPLE_OFFSET,
            BorrowedValue::Number(10.0),
        );
        tr5.ensure_and_reset_slot(eff_node);
        assert!(s5.is_effect_active(eff_id));
        let (sin45, cos45) = std::f32::consts::FRAC_PI_4.sin_cos();
        if let Some(m) = tr5.world.get_mut(rot_node.as_usize()) {
            *m = Mat2D::new(cos45, sin45, -sin45, cos45, 0.0, 0.0);
        }
        assert!(subtree_needs_opacity_isolation(
            &t5, &l5, &tr5, &sh5, &texts, &media, &videos, &s5, &filters, &flights, o5, false,
            true,
        ));
        assert!(!subtree_needs_opacity_isolation(
            &t5, &l5, &tr5, &sh5, &texts, &media, &videos, &s5, &filters, &flights, o5, false,
            false,
        ));
        let rot_bounds = compute_subtree_local_painted_bounds(
            &t5,
            &l5,
            &tr5,
            &sh5,
            &texts,
            &media,
            &videos,
            &s5,
            &filters,
            o5,
            20.0,
            20.0,
            (false, false),
            true,
        )
        .expect("rotated shader-effect descendant bounds");
        // The 20x20 rotated square itself spans x in [-14.14..14.14], y in [0..28.28];
        // adding rotated 10pt padding expands each side by another 10*sqrt(2) (~14.14pt).
        let expected_min_x = -20.0 * sin45 - 10.0 * (cos45 + sin45);
        let expected_max_x = 20.0 * cos45 + 10.0 * (cos45 + sin45);
        let expected_min_y = -10.0 * (cos45 + sin45);
        let expected_max_y = 20.0 * (cos45 + sin45) + 10.0 * (cos45 + sin45);
        assert!(
            rot_bounds.0 <= expected_min_x + 1e-3
                && rot_bounds.1 <= expected_min_y + 1e-3
                && rot_bounds.2 >= expected_max_x - 1e-3
                && rot_bounds.3 >= expected_max_y - 1e-3,
            "rotated 45-deg ShaderEffect padding must expand by ~14.14pt per axis: got {rot_bounds:?}, expected <= ({expected_min_x}, {expected_min_y}) .. >= ({expected_max_x}, {expected_max_y})"
        );
    }

    #[test]
    fn check_direct_ore_producer_transform_enforces_axis_aligned_1x_density_and_integer_origin() {
        // 1. Exact 1x fullscreen @3x (440x956 pt -> 1320x2868 px): accepted.
        let ok = check_direct_ore_producer_transform(
            Mat2D::default(),
            440.0,
            956.0,
            1320,
            2868,
            3.0,
            3.0,
        );
        assert_eq!(ok, Some(([0.0, 0.0, 440.0, 956.0], 0.0, 0.0)));

        // 2. Padded ShaderEffect with integer negative origin (-8, -8) @3x -> (-24, -24) px: accepted.
        let padded = check_direct_ore_producer_transform(
            Mat2D::from_translate(-8.0, -8.0),
            456.0,
            972.0,
            1368,
            2916,
            3.0,
            3.0,
        );
        assert_eq!(padded, Some(([-8.0, -8.0, 448.0, 964.0], -24.0, -24.0)));

        // 3. Rotated transform: MUST reject.
        let (s, c) = 0.2f32.sin_cos();
        assert!(
            check_direct_ore_producer_transform(
                Mat2D::new(c, s, -s, c, 0.0, 0.0),
                440.0,
                956.0,
                1320,
                2868,
                3.0,
                3.0,
            )
            .is_none()
        );

        // 4. Negative scale (flipped): MUST reject.
        assert!(
            check_direct_ore_producer_transform(
                Mat2D::new(-1.0, 0.0, 0.0, 1.0, 440.0, 0.0),
                440.0,
                956.0,
                1320,
                2868,
                3.0,
                3.0,
            )
            .is_none()
        );

        // 5. Lower resolution_scale (0.5x = 660x1434 vs 3.0 scene scale): MUST reject.
        assert!(
            check_direct_ore_producer_transform(
                Mat2D::default(),
                440.0,
                956.0,
                660,
                1434,
                3.0,
                3.0,
            )
            .is_none()
        );

        // 6. Fractional pixel origin (10.33pt @1x): MUST reject.
        assert!(
            check_direct_ore_producer_transform(
                Mat2D::from_translate(10.33, 0.0),
                400.0,
                400.0,
                400,
                400,
                1.0,
                1.0,
            )
            .is_none()
        );

        // 7. Subtle scale drift (1.00095 on 256px -> 0.243px extent mismatch): MUST reject.
        assert!(
            check_direct_ore_producer_transform(
                Mat2D::from_scale(1.00095, 1.0),
                256.0,
                192.0,
                256,
                192,
                1.0,
                1.0,
            )
            .is_none()
        );
    }

    #[test]
    fn backdrop_painted_capture_rect_preserves_unscaled_descendant_bounds_under_press_scale() {
        use nux_kernels::css_layout::{CssRole, keys};

        let mut tree = TreeTable::new(1);
        let mut transforms = TransformTable::new();
        let mut layout = LayoutTable::new();
        let shapes = ShapeTable::new();
        let mut texts = TextTable::new();
        let mut media = MediaTable::new();
        let mut videos = VideoTable::new();
        let mut scripts = ScriptTable::new();
        let shaders = ShaderTable::new();
        let filters = FilterTable::new();
        let mut input = InputTable::new();
        let semantics = crate::semantics::SemanticsTable::new();
        let mut scrolls = crate::scroll::ScrollTable::new();
        let mut draw_order = DrawOrder::new();
        let flights = FlightTable::new();

        if let Some(w) = transforms.width.get_mut(NodeIdx::ROOT.as_usize()) {
            *w = 300.0;
        }
        if let Some(h) = transforms.height.get_mut(NodeIdx::ROOT.as_usize()) {
            *h = 200.0;
        }
        let root_box = layout.alloc_box(NodeIdx::ROOT, CssRole::Box);
        tree.set_payload(NodeIdx::ROOT, root_box.0);
        layout.set_css_property(root_box, keys::DISPLAY, BorrowedValue::Unsigned(1));
        layout.set_css_property(root_box, keys::WIDTH_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            root_box,
            keys::WIDTH_KIND.saturating_add(1),
            BorrowedValue::Number(300.0),
        );
        layout.set_css_property(root_box, keys::HEIGHT_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            root_box,
            keys::HEIGHT_KIND.saturating_add(1),
            BorrowedValue::Number(200.0),
        );

        // Owner glass button: 40x40 at (20, 20) with press_scale = 0.5 (pressed!).
        let owner = tree
            .create_node(
                NodeIdx::ROOT,
                None,
                NodeKind::Box,
                409,
                1,
                StackingCtxId::ROOT,
            )
            .idx;
        let owner_box = layout.alloc_box(owner, CssRole::Box);
        tree.set_payload(owner, owner_box.0);
        transforms.ensure_and_reset_slot(owner);
        layout.set_css_property(owner_box, keys::DISPLAY, BorrowedValue::Unsigned(1));
        layout.set_css_property(owner_box, keys::POSITION, BorrowedValue::Unsigned(2));
        layout.set_css_property(
            owner_box,
            keys::INSET_TOP_KIND.saturating_add(9),
            BorrowedValue::Unsigned(1),
        );
        layout.set_css_property(
            owner_box,
            keys::INSET_TOP_KIND.saturating_add(10),
            BorrowedValue::Number(20.0),
        );
        layout.set_css_property(owner_box, keys::INSET_TOP_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            owner_box,
            keys::INSET_TOP_KIND.saturating_add(1),
            BorrowedValue::Number(20.0),
        );
        layout.set_css_property(owner_box, keys::WIDTH_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            owner_box,
            keys::WIDTH_KIND.saturating_add(1),
            BorrowedValue::Number(40.0),
        );
        layout.set_css_property(owner_box, keys::HEIGHT_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            owner_box,
            keys::HEIGHT_KIND.saturating_add(1),
            BorrowedValue::Number(40.0),
        );
        layout.set_css_property(owner_box, keys::PRESSABLE, BorrowedValue::Unsigned(1));
        layout.set_css_property(owner_box, keys::PRESS_SCALE, BorrowedValue::Number(0.5));
        tree.set_flag(owner, NodeFlags::PRESSABLE, true);

        // Unclipped overflowing child extending right to x = 80 in world space (local x = 30..60).
        let child = tree
            .create_node(owner, None, NodeKind::Box, 409, 2, StackingCtxId::ROOT)
            .idx;
        let child_box = layout.alloc_box(child, CssRole::Box);
        tree.set_payload(child, child_box.0);
        transforms.ensure_and_reset_slot(child);
        layout.set_css_property(child_box, keys::DISPLAY, BorrowedValue::Unsigned(1));
        layout.set_css_property(child_box, keys::POSITION, BorrowedValue::Unsigned(2));
        layout.set_css_property(
            child_box,
            keys::INSET_TOP_KIND.saturating_add(9),
            BorrowedValue::Unsigned(1),
        );
        layout.set_css_property(
            child_box,
            keys::INSET_TOP_KIND.saturating_add(10),
            BorrowedValue::Number(30.0),
        );
        layout.set_css_property(child_box, keys::INSET_TOP_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            child_box,
            keys::INSET_TOP_KIND.saturating_add(1),
            BorrowedValue::Number(0.0),
        );
        layout.set_css_property(child_box, keys::WIDTH_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            child_box,
            keys::WIDTH_KIND.saturating_add(1),
            BorrowedValue::Number(30.0),
        );
        layout.set_css_property(child_box, keys::HEIGHT_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            child_box,
            keys::HEIGHT_KIND.saturating_add(1),
            BorrowedValue::Number(40.0),
        );
        layout.mark_children_dirty(BoxId::ROOT);
        layout.mark_children_dirty(owner_box);
        let _ = layout.solve(
            &mut tree,
            &mut transforms,
            &mut texts,
            &mut media,
            &mut videos,
            &mut scripts,
            &input,
        );
        if let Some(m) = transforms.world.get_mut(owner.as_usize()) {
            *m = Mat2D::from_translate(20.0, 20.0);
        }
        if let Some(m) = transforms.world.get_mut(child.as_usize()) {
            *m = Mat2D::from_translate(50.0, 20.0);
        }
        draw_order.mark_dirty(StackingCtxId::ROOT);
        let _ = draw_order.rebuild_dirty(&tree, &transforms, &layout, &flights, &shaders, &filters);
        // Drive owner's press state to pressed (`press_amount > 0`).
        let outcome = input.pointer_down(
            &tree,
            &transforms,
            &layout,
            &texts,
            &semantics,
            &mut scrolls,
            &draw_order,
            &shaders,
            40.0,
            40.0,
        );
        assert_eq!(outcome.pressed_node, Some(owner));
        let _ = layout.advance_press_looks(1.0, &tree, &input, &semantics);
        assert!(
            layout.press_amount(owner_box) > 0.99,
            "owner press animation should reach full pressed scale"
        );

        let rect = backdrop_painted_capture_rect(
            &tree,
            &layout,
            &transforms,
            &shapes,
            &texts,
            &media,
            &videos,
            &shaders,
            &filters,
            &flights,
            owner,
            owner_box,
            Mat2D::default(),
        )
        .expect("pressed button painted capture rect");
        // Owner's press_scale = 0.5 shrinks the owner's own box to [30..50],
        // while the child still renders in unscaled world space at [50..80]!
        assert!(
            rect[2] >= 79.9,
            "pressed button capture rect must keep unscaled descendant right edge >= 80: got {rect:?}"
        );
    }

    #[test]
    fn clip_box_covers_world_rect_rejects_rounded_corner_and_partial_clips() {
        use nux_kernels::css_layout::{CssRole, keys};

        let mut tree = TreeTable::new(1);
        let mut transforms = TransformTable::new();
        let mut layout = LayoutTable::new();
        let mut texts = TextTable::new();
        let mut media = MediaTable::new();
        let mut videos = VideoTable::new();
        let mut scripts = ScriptTable::new();
        let input = InputTable::new();

        let clip_node = tree
            .create_node(
                NodeIdx::ROOT,
                None,
                NodeKind::Box,
                409,
                1,
                StackingCtxId::ROOT,
            )
            .idx;
        let clip_box = layout.alloc_box(clip_node, CssRole::Box);
        tree.set_payload(clip_node, clip_box.0);
        layout.mark_children_dirty(BoxId::ROOT);
        transforms.ensure_and_reset_slot(clip_node);
        if let Some(w) = transforms.width.get_mut(NodeIdx::ROOT.as_usize()) {
            *w = 400.0;
        }
        if let Some(h) = transforms.height.get_mut(NodeIdx::ROOT.as_usize()) {
            *h = 400.0;
        }
        layout.set_css_property(clip_box, keys::WIDTH_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            clip_box,
            keys::WIDTH_KIND.saturating_add(1),
            BorrowedValue::Number(400.0),
        );
        layout.set_css_property(clip_box, keys::HEIGHT_KIND, BorrowedValue::Unsigned(1));
        layout.set_css_property(
            clip_box,
            keys::HEIGHT_KIND.saturating_add(1),
            BorrowedValue::Number(400.0),
        );
        layout.set_css_property(clip_box, keys::OVERFLOW_X, BorrowedValue::Unsigned(2));
        layout.set_css_property(clip_box, keys::OVERFLOW_Y, BorrowedValue::Unsigned(2));
        // Add a 24pt corner radius on top-left (10% of 400 = 40pt).
        layout.set_css_property(
            clip_box,
            keys::RADIUS_TOP_LEFT_PERCENT,
            BorrowedValue::Number(10.0),
        );
        let _ = layout.solve(
            &mut tree,
            &mut transforms,
            &mut texts,
            &mut media,
            &mut videos,
            &mut scripts,
            &input,
        );
        if let Some(m) = transforms.world.get_mut(clip_node.as_usize()) {
            *m = Mat2D::default();
        }

        // ROI intersecting top-left rounded corner [0..40, 0..40]: MUST reject.
        assert!(!clip_box_covers_world_rect(
            &transforms,
            &layout,
            clip_node,
            clip_box,
            [10.0, 10.0, 60.0, 60.0],
            3.0,
            3.0,
        ));
        // ROI strictly inside center [100..200, 100..200] away from all corners: allowed.
        assert!(clip_box_covers_world_rect(
            &transforms,
            &layout,
            clip_node,
            clip_box,
            [100.0, 100.0, 200.0, 200.0],
            3.0,
            3.0,
        ));
        // ROI extending outside clip right edge (x1 = 405 > 400): MUST reject.
        assert!(!clip_box_covers_world_rect(
            &transforms,
            &layout,
            clip_node,
            clip_box,
            [350.0, 100.0, 405.0, 200.0],
            3.0,
            3.0,
        ));
        // Rotated clip box: MUST reject.
        let (s, c) = 0.1f32.sin_cos();
        if let Some(m) = transforms.world.get_mut(clip_node.as_usize()) {
            *m = Mat2D::new(c, s, -s, c, 0.0, 0.0);
        }
        assert!(!clip_box_covers_world_rect(
            &transforms,
            &layout,
            clip_node,
            clip_box,
            [100.0, 100.0, 200.0, 200.0],
            3.0,
            3.0,
        ));
    }

    #[test]
    fn static_clip_border_and_spread_cache_reuses_invalidates_bounds_and_releases_on_drop() {
        use nux_kernels::css_layout::{CssRole, keys};
        use nux_render_api::{
            ColorInt, ImageDecodeError, PersistentFactory, RecordingFactory, RenderBuffer,
            RenderBufferFlags, RenderBufferType, RenderShader,
        };
        use std::any::Any;
        use std::cell::Cell;
        use std::rc::Rc;

        struct TrackedPath {
            inner: Box<dyn RenderPath>,
            live: Rc<Cell<usize>>,
            rewinds: Rc<Cell<usize>>,
        }
        impl Drop for TrackedPath {
            fn drop(&mut self) {
                self.live.set(self.live.get().saturating_sub(1));
            }
        }
        impl RenderPath for TrackedPath {
            fn as_any(&self) -> &dyn Any {
                self.inner.as_any()
            }
            fn as_any_mut(&mut self) -> &mut dyn Any {
                self.inner.as_any_mut()
            }
            fn rewind(&mut self) {
                self.rewinds.set(self.rewinds.get().saturating_add(1));
                self.inner.rewind();
            }
            fn fill_rule(&mut self, value: FillRule) {
                self.inner.fill_rule(value);
            }
            fn add_render_path(&mut self, path: &dyn RenderPath, transform: RenderMat2D) {
                self.inner.add_render_path(path, transform);
            }
            fn add_render_path_self(&mut self, transform: RenderMat2D) {
                self.inner.add_render_path_self(transform);
            }
            fn add_raw_path(&mut self, path: nux_render_api::RawPathRef<'_>) {
                self.inner.add_raw_path(path);
            }
            fn move_to(&mut self, x: f32, y: f32) {
                self.inner.move_to(x, y);
            }
            fn line_to(&mut self, x: f32, y: f32) {
                self.inner.line_to(x, y);
            }
            fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
                self.inner.cubic_to(ox, oy, ix, iy, x, y);
            }
            fn close(&mut self) {
                self.inner.close();
            }
        }

        struct TrackingFactory {
            inner: RecordingFactory,
            frame_id: Rc<Cell<Option<u64>>>,
            made_paths: Rc<Cell<usize>>,
            live_paths: Rc<Cell<usize>>,
            rewinds: Rc<Cell<usize>>,
        }
        impl Factory for TrackingFactory {
            fn render_frame_id(&self) -> Option<u64> {
                self.frame_id.get()
            }
            fn make_render_buffer(
                &mut self,
                kind: RenderBufferType,
                flags: RenderBufferFlags,
                size: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(kind, flags, size)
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
                radius: f32,
                colors: &[ColorInt],
                stops: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner
                    .make_radial_gradient(cx, cy, radius, colors, stops)
            }
            fn make_render_path(
                &mut self,
                path: nux_render_api::RawPath,
                fill: FillRule,
            ) -> Box<dyn RenderPath> {
                self.made_paths.set(self.made_paths.get().saturating_add(1));
                self.live_paths.set(self.live_paths.get().saturating_add(1));
                Box::new(TrackedPath {
                    inner: self.inner.make_render_path(path, fill),
                    live: Rc::clone(&self.live_paths),
                    rewinds: Rc::clone(&self.rewinds),
                })
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.made_paths.set(self.made_paths.get().saturating_add(1));
                self.live_paths.set(self.live_paths.get().saturating_add(1));
                Box::new(TrackedPath {
                    inner: self.inner.make_empty_render_path(),
                    live: Rc::clone(&self.live_paths),
                    rewinds: Rc::clone(&self.rewinds),
                })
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

        let frame_id = Rc::new(Cell::new(Some(1u64)));
        let made_paths = Rc::new(Cell::new(0usize));
        let live_paths = Rc::new(Cell::new(0usize));
        let rewinds = Rc::new(Cell::new(0usize));
        let mut factory = PersistentFactory::new(TrackingFactory {
            inner: RecordingFactory::new(),
            frame_id: Rc::clone(&frame_id),
            made_paths: Rc::clone(&made_paths),
            live_paths: Rc::clone(&live_paths),
            rewinds: Rc::clone(&rewinds),
        });

        {
            let mut tree = TreeTable::new(1);
            let mut transforms = TransformTable::new();
            let mut layout = LayoutTable::new();
            let mut shapes = ShapeTable::new();
            let mut texts = TextTable::new();
            let mut media = MediaTable::new();
            let mut videos = VideoTable::new();
            let mut scripts = ScriptTable::new();
            let mut shaders = ShaderTable::new();
            let mut filters = FilterTable::new();
            let mut models = Model3dTable::new();
            let mut scene3d = Scene3dTable::new();
            let input = InputTable::new();
            let flights = FlightTable::new();
            let mut draw_order = DrawOrder::new();

            if let Some(w) = transforms.width.get_mut(NodeIdx::ROOT.as_usize()) {
                *w = 400.0;
            }
            if let Some(h) = transforms.height.get_mut(NodeIdx::ROOT.as_usize()) {
                *h = 400.0;
            }

            // Create a clipping box with rounded corners, solid border, and spread shadow.
            let card_node = tree
                .create_node(
                    NodeIdx::ROOT,
                    None,
                    NodeKind::Box,
                    409,
                    1,
                    StackingCtxId::ROOT,
                )
                .idx;
            let card_box = layout.alloc_box(card_node, CssRole::Box);
            tree.set_payload(card_node, card_box.0);
            tree.set_flag(card_node, NodeFlags::CLIPS, true);
            tree.set_flag(card_node, NodeFlags::HAS_BOX_PAINT, true);
            layout.mark_children_dirty(BoxId::ROOT);
            transforms.ensure_and_reset_slot(card_node);

            layout.set_css_property(card_box, keys::DISPLAY, BorrowedValue::Unsigned(1));
            layout.set_css_property(card_box, keys::WIDTH_KIND, BorrowedValue::Unsigned(1));
            layout.set_css_property(
                card_box,
                keys::WIDTH_KIND.saturating_add(1),
                BorrowedValue::Number(200.0),
            );
            layout.set_css_property(card_box, keys::HEIGHT_KIND, BorrowedValue::Unsigned(1));
            layout.set_css_property(
                card_box,
                keys::HEIGHT_KIND.saturating_add(1),
                BorrowedValue::Number(120.0),
            );
            layout.set_css_property(card_box, keys::OVERFLOW_X, BorrowedValue::Unsigned(2));
            layout.set_css_property(card_box, keys::OVERFLOW_Y, BorrowedValue::Unsigned(2));
            layout.set_box_corner_radii_px(card_box, [16.0; 4]);
            for side in 0..4u16 {
                layout.set_css_property(
                    card_box,
                    keys::BORDER_TOP.saturating_add(side),
                    BorrowedValue::Number(2.0),
                );
            }

            // Attach a solid box border paint and a spread box-shadow paint.
            let border_pid = shapes.alloc_paint(
                crate::shape::PaintOwner::Box(card_box),
                card_node,
                card_node,
                crate::shape::PaintKind::Fill {
                    fill_rule: FillRule::NonZero,
                },
            );
            if let Some(p) = shapes.paint_mut(border_pid) {
                p.color = 0xff22_3344;
                p.has_box_border = true;
                p.box_border_sides = 15;
                p.box_border_style = 0;
            }
            layout.attach_box_paint(card_box, border_pid);

            let shadow_pid = shapes.alloc_paint(
                crate::shape::PaintOwner::Box(card_box),
                card_node,
                card_node,
                crate::shape::PaintKind::Fill {
                    fill_rule: FillRule::NonZero,
                },
            );
            if let Some(p) = shapes.paint_mut(shadow_pid) {
                p.color = 0x5500_0000;
                p.shadow_spread = 6.0;
            }
            layout.attach_box_paint(card_box, shadow_pid);

            let _ = layout.solve(
                &mut tree,
                &mut transforms,
                &mut texts,
                &mut media,
                &mut videos,
                &mut scripts,
                &input,
            );
            draw_order.mark_all_dirty();
            draw_order.rebuild_dirty(&tree, &transforms, &layout, &flights, &shaders, &filters);

            // 1. Static card drawn across 30 frames: allocates 1 clip + 1 border + 1 spread
            //    (+ 1 box_render_path in LayoutTable if drawn) on frame 1, and ZERO on frames 2..30!
            let mut renderer = factory.borrow().inner.make_renderer();
            for f in 1..=30u64 {
                frame_id.set(Some(f));
                let stats = draw_order.draw(
                    &tree,
                    &transforms,
                    &mut layout,
                    &mut shapes,
                    &mut texts,
                    &media,
                    &videos,
                    &mut scripts,
                    &mut shaders,
                    &mut filters,
                    &mut models,
                    &mut scene3d,
                    &input,
                    &flights,
                    &mut renderer,
                    &mut factory,
                );
                assert_eq!(stats.clips_pushed, 1);
                assert_eq!(stats.boxes_drawn, 1);
                if f == 1 {
                    assert_eq!(
                        draw_order.static_path_cache_len(),
                        3,
                        "expected 3 static cached paths (clip + border + shadow spread)"
                    );
                }
            }
            let after_static = made_paths.get();
            assert_eq!(
                after_static, 4,
                "30 unchanged frames must allocate only frame-1 paths (1 layout box + 1 clip + 1 border + 1 spread), got {after_static}"
            );
            assert_eq!(rewinds.get(), 1, "only LayoutTable's initial box_render_path rewind");

            // 2. Transform change (translate card) hits static clip/border/spread cache with ZERO new allocs!
            if let Some(m) = transforms.world.get_mut(card_node.as_usize()) {
                *m = Mat2D::from_translate(35.0, 48.0);
            }
            frame_id.set(Some(31));
            let _ = draw_order.draw(
                &tree,
                &transforms,
                &mut layout,
                &mut shapes,
                &mut texts,
                &media,
                &videos,
                &mut scripts,
                &mut shaders,
                &mut filters,
                &mut models,
                &mut scene3d,
                &input,
                &flights,
                &mut renderer,
                &mut factory,
            );
            assert_eq!(
                made_paths.get(),
                after_static,
                "transform-only change must reuse cached local clip/border/spread paths"
            );
            let stream_after_xform = factory.borrow().inner.stream();
            assert!(
                stream_after_xform.contains("transform matrix=[1,0,0,1,35,48]"),
                "transform must still be emitted for cached clip:\n{stream_after_xform}"
            );

            // 3. Size + corner-radius change invalidates cleanly and emits updated clip geometry!
            layout.set_css_property(
                card_box,
                keys::WIDTH_KIND.saturating_add(1),
                BorrowedValue::Number(260.0),
            );
            layout.set_box_corner_radii_px(card_box, [24.0, 16.0, 16.0, 16.0]);
            let _ = layout.solve(
                &mut tree,
                &mut transforms,
                &mut texts,
                &mut media,
                &mut videos,
                &mut scripts,
                &input,
            );
            frame_id.set(Some(32));
            let _ = draw_order.draw(
                &tree,
                &transforms,
                &mut layout,
                &mut shapes,
                &mut texts,
                &media,
                &videos,
                &mut scripts,
                &mut shaders,
                &mut filters,
                &mut models,
                &mut scene3d,
                &input,
                &flights,
                &mut renderer,
                &mut factory,
            );
            let after_resize = made_paths.get();
            assert_eq!(
                after_resize,
                after_static + 3,
                "resize + radius change must rebuild clip + border + shadow spread cleanly"
            );
            let stream_after_resize = factory.borrow().inner.stream();
            let last_clip = stream_after_resize
                .lines()
                .rev()
                .find(|l| l.starts_with("clipPath "))
                .expect("updated clipPath");
            // Default CSS box-sizing is content-box: width=260 + border_left=2 -> padding box
            // right edge = 262 (old was 200 + 2 = 202), and top-left corner x = 2 + (24 - 2) = 24.
            assert!(
                last_clip.contains("(262,")
                    && last_clip.contains("(24,2)")
                    && !last_clip.contains("(202,"),
                "resized clip must reflect new 262px inner right edge & 24px TL radius with no stale 202px edge: {last_clip}"
            );

            // Subsequent frames at the new size hit cache again (0 allocs).
            for f in 33..=40u64 {
                frame_id.set(Some(f));
                let _ = draw_order.draw(
                    &tree,
                    &transforms,
                    &mut layout,
                    &mut shapes,
                    &mut texts,
                    &media,
                    &videos,
                    &mut scripts,
                    &mut shaders,
                    &mut filters,
                    &mut models,
                    &mut scene3d,
                    &input,
                    &flights,
                    &mut renderer,
                    &mut factory,
                );
            }
            assert_eq!(made_paths.get(), after_resize);

            // 4. Bounded LRU cap + cross-frame eviction rewind (300 distinct sizes across frames):
            let before_evict_allocs = made_paths.get();
            let before_evict_rewinds = rewinds.get();
            for step in 0..300u32 {
                let w = 100.0 + step as f32;
                frame_id.set(Some(50 + u64::from(step)));
                let _ = draw_order
                    .static_path_cache
                    .get_or_build_origin_rect(&mut factory, w, 80.0);
                assert!(
                    draw_order.static_path_cache_len() <= STATIC_PATH_CACHE_CAPACITY,
                    "cache exceeded capacity {}",
                    STATIC_PATH_CACHE_CAPACITY
                );
            }
            assert_eq!(draw_order.static_path_cache_len(), STATIC_PATH_CACHE_CAPACITY);
            assert!(
                made_paths.get() - before_evict_allocs <= STATIC_PATH_CACHE_CAPACITY,
                "cross-frame eviction must recycle prior-frame paths via rewind instead of allocating all 300"
            );
            assert!(
                rewinds.get() > before_evict_rewinds,
                "expected cross-frame LRU eviction rewinds"
            );

            // 4b. Same-frame overflow MUST NOT rewind an in-flight handle used in the same frame!
            frame_id.set(Some(400));
            let before_same_frame_rewinds = rewinds.get();
            for step in 0..(STATIC_PATH_CACHE_CAPACITY + 24) {
                let w = 500.0 + step as f32;
                let _ = draw_order
                    .static_path_cache
                    .get_or_build_origin_rect(&mut factory, w, 64.0);
            }
            assert_eq!(draw_order.static_path_cache_len(), STATIC_PATH_CACHE_CAPACITY);
            // The first STATIC_PATH_CACHE_CAPACITY misses may recycle prior-frame (< 400) entries,
            // so track rewinds strictly on the overflow 24 items AFTER all 256 slots belong to frame 400.
            let rewinds_after_fill = rewinds.get();
            for step in 0..24u32 {
                let w = 900.0 + step as f32;
                let _ = draw_order
                    .static_path_cache
                    .get_or_build_origin_rect(&mut factory, w, 64.0);
            }
            assert_eq!(
                rewinds.get(),
                rewinds_after_fill,
                "same-frame eviction must never rewind a handle already used in frame 400 (prior rewinds={before_same_frame_rewinds})"
            );

            // 4c. Subrect mesh clip caches across frames (1 alloc for 10 frames).
            let before_subrect = made_paths.get();
            for f in 401..=410u64 {
                frame_id.set(Some(f));
                let _ = draw_order
                    .static_path_cache
                    .get_or_build_subrect_mesh_clip(&mut factory, 128.0, 96.0);
            }
            assert_eq!(
                made_paths.get(),
                before_subrect,
                "subrect mesh clip miss on frame 401 recycles a prior-frame slot and hits on frames 402..410"
            );

            // 5. clear_target_pool releases all cached static clip/border paths cleanly.
            draw_order.clear_target_pool();
            assert_eq!(draw_order.static_path_cache_len(), 0);

            // 5b. Factory resource-domain isolation:
            //     (a) Switching to a second PersistentFactory invalidates the cache
            //         and allocates fresh paths on factory2 instead of reusing factory1 handles.
            frame_id.set(Some(500));
            let _ = draw_order.draw(
                &tree,
                &transforms,
                &mut layout,
                &mut shapes,
                &mut texts,
                &media,
                &videos,
                &mut scripts,
                &mut shaders,
                &mut filters,
                &mut models,
                &mut scene3d,
                &input,
                &flights,
                &mut renderer,
                &mut factory,
            );
            assert_eq!(draw_order.static_path_cache_len(), 3);

            let made_paths_2 = Rc::new(Cell::new(0usize));
            let live_paths_2 = Rc::new(Cell::new(0usize));
            let mut factory2 = PersistentFactory::new(TrackingFactory {
                inner: RecordingFactory::new(),
                frame_id: Rc::new(Cell::new(Some(1u64))),
                made_paths: Rc::clone(&made_paths_2),
                live_paths: Rc::clone(&live_paths_2),
                rewinds: Rc::new(Cell::new(0usize)),
            });
            let mut renderer2 = factory2.borrow().inner.make_renderer();
            let _ = draw_order.draw(
                &tree,
                &transforms,
                &mut layout,
                &mut shapes,
                &mut texts,
                &media,
                &videos,
                &mut scripts,
                &mut shaders,
                &mut filters,
                &mut models,
                &mut scene3d,
                &input,
                &flights,
                &mut renderer2,
                &mut factory2,
            );
            assert_eq!(
                made_paths_2.get(),
                3,
                "switching PersistentFactory must invalidate cached paths and allocate 3 fresh paths in factory2"
            );
            assert_eq!(draw_order.static_path_cache_len(), 3);

            //     (b) Drawing through an ephemeral (non-persistent) factory clears the
            //         static path cache on exit so stale handles cannot cross draw passes.
            let mut ephemeral_factory = RecordingFactory::new();
            let mut ephemeral_renderer = ephemeral_factory.make_renderer();
            let _ = draw_order.draw(
                &tree,
                &transforms,
                &mut layout,
                &mut shapes,
                &mut texts,
                &media,
                &videos,
                &mut scripts,
                &mut shaders,
                &mut filters,
                &mut models,
                &mut scene3d,
                &input,
                &flights,
                &mut ephemeral_renderer,
                &mut ephemeral_factory,
            );
            assert_eq!(
                draw_order.static_path_cache_len(),
                0,
                "ephemeral non-persistent factory draw must clear StaticPathCache on pass exit"
            );
            //     (c) Interleaved `execute_single_op` with an ephemeral factory also clears
            //         StaticPathCache on op exit so no path or writer is retained afterward.
            draw_order.execute_single_op(
                DrawOp::PushClipBox {
                    node: card_node,
                    box_id: card_box,
                },
                &tree,
                &transforms,
                &mut layout,
                &mut shapes,
                &mut texts,
                &media,
                &videos,
                &mut scripts,
                &mut shaders,
                &mut filters,
                &mut models,
                &mut scene3d,
                &input,
                &flights,
                &mut ephemeral_renderer,
                &mut ephemeral_factory,
            );
            assert_eq!(
                draw_order.static_path_cache_len(),
                0,
                "ephemeral execute_single_op must clear StaticPathCache on exit"
            );
            draw_order.execute_single_op(
                DrawOp::PopClip,
                &tree,
                &transforms,
                &mut layout,
                &mut shapes,
                &mut texts,
                &media,
                &videos,
                &mut scripts,
                &mut shaders,
                &mut filters,
                &mut models,
                &mut scene3d,
                &input,
                &flights,
                &mut ephemeral_renderer,
                &mut ephemeral_factory,
            );
            assert_eq!(
                live_paths_2.get(),
                0,
                "switching away from factory2 must release all factory2 cached handles"
            );
        }

        // 6. Teardown: dropping DrawOrder + LayoutTable leaves ZERO retained RenderPath handles!
        assert_eq!(
            live_paths.get(),
            0,
            "all backend RenderPath handles must be released on scene teardown"
        );
    }
}
