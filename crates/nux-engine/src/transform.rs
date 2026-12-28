//! Single-source-of-truth SoA transform & opacity table (`TransformTable`).
//!
//! Indexed 1-to-1 by [`NodeIdx`]. Dirty-subtree propagation skips sleeping,
//! collapsed, and clean subtrees without allocating or touching untouched nodes.

use crate::compact_map::CompactU64HashMap;

use nux_kernels::math::mat2d::Mat2D;

use crate::id::NodeIdx;
use crate::tree::{DirtyBits, NodeFlags, TreeTable};

/// Contiguous Structure-of-Arrays transform inputs and outputs.
pub struct TransformTable {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub rotation: Vec<f32>,
    pub scale_x: Vec<f32>,
    pub scale_y: Vec<f32>,
    pub origin_x: Vec<f32>,
    pub origin_y: Vec<f32>,
    pub width: Vec<f32>,
    pub height: Vec<f32>,
    pub layout_x: Vec<f32>,
    pub layout_y: Vec<f32>,
    /// Dedicated additive drag offset applied by `DragSource` without
    /// clobbering authored/bound/transitioned `x`/`y` (`translate=`).
    pub drag_x: Vec<f32>,
    pub drag_y: Vec<f32>,
    pub opacity: Vec<f32>,
    pub local: Vec<Mat2D>,
    pub world: Vec<Mat2D>,
    pub render_opacity: Vec<f32>,
    /// Tracks nodes targeted by an authored transform timeline or transition so
    /// their stacking context stays active even at held identity keyframes
    /// (`docs/CSS_LAYOUT.md:401`).
    pub authored_transform: Vec<bool>,
    /// Optional per-parent post-transform applied to direct children (e.g.
    /// Android `EdgeEffect` overscroll stretch, which stretches scrolled content
    /// while leaving the viewport box and its overflow clip unscaled).
    child_transforms: CompactU64HashMap<NodeIdx, Mat2D>,
    /// Sparse route presentation fade multipliers (`< 1.0`) composed
    /// multiplicatively with `opacity[i]` when computing `effective_opacity`
    /// and `render_opacity` (UNIV-8924).
    fade_factors: CompactU64HashMap<NodeIdx, f32>,
}

impl TransformTable {
    /// Create a transform table with slot `0` initialized for the root artboard.
    pub fn new() -> Self {
        let mut table = Self {
            x: Vec::new(),
            y: Vec::new(),
            rotation: Vec::new(),
            scale_x: Vec::new(),
            scale_y: Vec::new(),
            origin_x: Vec::new(),
            origin_y: Vec::new(),
            width: Vec::new(),
            height: Vec::new(),
            layout_x: Vec::new(),
            layout_y: Vec::new(),
            drag_x: Vec::new(),
            drag_y: Vec::new(),
            opacity: Vec::new(),
            local: Vec::new(),
            world: Vec::new(),
            render_opacity: Vec::new(),
            authored_transform: Vec::new(),
            child_transforms: CompactU64HashMap::new(),
            fade_factors: CompactU64HashMap::new(),
        };
        table.ensure_and_reset_slot(NodeIdx::ROOT);
        table
    }

    /// Pre-reserve space across all SoA transform arrays for `additional` slots.
    pub fn reserve(&mut self, additional: usize) {
        self.x.reserve(additional);
        self.y.reserve(additional);
        self.rotation.reserve(additional);
        self.scale_x.reserve(additional);
        self.scale_y.reserve(additional);
        self.origin_x.reserve(additional);
        self.origin_y.reserve(additional);
        self.width.reserve(additional);
        self.height.reserve(additional);
        self.layout_x.reserve(additional);
        self.layout_y.reserve(additional);
        self.drag_x.reserve(additional);
        self.drag_y.reserve(additional);
        self.opacity.reserve(additional);
        self.local.reserve(additional);
        self.world.reserve(additional);
        self.render_opacity.reserve(additional);
        self.authored_transform.reserve(additional);
    }

