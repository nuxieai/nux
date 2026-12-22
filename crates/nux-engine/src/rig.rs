//! Sparse Data-Oriented Design rig & skeletal deformation table (`RigTable`).
//!
//! Zero memory and zero CPU cycles when a scene contains no bones, skins,
//! tendons, or IK/transform constraints (`RigTable::is_empty()` returns in 1
//! branch). When rigged assets are present, solves bone chains, 1- and 2-bone
//! analytical IK constraints, transform constraints, and dense skinning
//! matrices (`bone_world * inv_tendon_bind * skin_bind`) in flat arrays.

use crate::compact_map::CompactU64U32Map;

use nux_kernels::math::{mat2d::Mat2D, vec2d::Vec2D};

use crate::id::{BoneId, ConstraintId, NodeIdx, SkinId, TendonId};
use crate::nxcb::BorrowedValue;
use crate::transform::TransformTable;
use crate::tree::{DirtyBits, NodeFlags, TreeTable};

/// Schema type keys for skeletal rigs and constraints.
pub const TYPE_BONE: u16 = 40;
pub const TYPE_ROOT_BONE: u16 = 41;
pub const TYPE_SKIN: u16 = 43;
pub const TYPE_TENDON: u16 = 44;
pub const TYPE_WEIGHT: u16 = 45;
pub const TYPE_CUBIC_WEIGHT: u16 = 46;
pub const TYPE_IK_CONSTRAINT: u16 = 81;
pub const TYPE_TRANSFORM_CONSTRAINT: u16 = 83;

/// Schema property keys.
pub const PROP_BONE_LENGTH: u16 = 89;
pub const PROP_ROOT_BONE_X: u16 = 90;
pub const PROP_ROOT_BONE_Y: u16 = 91;
pub const PROP_TENDON_BONE_ID: u16 = 95;
pub const PROP_TENDON_XX: u16 = 96;
pub const PROP_TENDON_YX: u16 = 97;
pub const PROP_TENDON_XY: u16 = 98;
pub const PROP_TENDON_YY: u16 = 99;
pub const PROP_TENDON_TX: u16 = 100;
pub const PROP_TENDON_TY: u16 = 101;
pub const PROP_WEIGHT_VALUES: u16 = 102;
pub const PROP_WEIGHT_INDICES: u16 = 103;
pub const PROP_SKIN_XX: u16 = 104;
pub const PROP_SKIN_YX: u16 = 105;
pub const PROP_SKIN_XY: u16 = 106;
pub const PROP_SKIN_YY: u16 = 107;
pub const PROP_SKIN_TX: u16 = 108;
pub const PROP_SKIN_TY: u16 = 109;
pub const PROP_CUBIC_IN_VALUES: u16 = 110;
pub const PROP_CUBIC_IN_INDICES: u16 = 111;
pub const PROP_CUBIC_OUT_VALUES: u16 = 112;
pub const PROP_CUBIC_OUT_INDICES: u16 = 113;
pub const PROP_CONSTRAINT_STRENGTH: u16 = 172;
pub const PROP_TARGETED_TARGET_ID: u16 = 173;
pub const PROP_IK_INVERT_DIRECTION: u16 = 174;
pub const PROP_IK_PARENT_BONE_COUNT: u16 = 175;

#[derive(Clone, Copy, Debug)]
pub struct BoneEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub is_root: bool,
    pub parent_bone: Option<BoneId>,
    pub length: f32,
}

#[derive(Clone, Debug)]
pub struct SkinEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_path: NodeIdx,
    pub bind_matrix: Mat2D,
    pub tendons: Vec<TendonId>,
    /// Precomputed per-frame bone matrices `[identity, tendon0, tendon1, ...]`.
    /// Index 0 is identity (unused sentinel); tendon `k` lives at `k + 1` matching
    /// upstream `Skin::bone_matrices`.
    pub bone_matrices: Vec<Mat2D>,
}

#[derive(Clone, Copy, Debug)]
pub struct TendonEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub skin: SkinId,
    pub bone_node: Option<NodeIdx>,
    pub bind_matrix: Mat2D,
    pub inv_bind_matrix: Mat2D,
    inv_dirty: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct WeightEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub vertex_node: NodeIdx,
    pub values: u32,
    pub indices: u32,
    pub in_values: u32,
    pub in_indices: u32,
    pub out_values: u32,
    pub out_indices: u32,
}

#[derive(Clone, Copy, Debug)]
pub enum ConstraintKind {
    Ik {
        owner_bone: BoneId,
        parent_bone_count: u32,
        invert_direction: bool,
    },
    Transform,
}

#[derive(Clone, Copy, Debug)]
pub struct ConstraintEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_node: NodeIdx,
    pub target_node: Option<NodeIdx>,
    pub strength: f32,
    pub kind: ConstraintKind,
}

/// Statistics returned by [`RigTable::solve`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RigSolveStats {
    pub bones_synced: usize,
    pub constraints_solved: usize,
    pub skins_updated: usize,
}

/// Sparse flat rig table. Empty (0 allocs, 0 work) on non-rigged screens.
pub struct RigTable {
    bones: Vec<BoneEntry>,
    free_bones: Vec<BoneId>,
    node_to_bone: CompactU64U32Map<NodeIdx, BoneId>,

    skins: Vec<SkinEntry>,
    free_skins: Vec<SkinId>,
    path_to_skin: CompactU64U32Map<NodeIdx, SkinId>,

    tendons: Vec<TendonEntry>,
    free_tendons: Vec<TendonId>,

    weights: Vec<WeightEntry>,
    free_weights: Vec<u32>,
    vertex_to_weight: CompactU64U32Map<NodeIdx, u32>,

    constraints: Vec<ConstraintEntry>,
    free_constraints: Vec<ConstraintId>,

    live_count: usize,
}

impl RigTable {
    pub fn new() -> Self {
        Self {
            bones: Vec::new(),
            free_bones: Vec::new(),
            node_to_bone: CompactU64U32Map::new(),
            skins: Vec::new(),
            free_skins: Vec::new(),
            path_to_skin: CompactU64U32Map::new(),
            tendons: Vec::new(),
            free_tendons: Vec::new(),
            weights: Vec::new(),
            free_weights: Vec::new(),
            vertex_to_weight: CompactU64U32Map::new(),
            constraints: Vec::new(),
            free_constraints: Vec::new(),
            live_count: 0,
        }
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.live_count == 0
    }

    #[inline]
    pub fn bone(&self, id: BoneId) -> Option<&BoneEntry> {
        self.bones.get(id.as_usize()).filter(|b| b.alive)
    }

    #[inline]
    pub fn bone_for_node(&self, node: NodeIdx) -> Option<BoneId> {
        self.node_to_bone.get(&node)
    }

    #[inline]
    pub fn skin(&self, id: SkinId) -> Option<&SkinEntry> {
        self.skins.get(id.as_usize()).filter(|s| s.alive)
    }

    #[inline]
    pub fn skin_for_path(&self, path_node: NodeIdx) -> Option<SkinId> {
        self.path_to_skin.get(&path_node)
    }

    #[inline]
    pub fn weight_for_vertex(&self, vertex_node: NodeIdx) -> Option<&WeightEntry> {
        let idx = self.vertex_to_weight.get(&vertex_node)?;
        self.weights.get(idx as usize).filter(|w| w.alive)
    }

    pub fn alloc_bone(
        &mut self,
        node: NodeIdx,
        is_root: bool,
        parent_bone: Option<BoneId>,
    ) -> BoneId {
        let entry = BoneEntry {
            alive: true,
            node,
            is_root,
            parent_bone,
            length: 0.0,
        };
        let id = if let Some(reused) = self.free_bones.pop() {
            if let Some(slot) = self.bones.get_mut(reused.as_usize()) {
                *slot = entry;
            }
            reused
        } else {
            let id = BoneId(self.bones.len() as u32);
            self.bones.push(entry);
            id
        };
        self.node_to_bone.insert(node, id);
        self.live_count = self.live_count.saturating_add(1);
        id
    }

    pub fn retire_bone(&mut self, id: BoneId) {
        if let Some(b) = self.bones.get_mut(id.as_usize())
            && b.alive
        {
            b.alive = false;
            self.node_to_bone.remove(&b.node);
            self.free_bones.push(id);
            self.live_count = self.live_count.saturating_sub(1);
        }
    }