    /// Ensure slot `idx` exists and reset it to identity defaults.
    #[inline]
    pub fn ensure_and_reset_slot(&mut self, idx: NodeIdx) {
        let i = idx.as_usize();
        if !self.child_transforms.is_empty() {
            self.child_transforms.remove(&idx);
        }
        let len = self.x.len();
        if i == len {
            self.x.push(0.0);
            self.y.push(0.0);
            self.rotation.push(0.0);
            self.scale_x.push(1.0);
            self.scale_y.push(1.0);
            self.origin_x.push(0.0);
            self.origin_y.push(0.0);
            self.width.push(0.0);
            self.height.push(0.0);
            self.layout_x.push(0.0);
            self.layout_y.push(0.0);
            self.drag_x.push(0.0);
            self.drag_y.push(0.0);
            self.opacity.push(1.0);
            self.local.push(Mat2D::default());
            self.world.push(Mat2D::default());
            self.render_opacity.push(1.0);
            self.authored_transform.push(false);
        } else if i > len {
            let new_len = i.saturating_add(1);
            self.x.resize(new_len, 0.0);
            self.y.resize(new_len, 0.0);
            self.rotation.resize(new_len, 0.0);
            self.scale_x.resize(new_len, 1.0);
            self.scale_y.resize(new_len, 1.0);
            self.origin_x.resize(new_len, 0.0);
            self.origin_y.resize(new_len, 0.0);
            self.width.resize(new_len, 0.0);
            self.height.resize(new_len, 0.0);
            self.layout_x.resize(new_len, 0.0);
            self.layout_y.resize(new_len, 0.0);
            self.drag_x.resize(new_len, 0.0);
            self.drag_y.resize(new_len, 0.0);
            self.opacity.resize(new_len, 1.0);
            self.local.resize(new_len, Mat2D::default());
            self.world.resize(new_len, Mat2D::default());
            self.render_opacity.resize(new_len, 1.0);
            self.authored_transform.resize(new_len, false);
        } else {
            if let Some(v) = self.x.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.y.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.rotation.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.scale_x.get_mut(i) {
                *v = 1.0;
            }
            if let Some(v) = self.scale_y.get_mut(i) {
                *v = 1.0;
            }
            if let Some(v) = self.origin_x.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.origin_y.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.width.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.height.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.layout_x.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.layout_y.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.drag_x.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.drag_y.get_mut(i) {
                *v = 0.0;
            }
            if let Some(v) = self.opacity.get_mut(i) {
                *v = 1.0;
            }
            if let Some(v) = self.local.get_mut(i) {
                *v = Mat2D::default();
            }
            if let Some(v) = self.world.get_mut(i) {
                *v = Mat2D::default();
            }
            if let Some(v) = self.render_opacity.get_mut(i) {
                *v = 1.0;
            }
            if let Some(v) = self.authored_transform.get_mut(i) {
                *v = false;
            }
            self.fade_factors.remove(&idx);
        }
    }

    #[inline]
    pub fn world(&self, idx: NodeIdx) -> Mat2D {
        self.world
            .get(idx.as_usize())
            .copied()
            .unwrap_or(Mat2D::default())
    }

    #[inline]
    pub fn local(&self, idx: NodeIdx) -> Mat2D {
        self.local
            .get(idx.as_usize())
            .copied()
            .unwrap_or(Mat2D::default())
    }

    #[inline]
    pub fn render_opacity(&self, idx: NodeIdx) -> f32 {
        self.render_opacity
            .get(idx.as_usize())
            .copied()
            .unwrap_or(1.0)
    }

    #[inline]
    pub fn fade_factor(&self, idx: NodeIdx) -> f32 {
        self.fade_factors.get(&idx).copied().unwrap_or(1.0)
    }

    #[inline]
    pub fn effective_opacity(&self, idx: NodeIdx) -> f32 {
        let own = self.opacity.get(idx.as_usize()).copied().unwrap_or(1.0);
        let factor = self.fade_factor(idx);
        if factor.to_bits() == 1.0_f32.to_bits() {
            own
        } else {
            (own * factor).clamp(0.0, 1.0)
        }
    }