    pub fn alloc_skin(&mut self, node: NodeIdx, owner_path: NodeIdx) -> SkinId {
        let entry = SkinEntry {
            alive: true,
            node,
            owner_path,
            bind_matrix: Mat2D::default(),
            tendons: Vec::new(),
            bone_matrices: vec![Mat2D::default()],
        };
        let id = if let Some(reused) = self.free_skins.pop() {
            if let Some(slot) = self.skins.get_mut(reused.as_usize()) {
                *slot = entry;
            }
            reused
        } else {
            let id = SkinId(self.skins.len() as u32);
            self.skins.push(entry);
            id
        };
        self.path_to_skin.insert(owner_path, id);
        self.live_count = self.live_count.saturating_add(1);
        id
    }

    pub fn retire_skin(&mut self, id: SkinId) {
        if let Some(s) = self.skins.get_mut(id.as_usize())
            && s.alive
        {
            s.alive = false;
            self.path_to_skin.remove(&s.owner_path);
            s.tendons.clear();
            s.bone_matrices.clear();
            self.free_skins.push(id);
            self.live_count = self.live_count.saturating_sub(1);
        }
    }

    pub fn alloc_tendon(&mut self, node: NodeIdx, skin: SkinId) -> TendonId {
        let entry = TendonEntry {
            alive: true,
            node,
            skin,
            bone_node: None,
            bind_matrix: Mat2D::default(),
            inv_bind_matrix: Mat2D::default(),
            inv_dirty: false,
        };
        let id = if let Some(reused) = self.free_tendons.pop() {
            if let Some(slot) = self.tendons.get_mut(reused.as_usize()) {
                *slot = entry;
            }
            reused
        } else {
            let id = TendonId(self.tendons.len() as u32);
            self.tendons.push(entry);
            id
        };
        if let Some(s) = self.skins.get_mut(skin.as_usize())
            && s.alive
        {
            s.tendons.push(id);
        }
        self.live_count = self.live_count.saturating_add(1);
        id
    }

    pub fn retire_tendon(&mut self, id: TendonId) {
        if let Some(t) = self.tendons.get_mut(id.as_usize())
            && t.alive
        {
            t.alive = false;
            let skin = t.skin;
            if let Some(s) = self.skins.get_mut(skin.as_usize()) {
                s.tendons.retain(|&tid| tid != id);
            }
            self.free_tendons.push(id);
            self.live_count = self.live_count.saturating_sub(1);
        }
    }

    pub fn alloc_weight(&mut self, node: NodeIdx, vertex_node: NodeIdx) -> u32 {
        let entry = WeightEntry {
            alive: true,
            node,
            vertex_node,
            values: 255,
            indices: 0,
            in_values: 255,
            in_indices: 0,
            out_values: 255,
            out_indices: 0,
        };
        let id = if let Some(reused) = self.free_weights.pop() {
            if let Some(slot) = self.weights.get_mut(reused as usize) {
                *slot = entry;
            }
            reused
        } else {
            let id = self.weights.len() as u32;
            self.weights.push(entry);
            id
        };
        self.vertex_to_weight.insert(vertex_node, id);
        self.live_count = self.live_count.saturating_add(1);
        id
    }

    pub fn retire_weight(&mut self, id: u32) {
        if let Some(w) = self.weights.get_mut(id as usize)
            && w.alive
        {
            w.alive = false;
            self.vertex_to_weight.remove(&w.vertex_node);
            self.free_weights.push(id);
            self.live_count = self.live_count.saturating_sub(1);
        }
    }

    pub fn alloc_constraint(
        &mut self,
        node: NodeIdx,
        owner_node: NodeIdx,
        kind: ConstraintKind,
    ) -> ConstraintId {
        let entry = ConstraintEntry {
            alive: true,
            node,
            owner_node,
            target_node: None,
            strength: 1.0,
            kind,
        };
        let id = if let Some(reused) = self.free_constraints.pop() {
            if let Some(slot) = self.constraints.get_mut(reused.as_usize()) {
                *slot = entry;
            }
            reused
        } else {
            let id = ConstraintId(self.constraints.len() as u32);
            self.constraints.push(entry);
            id
        };
        self.live_count = self.live_count.saturating_add(1);
        id
    }

    pub fn retire_constraint(&mut self, id: ConstraintId) {
        if let Some(c) = self.constraints.get_mut(id.as_usize())
            && c.alive
        {
            c.alive = false;
            self.free_constraints.push(id);
            self.live_count = self.live_count.saturating_sub(1);
        }
    }

    pub fn set_bone_property(
        &mut self,
        id: BoneId,
        property: u16,
        value: BorrowedValue<'_>,
        transforms: &mut TransformTable,
        tree: &mut TreeTable,
    ) -> bool {
        let Some(b) = self.bones.get_mut(id.as_usize()) else {
            return false;
        };
        if !b.alive {
            return false;
        }
        let node = b.node;
        match (property, value) {
            (PROP_BONE_LENGTH, BorrowedValue::Number(v)) => {
                if b.length.to_bits() != v.to_bits() {
                    b.length = v;
                    tree.mark_dirty(node, DirtyBits::WORLD_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_ROOT_BONE_X, BorrowedValue::Number(v)) => {
                if let Some(slot) = transforms.x.get_mut(node.as_usize())
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    tree.mark_dirty(node, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            (PROP_ROOT_BONE_Y, BorrowedValue::Number(v)) => {
                if let Some(slot) = transforms.y.get_mut(node.as_usize())
                    && slot.to_bits() != v.to_bits()
                {
                    *slot = v;
                    tree.mark_dirty(node, DirtyBits::LOCAL_TRANSFORM);
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    pub fn set_skin_property(
        &mut self,
        id: SkinId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(s) = self.skins.get_mut(id.as_usize()) else {
            return false;
        };
        if !s.alive {
            return false;
        }
        let BorrowedValue::Number(v) = value else {
            return false;
        };
        let slot = match property {
            PROP_SKIN_XX => 0,
            PROP_SKIN_YX => 1,
            PROP_SKIN_XY => 2,
            PROP_SKIN_YY => 3,
            PROP_SKIN_TX => 4,
            PROP_SKIN_TY => 5,
            _ => return false,
        };
        if s.bind_matrix[slot].to_bits() != v.to_bits() {
            s.bind_matrix[slot] = v;
            true
        } else {
            false
        }
    }

    pub fn set_tendon_property(
        &mut self,
        id: TendonId,
        property: u16,
        value: BorrowedValue<'_>,
        resolved_target: Option<NodeIdx>,
    ) -> bool {
        let Some(t) = self.tendons.get_mut(id.as_usize()) else {
            return false;
        };
        if !t.alive {
            return false;
        }
        if property == PROP_TENDON_BONE_ID {
            if t.bone_node != resolved_target {
                t.bone_node = resolved_target;
                return true;
            }
            return false;
        }
        let BorrowedValue::Number(v) = value else {
            return false;
        };
        let slot = match property {
            PROP_TENDON_XX => 0,
            PROP_TENDON_YX => 1,
            PROP_TENDON_XY => 2,
            PROP_TENDON_YY => 3,
            PROP_TENDON_TX => 4,
            PROP_TENDON_TY => 5,
            _ => return false,
        };
        if t.bind_matrix[slot].to_bits() != v.to_bits() {
            t.bind_matrix[slot] = v;
            t.inv_dirty = true;
            true
        } else {
            false
        }
    }

    pub fn set_weight_property(
        &mut self,
        id: u32,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(w) = self.weights.get_mut(id as usize) else {
            return false;
        };
        if !w.alive {
            return false;
        }
        let BorrowedValue::Unsigned(v) = value else {
            return false;
        };
        match property {
            PROP_WEIGHT_VALUES => w.values = v,
            PROP_WEIGHT_INDICES => w.indices = v,
            PROP_CUBIC_IN_VALUES => w.in_values = v,
            PROP_CUBIC_IN_INDICES => w.in_indices = v,
            PROP_CUBIC_OUT_VALUES => w.out_values = v,
            PROP_CUBIC_OUT_INDICES => w.out_indices = v,
            _ => return false,
        }
        true
    }

    pub fn set_constraint_property(
        &mut self,
        id: ConstraintId,
        property: u16,
        value: BorrowedValue<'_>,
        resolved_target: Option<NodeIdx>,
    ) -> bool {
        let Some(c) = self.constraints.get_mut(id.as_usize()) else {
            return false;
        };
        if !c.alive {
            return false;
        }
        match (property, value) {
            (PROP_CONSTRAINT_STRENGTH, BorrowedValue::Number(v)) => {
                c.strength = v.clamp(0.0, 1.0);
                true
            }
            (PROP_TARGETED_TARGET_ID, _) => {
                c.target_node = resolved_target;
                true
            }
            (PROP_IK_INVERT_DIRECTION, BorrowedValue::Bool(b)) => {
                if let ConstraintKind::Ik {
                    invert_direction, ..
                } = &mut c.kind
                {
                    *invert_direction = b;
                    true
                } else {
                    false
                }
            }
            (PROP_IK_PARENT_BONE_COUNT, BorrowedValue::Unsigned(v)) => {
                if let ConstraintKind::Ik {
                    parent_bone_count, ..
                } = &mut c.kind
                {
                    *parent_bone_count = v;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// Synchronize non-root bone tip offsets (`child.x = parent.length`) before
    /// the main [`TransformTable::update_dirty`] pass.
    pub fn sync_bone_offsets(
        &self,
        tree: &mut TreeTable,
        transforms: &mut TransformTable,
    ) -> usize {
        if self.bones.is_empty() {
            return 0;
        }
        let mut synced = 0usize;
        for b in &self.bones {
            if !b.alive || b.is_root {
                continue;
            }
            let Some(pbone_id) = b.parent_bone else {
                continue;
            };
            let Some(pbone) = self.bone(pbone_id) else {
                continue;
            };
            let ni = b.node.as_usize();
            if let Some(x) = transforms.x.get_mut(ni)
                && x.to_bits() != pbone.length.to_bits()
            {
                *x = pbone.length;
                tree.mark_dirty(b.node, DirtyBits::LOCAL_TRANSFORM);
                synced = synced.saturating_add(1);
            }
        }
        synced
    }

    /// Solve IK & transform constraints and compute dense skinning matrices.
    ///
    /// Called right after `TransformTable::update_dirty`; returns immediately
    /// when `self.is_empty()`.
    pub fn solve_constraints_and_skins(
        &mut self,
        tree: &mut TreeTable,
        transforms: &mut TransformTable,
        walk_scratch: &mut Vec<(NodeIdx, bool, bool)>,
    ) -> RigSolveStats {
        if self.is_empty() {
            return RigSolveStats::default();
        }
        let mut stats = RigSolveStats::default();

        // 1. Solve constraints (IK & Transform).
        let mut any_constraint_moved = false;
        for c in &self.constraints {
            if !c.alive || c.strength <= 0.0 {
                continue;
            }
            let Some(target_node) = c.target_node else {
                continue;
            };
            if !tree.is_idx_alive(c.owner_node) || !tree.is_idx_alive(target_node) {
                continue;
            }
            if tree.flags(c.owner_node).intersects(NodeFlags::ASLEEP) {
                continue;
            }
            let target_world = transforms.world(target_node);
            let target_pos = Vec2D::new(target_world[4], target_world[5]);

            match c.kind {
                ConstraintKind::Ik {
                    owner_bone,
                    parent_bone_count,
                    invert_direction,
                } => {
                    if parent_bone_count >= 1
                        && let Some(tip_bone) = self.bone(owner_bone).copied()
                        && let Some(parent_id) = tip_bone.parent_bone
                        && let Some(parent_bone) = self.bone(parent_id).copied()
                    {
                        solve_two_bone_ik(
                            parent_bone,
                            tip_bone,
                            target_pos,
                            invert_direction,
                            c.strength,
                            tree,
                            transforms,
                        );
                        any_constraint_moved = true;
                        stats.constraints_solved = stats.constraints_solved.saturating_add(1);
                    } else if let Some(bone) = self.bone(owner_bone).copied() {
                        solve_single_bone_ik(bone, target_pos, c.strength, tree, transforms);
                        any_constraint_moved = true;
                        stats.constraints_solved = stats.constraints_solved.saturating_add(1);
                    }
                }
                ConstraintKind::Transform => {
                    let cur = transforms.world(c.owner_node);
                    let s = c.strength;
                    let blended = Mat2D::new(
                        lerp(cur[0], target_world[0], s),
                        lerp(cur[1], target_world[1], s),
                        lerp(cur[2], target_world[2], s),
                        lerp(cur[3], target_world[3], s),
                        lerp(cur[4], target_world[4], s),
                        lerp(cur[5], target_world[5], s),
                    );
                    if let Some(slot) = transforms.world.get_mut(c.owner_node.as_usize()) {
                        *slot = blended;
                    }
                    stats.constraints_solved = stats.constraints_solved.saturating_add(1);
                }
            }
        }

        if any_constraint_moved {
            transforms.update_dirty(tree, walk_scratch);
        }

        // 2. Refresh cached inverse bind matrices on any dirty tendons.
        for t in &mut self.tendons {
            if t.alive && t.inv_dirty {
                let mut inv = Mat2D::default();
                if t.bind_matrix.invert(&mut inv) {
                    t.inv_bind_matrix = inv;
                } else {
                    t.inv_bind_matrix = Mat2D::default();
                }
                t.inv_dirty = false;
            }
        }

        // 3. Recompute dense per-skin bone matrices (`bone_world * inv_tendon_bind * skin_bind`).
        for skin in &mut self.skins {
            if !skin.alive {
                continue;
            }
            skin.bone_matrices.clear();
            skin.bone_matrices.push(Mat2D::default());
            for &tid in &skin.tendons {
                let mat = self
                    .tendons
                    .get(tid.as_usize())
                    .filter(|t| t.alive)
                    .and_then(|t| {
                        let bnode = t.bone_node?;
                        let bworld = transforms.world(bnode);
                        Some(bworld * t.inv_bind_matrix * skin.bind_matrix)
                    })
                    .unwrap_or_default();
                skin.bone_matrices.push(mat);
            }
            stats.skins_updated = stats.skins_updated.saturating_add(1);
        }

        stats
    }

    /// Deform a 2D point using up to 4 bone weights packed in `indices` & `values`
    /// (`u8` bytes, weights normalized by `1/255`).
    #[inline]
    pub fn deform_point(&self, skin_id: SkinId, point: Vec2D, indices: u32, values: u32) -> Vec2D {
        let Some(skin) = self.skin(skin_id) else {
            return point;
        };
        deform_point_with_matrices(&skin.bone_matrices, point, indices, values)
    }
}

impl Default for RigTable {
    fn default() -> Self {
        Self::new()
    }
}

/// Pure, auto-vectorizable 4-lane skeletal vertex skinning kernel.
#[inline]
pub fn deform_point_with_matrices(
    bone_matrices: &[Mat2D],
    point: Vec2D,
    indices: u32,
    values: u32,
) -> Vec2D {
    if values == 0 {
        return point;
    }
    let px = point.x;
    let py = point.y;

    // Common rigid single-bone fast path (weight == 255 in lane 0, others 0).
    if values == 255 {
        let idx = (indices & 0xff) as usize;
        let m = bone_matrices.get(idx).copied().unwrap_or_default();
        return Vec2D::new(m[0] * px + m[2] * py + m[4], m[1] * px + m[3] * py + m[5]);
    }

    // Transform `(px, py)` directly per weighted bone (2 dot products instead of
    // blending 6 matrix scalars) and apply the `1/255` normalization once.
    let mut sx = 0.0f32;
    let mut sy = 0.0f32;
    let w0 = values & 0xff;
    if w0 != 0 {
        let m = bone_matrices
            .get((indices & 0xff) as usize)
            .copied()
            .unwrap_or_default();
        let w = w0 as f32;
        sx += (m[0] * px + m[2] * py + m[4]) * w;
        sy += (m[1] * px + m[3] * py + m[5]) * w;
    }
    let w1 = (values >> 8) & 0xff;
    if w1 != 0 {
        let m = bone_matrices
            .get(((indices >> 8) & 0xff) as usize)
            .copied()
            .unwrap_or_default();
        let w = w1 as f32;
        sx += (m[0] * px + m[2] * py + m[4]) * w;
        sy += (m[1] * px + m[3] * py + m[5]) * w;
    }
    let w2 = (values >> 16) & 0xff;
    if w2 != 0 {
        let m = bone_matrices
            .get(((indices >> 16) & 0xff) as usize)
            .copied()
            .unwrap_or_default();
        let w = w2 as f32;
        sx += (m[0] * px + m[2] * py + m[4]) * w;
        sy += (m[1] * px + m[3] * py + m[5]) * w;
    }
    let w3 = values >> 24;
    if w3 != 0 {
        let m = bone_matrices
            .get((indices >> 24) as usize)
            .copied()
            .unwrap_or_default();
        let w = w3 as f32;
        sx += (m[0] * px + m[2] * py + m[4]) * w;
        sy += (m[1] * px + m[3] * py + m[5]) * w;
    }

    const INV_255: f32 = 1.0 / 255.0;
    Vec2D::new(sx * INV_255, sy * INV_255)
}

fn solve_single_bone_ik(
    bone: BoneEntry,
    target_world: Vec2D,
    strength: f32,
    tree: &mut TreeTable,
    transforms: &mut TransformTable,
) {
    let parent_world = {
        let p = tree.parent(bone.node);
        if p.is_some() {
            transforms.world(p)
        } else {
            Mat2D::default()
        }
    };
    let mut inv_parent = Mat2D::default();
    if !parent_world.invert(&mut inv_parent) {
        return;
    }
    let target_local = inv_parent * target_world;
    let bi = bone.node.as_usize();
    let bx = transforms.x.get(bi).copied().unwrap_or(0.0);
    let by = transforms.y.get(bi).copied().unwrap_or(0.0);
    let desired = (target_local.y - by).atan2(target_local.x - bx);
    let current = transforms.rotation.get(bi).copied().unwrap_or(0.0);
    let next = lerp_angle(current, desired, strength);
    if let Some(slot) = transforms.rotation.get_mut(bi) {
        *slot = next;
    }
    tree.mark_dirty(bone.node, DirtyBits::LOCAL_TRANSFORM);
}

fn solve_two_bone_ik(
    upper: BoneEntry,
    lower: BoneEntry,
    target_world: Vec2D,
    invert_direction: bool,
    strength: f32,
    tree: &mut TreeTable,
    transforms: &mut TransformTable,
) {
    let upper_parent_world = {
        let p = tree.parent(upper.node);
        if p.is_some() {
            transforms.world(p)
        } else {
            Mat2D::default()
        }
    };
    let mut inv_parent = Mat2D::default();
    if !upper_parent_world.invert(&mut inv_parent) {
        return;
    }
    let target_local = inv_parent * target_world;
    let ui = upper.node.as_usize();
    let li = lower.node.as_usize();
    let ux = transforms.x.get(ui).copied().unwrap_or(0.0);
    let uy = transforms.y.get(ui).copied().unwrap_or(0.0);

    let dx = target_local.x - ux;
    let dy = target_local.y - uy;
    let dist_sq = dx * dx + dy * dy;
    let dist = dist_sq.sqrt().max(1e-5);
    let l1 = upper.length.max(1e-5);
    let l2 = lower.length.max(1e-5);

    let base_angle = dy.atan2(dx);
    let sign = if invert_direction { -1.0 } else { 1.0 };

    let (desired_upper, desired_lower) = if dist >= l1 + l2 {
        (base_angle, 0.0)
    } else if dist <= (l1 - l2).abs() {
        (base_angle, std::f32::consts::PI * sign)
    } else {
        let cos_a = ((l1 * l1 + dist_sq - l2 * l2) / (2.0 * l1 * dist)).clamp(-1.0, 1.0);
        let cos_b = ((l1 * l1 + l2 * l2 - dist_sq) / (2.0 * l1 * l2)).clamp(-1.0, 1.0);
        let angle_a = cos_a.acos();
        let angle_b = std::f32::consts::PI - cos_b.acos();
        (base_angle - sign * angle_a, sign * angle_b)
    };

    let cur_u = transforms.rotation.get(ui).copied().unwrap_or(0.0);
    let cur_l = transforms.rotation.get(li).copied().unwrap_or(0.0);
    if let Some(slot) = transforms.rotation.get_mut(ui) {
        *slot = lerp_angle(cur_u, desired_upper, strength);
    }
    if let Some(slot) = transforms.rotation.get_mut(li) {
        *slot = lerp_angle(cur_l, desired_lower, strength);
    }
    tree.mark_dirty(upper.node, DirtyBits::LOCAL_TRANSFORM);
    tree.mark_dirty(lower.node, DirtyBits::LOCAL_TRANSFORM);
}

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn lerp_angle(a: f32, b: f32, t: f32) -> f32 {
    let mut diff = (b - a) % std::f32::consts::TAU;
    if diff > std::f32::consts::PI {
        diff -= std::f32::consts::TAU;
    } else if diff < -std::f32::consts::PI {
        diff += std::f32::consts::TAU;
    }
    a + diff * t
}