    /// Set or clear a route presentation fade factor (`1.0` removes the entry).
    /// Returns `true` if the stored factor changed.
    pub fn set_fade_factor(&mut self, idx: NodeIdx, factor: f32) -> bool {
        let clamped = if factor.is_finite() {
            factor.clamp(0.0, 1.0)
        } else {
            1.0
        };
        if clamped >= 1.0 {
            self.fade_factors.remove(&idx).is_some()
        } else {
            let prev = self.fade_factors.insert(idx, clamped);
            prev.is_none_or(|p| p.to_bits() != clamped.to_bits())
        }
    }

    /// Set or clear an optional post-transform applied to direct children of `parent`.
    /// Returns `true` if the stored transform changed.
    pub fn set_child_transform(&mut self, parent: NodeIdx, mat: Option<Mat2D>) -> bool {
        match mat {
            Some(m) => {
                if let Some(prev) = self.child_transforms.get(&parent)
                    && prev
                        .values()
                        .iter()
                        .zip(m.values().iter())
                        .all(|(a, b)| a.to_bits() == b.to_bits())
                {
                    return false;
                }
                self.child_transforms.insert(parent, m);
                true
            }
            None => self.child_transforms.remove(&parent).is_some(),
        }
    }

    /// Read the optional child post-transform applied to direct children of `parent`.
    #[inline]
    pub fn child_transform(&self, parent: NodeIdx) -> Option<Mat2D> {
        self.child_transforms.get(&parent).copied()
    }

    /// Marks `idx` as carrying an authored transform timeline/transition target,
    /// returning `true` if this is the first time it was marked.
    #[inline]
    pub fn mark_authored_transform(&mut self, idx: NodeIdx) -> bool {
        if let Some(slot) = self.authored_transform.get_mut(idx.as_usize())
            && !*slot
        {
            *slot = true;
            return true;
        }
        false
    }

    /// Set the additive drag offset `(dx, dy)` for `idx` without touching
    /// authored `x`/`y`. Returns `true` when either component changed.
    #[inline]
    pub fn set_drag_offset(&mut self, idx: NodeIdx, dx: f32, dy: f32) -> bool {
        let i = idx.as_usize();
        let dx = if dx.is_finite() { dx } else { 0.0 };
        let dy = if dy.is_finite() { dy } else { 0.0 };
        let mut changed = false;
        if let Some(slot) = self.drag_x.get_mut(i)
            && slot.to_bits() != dx.to_bits()
        {
            *slot = dx;
            changed = true;
        }
        if let Some(slot) = self.drag_y.get_mut(i)
            && slot.to_bits() != dy.to_bits()
        {
            *slot = dy;
            changed = true;
        }
        changed
    }

    /// Read the additive drag offset `(drag_x, drag_y)` for `idx`.
    #[inline]
    pub fn drag_offset(&self, idx: NodeIdx) -> (f32, f32) {
        let i = idx.as_usize();
        (
            self.drag_x.get(i).copied().unwrap_or(0.0),
            self.drag_y.get(i).copied().unwrap_or(0.0),
        )
    }

    /// Returns `true` when `idx` carries a non-identity authored or drag transform
    /// (`translate`, `rotate`, or `scale`) distinct from layout placement.
    #[inline]
    pub fn has_non_identity_transform(&self, idx: NodeIdx) -> bool {
        let i = idx.as_usize();
        let x = self.x.get(i).copied().unwrap_or(0.0) + self.drag_x.get(i).copied().unwrap_or(0.0);
        let y = self.y.get(i).copied().unwrap_or(0.0) + self.drag_y.get(i).copied().unwrap_or(0.0);
        let r = self.rotation.get(i).copied().unwrap_or(0.0);
        let sx = self.scale_x.get(i).copied().unwrap_or(1.0);
        let sy = self.scale_y.get(i).copied().unwrap_or(1.0);
        x != 0.0 || y != 0.0 || r != 0.0 || sx != 1.0 || sy != 1.0
    }

    /// Returns `true` when `idx` requires a transform stacking context: either
    /// its current transform is non-identity or it is targeted by an authored
    /// transform timeline/transition (`docs/CSS_LAYOUT.md:401`).
    #[inline]
    pub fn has_transform_stacking_ctx(&self, idx: NodeIdx) -> bool {
        self.authored_transform
            .get(idx.as_usize())
            .copied()
            .unwrap_or(false)
            || self.has_non_identity_transform(idx)
    }

    /// Update only dirty, awake, non-collapsed subtrees using `stack` as scratch
    /// memory (zero per-frame heap allocation).
    ///
    /// Returns the number of nodes whose local, world, or opacity values were
    /// recomputed during this pass.
    pub fn update_dirty(
        &mut self,
        tree: &mut TreeTable,
        stack: &mut Vec<(NodeIdx, bool, bool)>,
    ) -> usize {
        stack.clear();
        let root_dirty = tree.dirty(NodeIdx::ROOT);
        let root_flags = tree.flags(NodeIdx::ROOT);
        if root_flags.intersects(NodeFlags::ASLEEP)
            || root_flags.intersects(NodeFlags::COLLAPSED)
            || !root_dirty.intersects(DirtyBits::TRANSFORM_MASK)
        {
            return 0;
        }

        stack.push((NodeIdx::ROOT, false, false));
        let mut updated = 0usize;

        while let Some((idx, parent_world_dirty, parent_opacity_dirty)) = stack.pop() {
            let flags = tree.flags(idx);
            if flags.intersects(NodeFlags::ASLEEP)
                || flags.intersects(NodeFlags::COLLAPSED)
                || !tree.kind(idx).participates_in_transform_tree()
            {
                continue;
            }

            let dirty = tree.dirty(idx);
            let local_dirty = dirty.contains(DirtyBits::LOCAL_TRANSFORM);
            let world_dirty =
                parent_world_dirty || local_dirty || dirty.contains(DirtyBits::WORLD_TRANSFORM);
            let opacity_dirty = parent_opacity_dirty || dirty.contains(DirtyBits::OPACITY);
            let subtree_dirty = dirty.contains(DirtyBits::SUBTREE_DIRTY);

            if !world_dirty && !opacity_dirty && !subtree_dirty {
                continue;
            }

            let i = idx.as_usize();
            if i >= self.x.len() {
                continue;
            }
            if local_dirty {
                let x = self.x.get(i).copied().unwrap_or(0.0) + self.drag_x.get(i).copied().unwrap_or(0.0);
                let y = self.y.get(i).copied().unwrap_or(0.0) + self.drag_y.get(i).copied().unwrap_or(0.0);
                let rotation = self.rotation[i];
                let scale_x = self.scale_x[i];
                let scale_y = self.scale_y[i];
                let origin_x = self.origin_x[i];
                let origin_y = self.origin_y[i];
                let px = origin_x * self.width[i];
                let py = origin_y * self.height[i];

                // Matches LayoutComponent::build_own_transform_sized bit-for-bit:
                // T(x, y) * T(px, py) * R(rotation) * S(scale_x, scale_y) * T(-px, -py),
                // using a direct 2-FMA pivot offset instead of two full matrix multiplies.
                let local = if (px != 0.0 || py != 0.0)
                    && (rotation != 0.0 || scale_x != 1.0 || scale_y != 1.0)
                {
                    let (a, b, c, d) = if rotation == 0.0 {
                        (scale_x, 0.0, 0.0, scale_y)
                    } else {
                        let (s, cs) = rotation.sin_cos();
                        (cs * scale_x, s * scale_x, -s * scale_y, cs * scale_y)
                    };
                    let tx = (px + x) - (a * px + c * py);
                    let ty = (py + y) - (b * px + d * py);
                    Mat2D::new(a, b, c, d, tx, ty)
                } else if rotation == 0.0 {
                    Mat2D::new(scale_x, 0.0, 0.0, scale_y, x, y)
                } else {
                    let (s, cs) = rotation.sin_cos();
                    Mat2D::new(cs * scale_x, s * scale_x, -s * scale_y, cs * scale_y, x, y)
                };
                self.local[i] = local;
            }

            if world_dirty {
                let mut placed = self.local[i];
                placed[4] += self.layout_x[i];
                placed[5] += self.layout_y[i];
                let parent = tree.parent(idx);
                let world = if parent.is_some() {
                    let pi = parent.as_usize();
                    let mut pw = if pi < self.world.len() {
                        self.world[pi]
                    } else {
                        Mat2D::default()
                    };
                    if !self.child_transforms.is_empty()
                        && let Some(&ct) = self.child_transforms.get(&parent)
                    {
                        pw = pw * ct;
                    }
                    // Pure-translation parent fast path (95%+ of CSS layout boxes):
                    // avoids 8 multiplies + 4 adds per node.
                    if pw[0] == 1.0 && pw[1] == 0.0 && pw[2] == 0.0 && pw[3] == 1.0 {
                        placed[4] += pw[4];
                        placed[5] += pw[5];
                        placed
                    } else {
                        pw * placed
                    }
                } else {
                    placed
                };
                self.world[i] = world;
            }

            if opacity_dirty {
                let own_opacity = self.effective_opacity(idx);
                let parent = tree.parent(idx);
                let render_opacity = if parent.is_some() {
                    let pi = parent.as_usize();
                    let po = if pi < self.render_opacity.len() {
                        self.render_opacity[pi]
                    } else {
                        1.0
                    };
                    po * own_opacity
                } else {
                    own_opacity
                };
                self.render_opacity[i] = render_opacity;
            }

            if world_dirty || opacity_dirty {
                updated = updated.saturating_add(1);
            }

            if let Some(slot) = tree.dirty.get_mut(i) {
                slot.remove(DirtyBits::TRANSFORM_MASK);
            }

            if world_dirty || opacity_dirty || subtree_dirty {
                // Push spatial children in reverse sibling order so the stack
                // visits them in forward sibling order.
                let mut child = tree.last_child(idx);
                while child.is_some() {
                    let prev = tree.prev_sibling(child);
                    if tree.kind(child).participates_in_transform_tree()
                        && (world_dirty
                            || opacity_dirty
                            || tree.dirty(child).intersects(DirtyBits::TRANSFORM_MASK))
                    {
                        stack.push((child, world_dirty, opacity_dirty));
                    }
                    child = prev;
                }
            }
        }

        updated
    }

    /// Override `root`'s world transform (used by post-layout top-layer overlays)
    /// and propagate the updated world matrix to all awake, non-collapsed
    /// descendants in `root`'s subtree.
    pub fn override_world_and_propagate(
        &mut self,
        tree: &TreeTable,
        root: NodeIdx,
        world: Mat2D,
        stack: &mut Vec<NodeIdx>,
    ) {
        let ri = root.as_usize();
        if ri >= self.world.len() {
            return;
        }
        self.world[ri] = world;
        stack.clear();
        let mut child = tree.last_child(root);
        while child.is_some() {
            let prev = tree.prev_sibling(child);
            if tree.kind(child).participates_in_transform_tree() {
                stack.push(child);
            }
            child = prev;
        }
        while let Some(idx) = stack.pop() {
            let flags = tree.flags(idx);
            if flags.intersects(NodeFlags::ASLEEP)
                || flags.intersects(NodeFlags::COLLAPSED)
                || !tree.kind(idx).participates_in_transform_tree()
            {
                continue;
            }
            let i = idx.as_usize();
            if i >= self.world.len() {
                continue;
            }
            let mut placed = self.local[i];
            placed[4] += self.layout_x[i];
            placed[5] += self.layout_y[i];
            let parent = tree.parent(idx);
            let next_world = if parent.is_some() {
                let pi = parent.as_usize();
                let mut pw = if pi < self.world.len() {
                    self.world[pi]
                } else {
                    Mat2D::default()
                };
                if !self.child_transforms.is_empty()
                    && let Some(&ct) = self.child_transforms.get(&parent)
                {
                    pw = pw * ct;
                }
                if pw[0] == 1.0 && pw[1] == 0.0 && pw[2] == 0.0 && pw[3] == 1.0 {
                    placed[4] += pw[4];
                    placed[5] += pw[5];
                    placed
                } else {
                    pw * placed
                }
            } else {
                placed
            };
            self.world[i] = next_world;
            let mut c = tree.last_child(idx);
            while c.is_some() {
                let prev = tree.prev_sibling(c);
                if tree.kind(c).participates_in_transform_tree() {
                    stack.push(c);
                }
                c = prev;
            }
        }
    }
}

impl Default for TransformTable {
    fn default() -> Self {
        Self::new()
    }
}
