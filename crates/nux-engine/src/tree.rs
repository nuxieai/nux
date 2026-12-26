//! Intrusive SoA scene tree topology (`TreeTable`).
//!
//! Structural edits (`Create`, `Drop`, `Move`, `Sleep`) are O(1) sibling-pointer
//! splices and O(depth) dirty-bit propagation — there is no global preorder
//! rebuild or derived-list pass.

use crate::id::{CommandId, NodeId, NodeIdx, StackingCtxId};

/// Compact node kind classification derived from schema type keys.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum NodeKind {
    Root = 0,
    Box = 1,
    LayoutStyle = 2,
    Node = 3,
    Shape = 4,
    Path = 5,
    Paint = 6,
    Text = 7,
    TextRun = 8,
    TextStyle = 9,
    TextStyleAxis = 10,
    Image = 11,
    ScrollConstraint = 12,
    LayoutParticipant = 13,
    Clip = 14,
    Other = 15,
    CssStyle = 16,
    PaintColor = 17,
    TextStyleFeature = 18,
    DraggableConstraint = 19,
    TextInput = 20,
    SemanticData = 21,
    Bone = 22,
    Skin = 23,
    Tendon = 24,
    Weight = 25,
    Constraint = 26,
    PathVertex = 27,
    Gradient = 28,
    GradientStop = 29,
    Feather = 30,
    TrimPath = 31,
    DashPath = 32,
    Dash = 33,
    BoxBorder = 34,
    BoxShadow = 35,
    BoxGradient = 36,
    TextDecoration = 37,
    PropertyTransition = 38,
    LiveStep = 39,
    LiveStepUnit = 40,
    LiveFlight = 41,
    ScrollPhysics = 42,
    Video = 43,
    ScriptedDrawable = 44,
    ScriptedLayout = 45,
    ScriptedPathEffect = 46,
    ScriptedTransition = 47,
    ScriptedInterpolator = 48,
    ScriptInput = 49,
    TextInputText = 50,
    ComponentOrigin = 51,
    FocusData = 52,
    TextInputCursor = 53,
    TextInputSelection = 54,
    TextCssText = 55,
    TextModifierGroup = 56,
    TextModifierRange = 57,
    ShaderDrawable = 58,
    ShaderEffect = 59,
    ShaderPaint = 60,
    ShaderInput = 61,
    ShaderPass = 62,
    Model3d = 63,
    Scene3d = 64,
    Scene3dEventSlot = 65,
    BoxFilter = 66,
}

impl NodeKind {
    /// Classify a schema type key into a compact [`NodeKind`].
    pub fn from_schema_type_key(type_key: u16) -> Option<Self> {
        match type_key {
            1 => Some(Self::Root),
            2 => Some(Self::Node),
            3 => Some(Self::Shape),
            4 | 7 | 8 | 12 | 15 | 16 | 51 | 52 | 619 | 620 => Some(Self::Path),
            5 | 6 | 14 | 34 | 35 | 36 => Some(Self::PathVertex),
            17 | 22 => Some(Self::Gradient),
            18 => Some(Self::PaintColor),
            19 => Some(Self::GradientStop),
            20 | 21 | 24 => Some(Self::Paint),
            40 | 41 => Some(Self::Bone),
            42 => Some(Self::Clip),
            43 => Some(Self::Skin),
            44 => Some(Self::Tendon),
            45 | 46 => Some(Self::Weight),
            47 => Some(Self::TrimPath),
            81 | 83 => Some(Self::Constraint),
            100 => Some(Self::Image),
            134 => Some(Self::Text),
            135 => Some(Self::TextRun),
            144 => Some(Self::TextStyleAxis),
            158 => Some(Self::TextModifierRange),
            159 => Some(Self::TextModifierGroup),
            164 => Some(Self::TextStyleFeature),
            409 => Some(Self::Box),
            420 => Some(Self::LayoutStyle),
            506 => Some(Self::DashPath),
            507 => Some(Self::Dash),
            520 | 60007 => Some(Self::DraggableConstraint),
            521 => Some(Self::ScrollConstraint),
            524 | 525 => Some(Self::ScrollPhysics),
            533 => Some(Self::Feather),
            569 => Some(Self::TextInput),
            571 => Some(Self::TextInputCursor),
            572 => Some(Self::TextInputText),
            573 => Some(Self::TextStyle),
            574 => Some(Self::TextInputSelection),
            603 => Some(Self::ScriptedDrawable),
            611 | 618 | 621 | 626 | 627 | 631 | 60008 | 60009 | 63102 | 63103 => {
                Some(Self::ScriptInput)
            }
            637 => Some(Self::ScriptedLayout),
            640 => Some(Self::ScriptedPathEffect),
            647 => Some(Self::ScriptedTransition),
            653 => Some(Self::FocusData),
            668 => Some(Self::SemanticData),
            972 => Some(Self::ScriptedInterpolator),
            1039 => Some(Self::ComponentOrigin),
            1066 => Some(Self::LayoutParticipant),
            60001 => Some(Self::Video),
            60002 => Some(Self::TextDecoration),
            60005 => Some(Self::PropertyTransition),
            nux_kernels::css_layout::keys::LAYOUT_CSS_STYLE => Some(Self::CssStyle),
            nux_kernels::css_layout::keys::BOX_BORDER => Some(Self::BoxBorder),
            nux_kernels::css_layout::keys::BOX_GRADIENT => Some(Self::BoxGradient),
            nux_kernels::css_layout::keys::BOX_SHADOW => Some(Self::BoxShadow),
            61005 => Some(Self::TextCssText),
            61006 => Some(Self::BoxFilter),
            62001 => Some(Self::LiveStep),
            62002 => Some(Self::LiveStepUnit),
            62003 => Some(Self::LiveFlight),
            63000 => Some(Self::ShaderDrawable),
            63001 => Some(Self::ShaderEffect),
            63002 => Some(Self::ShaderPaint),
            63003..=63011 => Some(Self::ShaderInput),
            63012 => Some(Self::ShaderPass),
            63014 => Some(Self::Model3d),
            63100 => Some(Self::Scene3d),
            63101 => Some(Self::Scene3dEventSlot),
            _ => crate::schema_table::node_kind(type_key),
        }
    }

    #[inline]
    pub const fn is_layout_box(self) -> bool {
        matches!(self, Self::Root | Self::Box)
    }

    /// Whether this node participates in hierarchical world-transform / opacity
    /// propagation (either holds a spatial transform or can host spatial children).
    #[inline]
    pub const fn participates_in_transform_tree(self) -> bool {
        matches!(
            self,
            Self::Root
                | Self::Box
                | Self::Node
                | Self::Shape
                | Self::Path
                | Self::Text
                | Self::TextInput
                | Self::Image
                | Self::Video
                | Self::Bone
                | Self::ScriptedDrawable
                | Self::ScriptedLayout
                | Self::ScriptedPathEffect
                | Self::ScriptedTransition
                | Self::ScriptedInterpolator
                | Self::ShaderDrawable
                | Self::Model3d
                | Self::Scene3d
                | Self::Other
        )
    }
}

/// Packed per-node behavioral flags (`u32`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct NodeFlags(pub u32);

impl NodeFlags {
    pub const NONE: Self = Self(0);
    pub const ASLEEP: Self = Self(1 << 0);
    pub const COLLAPSED: Self = Self(1 << 1);
    pub const HIDDEN_IN_PLACE: Self = Self(1 << 2);
    pub const LEAVING: Self = Self(1 << 3);
    pub const PRESSABLE: Self = Self(1 << 4);
    pub const CLIPS: Self = Self(1 << 5);
    pub const IS_STACKING_CTX: Self = Self(1 << 6);
    pub const HAS_SCROLL: Self = Self(1 << 7);
    pub const HAS_DRAG: Self = Self(1 << 8);
    pub const HAS_FOCUS: Self = Self(1 << 9);
    pub const HAS_SEMANTICS: Self = Self(1 << 10);
    pub const VISIBILITY_EXPLICIT_VISIBLE: Self = Self(1 << 11);
    pub const CLIPS_OVERFLOW: Self = Self(1 << 12);
    pub const HAS_BOX_PAINT: Self = Self(1 << 13);
    pub const INTERACTIVE_SCRIPT: Self = Self(1 << 14);

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    #[inline]
    pub fn set(&mut self, other: Self, enabled: bool) {
        if enabled {
            self.insert(other);
        } else {
            self.remove(other);
        }
    }
}

/// Packed per-node dirty bits (`u16`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct DirtyBits(pub u16);

impl DirtyBits {
    pub const NONE: Self = Self(0);
    pub const LOCAL_TRANSFORM: Self = Self(1 << 0);
    pub const WORLD_TRANSFORM: Self = Self(1 << 1);
    pub const OPACITY: Self = Self(1 << 2);
    pub const LAYOUT_STYLE: Self = Self(1 << 3);
    pub const LAYOUT_CHILDREN: Self = Self(1 << 4);
    pub const PATH: Self = Self(1 << 5);
    pub const PAINT: Self = Self(1 << 6);
    pub const TEXT_SHAPE: Self = Self(1 << 7);
    pub const STACKING_ORDER: Self = Self(1 << 8);
    pub const SUBTREE_DIRTY: Self = Self(1 << 9);
    pub const LAYOUT_SUBTREE: Self = Self(1 << 10);

    pub const TRANSFORM_MASK: Self = Self(
        Self::LOCAL_TRANSFORM.0 | Self::WORLD_TRANSFORM.0 | Self::OPACITY.0 | Self::SUBTREE_DIRTY.0,
    );

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

/// Disjoint SoA scene topology table indexed by [`NodeIdx`].
pub struct TreeTable {
    pub(crate) alive: Vec<bool>,
    pub(crate) generation: Vec<u32>,
    pub(crate) parent: Vec<NodeIdx>,
    pub(crate) first_child: Vec<NodeIdx>,
    pub(crate) last_child: Vec<NodeIdx>,
    pub(crate) prev_sibling: Vec<NodeIdx>,
    pub(crate) next_sibling: Vec<NodeIdx>,
    pub(crate) kind: Vec<NodeKind>,
    pub(crate) schema_type_key: Vec<u16>,
    pub(crate) command_id: Vec<Option<CommandId>>,
    pub(crate) payload: Vec<u32>,
    pub(crate) flags: Vec<NodeFlags>,
    pub(crate) dirty: Vec<DirtyBits>,
    pub(crate) stacking_ctx: Vec<StackingCtxId>,
    free_list: Vec<NodeIdx>,
    live_count: usize,
}

impl TreeTable {
    /// Create a tree containing only the root artboard at [`NodeIdx::ROOT`].
    pub fn new(root_type_key: u16) -> Self {
        Self {
            alive: vec![true],
            generation: vec![1],
            parent: vec![NodeIdx::NONE],
            first_child: vec![NodeIdx::NONE],
            last_child: vec![NodeIdx::NONE],
            prev_sibling: vec![NodeIdx::NONE],
            next_sibling: vec![NodeIdx::NONE],
            kind: vec![NodeKind::Root],
            schema_type_key: vec![root_type_key],
            command_id: vec![None],
            payload: vec![0],
            flags: vec![NodeFlags::IS_STACKING_CTX],
            dirty: vec![
                DirtyBits::LOCAL_TRANSFORM
                    .union(DirtyBits::WORLD_TRANSFORM)
                    .union(DirtyBits::OPACITY),
            ],
            stacking_ctx: vec![StackingCtxId::ROOT],
            free_list: Vec::new(),
            live_count: 1,
        }
    }

    #[inline]
    pub fn slot_count(&self) -> usize {
        self.alive.len()
    }

    /// Pre-reserve space across all SoA column vectors for `additional` new nodes.
    pub fn reserve(&mut self, additional: usize) {
        let needed = additional.saturating_sub(self.free_list.len());
        if needed == 0 {
            return;
        }
        self.alive.reserve(needed);
        self.generation.reserve(needed);
        self.parent.reserve(needed);
        self.first_child.reserve(needed);
        self.last_child.reserve(needed);
        self.prev_sibling.reserve(needed);
        self.next_sibling.reserve(needed);
        self.kind.reserve(needed);
        self.schema_type_key.reserve(needed);
        self.command_id.reserve(needed);
        self.payload.reserve(needed);
        self.flags.reserve(needed);
        self.dirty.reserve(needed);
        self.stacking_ctx.reserve(needed);
    }

    #[inline]
    pub fn live_count(&self) -> usize {
        self.live_count
    }

    #[inline]
    pub fn root_id(&self) -> NodeId {
        NodeId {
            idx: NodeIdx::ROOT,
            generation: self.generation.first().copied().unwrap_or(1),
        }
    }

    #[inline]
    pub fn is_alive(&self, id: NodeId) -> bool {
        let i = id.idx.as_usize();
        self.alive.get(i).copied().unwrap_or(false)
            && self.generation.get(i).copied() == Some(id.generation)
    }

    #[inline]
    pub fn is_idx_alive(&self, idx: NodeIdx) -> bool {
        idx.is_some() && self.alive.get(idx.as_usize()).copied().unwrap_or(false)
    }

    #[inline]
    pub fn node_id(&self, idx: NodeIdx) -> Option<NodeId> {
        let i = idx.as_usize();
        if self.alive.get(i).copied().unwrap_or(false) {
            Some(NodeId {
                idx,
                generation: self.generation.get(i).copied().unwrap_or(0),
            })
        } else {
            None
        }
    }

    #[inline]
    pub fn parent(&self, idx: NodeIdx) -> NodeIdx {
        self.parent
            .get(idx.as_usize())
            .copied()
            .unwrap_or(NodeIdx::NONE)
    }

    #[inline]
    pub fn first_child(&self, idx: NodeIdx) -> NodeIdx {
        self.first_child
            .get(idx.as_usize())
            .copied()
            .unwrap_or(NodeIdx::NONE)
    }

    #[inline]
    pub fn last_child(&self, idx: NodeIdx) -> NodeIdx {
        self.last_child
            .get(idx.as_usize())
            .copied()
            .unwrap_or(NodeIdx::NONE)
    }

    #[inline]
    pub fn prev_sibling(&self, idx: NodeIdx) -> NodeIdx {
        self.prev_sibling
            .get(idx.as_usize())
            .copied()
            .unwrap_or(NodeIdx::NONE)
    }

    #[inline]
    pub fn next_sibling(&self, idx: NodeIdx) -> NodeIdx {
        self.next_sibling
            .get(idx.as_usize())
            .copied()
            .unwrap_or(NodeIdx::NONE)
    }

    #[inline]
    pub fn kind(&self, idx: NodeIdx) -> NodeKind {
        self.kind
            .get(idx.as_usize())
            .copied()
            .unwrap_or(NodeKind::Other)
    }

    #[inline]
    pub fn schema_type_key(&self, idx: NodeIdx) -> u16 {
        self.schema_type_key
            .get(idx.as_usize())
            .copied()
            .unwrap_or(0)
    }

    #[inline]
    pub fn command_id(&self, idx: NodeIdx) -> Option<CommandId> {
        self.command_id.get(idx.as_usize()).copied().flatten()
    }

    #[inline]
    pub fn payload(&self, idx: NodeIdx) -> u32 {
        self.payload.get(idx.as_usize()).copied().unwrap_or(0)
    }

    #[inline]
    pub fn set_payload(&mut self, idx: NodeIdx, value: u32) {
        if let Some(slot) = self.payload.get_mut(idx.as_usize()) {
            *slot = value;
        }
    }

    #[inline]
    pub fn flags(&self, idx: NodeIdx) -> NodeFlags {
        self.flags
            .get(idx.as_usize())
            .copied()
            .unwrap_or(NodeFlags::NONE)
    }

    #[inline]
    pub fn set_flag(&mut self, idx: NodeIdx, flag: NodeFlags, enabled: bool) {
        if let Some(slot) = self.flags.get_mut(idx.as_usize()) {
            slot.set(flag, enabled);
        }
    }

    #[inline]
    pub fn dirty(&self, idx: NodeIdx) -> DirtyBits {
        self.dirty
            .get(idx.as_usize())
            .copied()
            .unwrap_or(DirtyBits::NONE)
    }

    #[inline]
    pub fn stacking_ctx(&self, idx: NodeIdx) -> StackingCtxId {
        self.stacking_ctx
            .get(idx.as_usize())
            .copied()
            .unwrap_or(StackingCtxId::ROOT)
    }

    /// Iterate direct children of `parent` in sibling order.
    pub fn children(&self, parent: NodeIdx) -> ChildIter<'_> {
        ChildIter {
            tree: self,
            next: self.first_child(parent),
        }
    }

    /// O(depth) check whether `ancestor` is `descendant` or an ancestor of it.
    pub fn is_ancestor_or_self(&self, ancestor: NodeIdx, mut cursor: NodeIdx) -> bool {
        while cursor.is_some() {
            if cursor == ancestor {
                return true;
            }
            cursor = self.parent(cursor);
        }
        false
    }

    /// Mark `bits` on `idx` and bubble `SUBTREE_DIRTY` up to the root in O(depth).
    pub fn mark_dirty(&mut self, idx: NodeIdx, bits: DirtyBits) {
        if let Some(slot) = self.dirty.get_mut(idx.as_usize()) {
            slot.insert(bits);
        }
        let mut cursor = self.parent(idx);
        while cursor.is_some() {
            let Some(slot) = self.dirty.get_mut(cursor.as_usize()) else {
                break;
            };
            if slot.contains(DirtyBits::SUBTREE_DIRTY) {
                break;
            }
            slot.insert(DirtyBits::SUBTREE_DIRTY);
            cursor = self.parent(cursor);
        }
    }

    /// Mark `bits` on `idx` and unconditionally bubble `SUBTREE_DIRTY` all the
    /// way to the root without stopping at an existing `SUBTREE_DIRTY` bit.
    ///
    /// Required when waking an `ASLEEP` or `COLLAPSED` node whose own (or
    /// ancestor's) `SUBTREE_DIRTY` bit may have been stranded from an earlier
    /// frame while skipped by `TransformTable::update_dirty`.
    pub fn mark_dirty_force_bubble(&mut self, idx: NodeIdx, bits: DirtyBits) {
        if let Some(slot) = self.dirty.get_mut(idx.as_usize()) {
            slot.insert(bits);
        }
        let mut cursor = self.parent(idx);
        while cursor.is_some() {
            let Some(slot) = self.dirty.get_mut(cursor.as_usize()) else {
                break;
            };
            slot.insert(DirtyBits::SUBTREE_DIRTY);
            cursor = self.parent(cursor);
        }
    }

    /// Bubble `LAYOUT_SUBTREE` from `idx` up to the root in O(depth) so
    /// `LayoutTable::solve` can prune clean subtrees during rect writeback.
    pub fn mark_layout_subtree_dirty(&mut self, mut cursor: NodeIdx) {
        while cursor.is_some() {
            let Some(slot) = self.dirty.get_mut(cursor.as_usize()) else {
                break;
            };
            if slot.contains(DirtyBits::LAYOUT_SUBTREE) {
                break;
            }
            slot.insert(DirtyBits::LAYOUT_SUBTREE);
            cursor = self.parent(cursor);
        }
    }

    /// Unconditionally bubble `LAYOUT_SUBTREE` from `idx` all the way to the
    /// root without stopping at an existing `LAYOUT_SUBTREE` bit (which may be
    /// stranded on a previously `ASLEEP` or `COLLAPSED` node skipped by
    /// `LayoutTable::write_back_subtree`).
    pub fn mark_layout_subtree_dirty_force_bubble(&mut self, mut cursor: NodeIdx) {
        while cursor.is_some() {
            let Some(slot) = self.dirty.get_mut(cursor.as_usize()) else {
                break;
            };
            slot.insert(DirtyBits::LAYOUT_SUBTREE);
            cursor = self.parent(cursor);
        }
    }

    /// Returns `true` if `idx` or any of its ancestors has at least one bit in `mask` set.
    #[inline]
    pub fn any_in_ancestry_has_flag(&self, idx: NodeIdx, mask: NodeFlags) -> bool {
        let mut cursor = idx;
        while !cursor.is_none() {
            if self.flags(cursor).intersects(mask) {
                return true;
            }
            cursor = self.parent(cursor);
        }
        false
    }

    /// CSS `visibility` inheritance check (`docs/CSS_LAYOUT.md` §4.7): walks
    /// from `idx` up to the root; the nearest explicit `visibility: hidden`
    /// (`HIDDEN_IN_PLACE`) or `visibility: visible` (`VISIBILITY_EXPLICIT_VISIBLE`)
    /// wins, defaulting to visible when neither is set.
    #[inline]
    pub fn node_is_css_visible(&self, idx: NodeIdx) -> bool {
        let mut cursor = idx;
        while cursor.is_some() {
            let flags = self.flags(cursor);
            if flags.contains(NodeFlags::HIDDEN_IN_PLACE) {
                return false;
            }
            if flags.contains(NodeFlags::VISIBILITY_EXPLICIT_VISIBLE) {
                return true;
            }
            cursor = self.parent(cursor);
        }
        true
    }

    /// Returns true if `idx` and every ancestor up to root is live and neither
    /// `ASLEEP` nor `COLLAPSED`.
    #[inline]
    pub fn node_is_awake_in_tree(&self, idx: NodeIdx) -> bool {
        let mut cursor = idx;
        while cursor.is_some() {
            if !self.is_idx_alive(cursor) {
                return false;
            }
            let flags = self.flags(cursor);
            if flags.intersects(NodeFlags::ASLEEP) || flags.intersects(NodeFlags::COLLAPSED) {
                return false;
            }
            cursor = self.parent(cursor);
        }
        true
    }

    /// Toggle the `ASLEEP` flag on `idx` in O(1). Waking marks the subtree dirty
    /// and force-bubbles `SUBTREE_DIRTY` and `LAYOUT_SUBTREE` to the root so
    /// stranded dirty bits from while the node was asleep cannot leave
    /// descendant transforms or layout rects stale.
    pub fn set_sleep(&mut self, idx: NodeIdx, asleep: bool) {
        if let Some(flags) = self.flags.get_mut(idx.as_usize()) {
            let was_asleep = flags.contains(NodeFlags::ASLEEP);
            if was_asleep == asleep {
                return;
            }
            flags.set(NodeFlags::ASLEEP, asleep);
        } else {
            return;
        }
        if !asleep {
            self.mark_dirty_force_bubble(
                idx,
                DirtyBits::LOCAL_TRANSFORM
                    .union(DirtyBits::WORLD_TRANSFORM)
                    .union(DirtyBits::OPACITY),
            );
            self.mark_layout_subtree_dirty_force_bubble(idx);
        }
    }

    /// Toggle the `COLLAPSED` (`display: none`) flag on `idx` in O(1).
    /// Un-collapsing marks the subtree dirty and force-bubbles `SUBTREE_DIRTY`
    /// and `LAYOUT_SUBTREE` to the root so stranded dirty bits from while the
    /// node was collapsed cannot leave descendant transforms or layout rects
    /// stuck at `Mat2D::IDENTITY` / stale sizes.
    pub fn set_collapsed(&mut self, idx: NodeIdx, collapsed: bool) {
        if let Some(flags) = self.flags.get_mut(idx.as_usize()) {
            let was_collapsed = flags.contains(NodeFlags::COLLAPSED);
            if was_collapsed == collapsed {
                return;
            }
            flags.set(NodeFlags::COLLAPSED, collapsed);
        } else {
            return;
        }
        if !collapsed {
            self.mark_dirty_force_bubble(
                idx,
                DirtyBits::LOCAL_TRANSFORM
                    .union(DirtyBits::WORLD_TRANSFORM)
                    .union(DirtyBits::OPACITY),
            );
            self.mark_layout_subtree_dirty_force_bubble(idx);
        }
    }

    /// Allocate a new node and splice it into `parent`'s intrusive child list in O(1).
    ///
    /// When `after` is `None`, follows the command-tree seating rule: a new child
    /// seats first, *after* a leading `LayoutComponentStyle` sibling when one exists
    /// (unless the new node itself is a `LayoutComponentStyle`).
    pub fn create_node(
        &mut self,
        parent: NodeIdx,
        after: Option<NodeIdx>,
        kind: NodeKind,
        schema_type_key: u16,
        command_id: CommandId,
        stacking_ctx: StackingCtxId,
    ) -> NodeId {
        let initial_dirty = if kind.participates_in_transform_tree() {
            DirtyBits::LOCAL_TRANSFORM
                .union(DirtyBits::WORLD_TRANSFORM)
                .union(DirtyBits::OPACITY)
        } else {
            DirtyBits::NONE
        };

        let (idx, generation) = if let Some(reused) = self.free_list.pop() {
            let i = reused.as_usize();
            if let Some(a) = self.alive.get_mut(i) {
                *a = true;
            }
            let gen_val = self.generation.get(i).copied().unwrap_or(1);
            if let Some(p) = self.parent.get_mut(i) {
                *p = NodeIdx::NONE;
            }
            if let Some(fc) = self.first_child.get_mut(i) {
                *fc = NodeIdx::NONE;
            }
            if let Some(lc) = self.last_child.get_mut(i) {
                *lc = NodeIdx::NONE;
            }
            if let Some(ps) = self.prev_sibling.get_mut(i) {
                *ps = NodeIdx::NONE;
            }
            if let Some(ns) = self.next_sibling.get_mut(i) {
                *ns = NodeIdx::NONE;
            }
            if let Some(k) = self.kind.get_mut(i) {
                *k = kind;
            }
            if let Some(tk) = self.schema_type_key.get_mut(i) {
                *tk = schema_type_key;
            }
            if let Some(cid) = self.command_id.get_mut(i) {
                *cid = Some(command_id);
            }
            if let Some(pay) = self.payload.get_mut(i) {
                *pay = 0;
            }
            if let Some(fl) = self.flags.get_mut(i) {
                *fl = NodeFlags::NONE;
            }
            if let Some(d) = self.dirty.get_mut(i) {
                *d = initial_dirty;
            }
            if let Some(sc) = self.stacking_ctx.get_mut(i) {
                *sc = stacking_ctx;
            }
            (reused, gen_val)
        } else {
            let idx = NodeIdx(self.alive.len() as u32);
            self.alive.push(true);
            self.generation.push(1);
            self.parent.push(NodeIdx::NONE);
            self.first_child.push(NodeIdx::NONE);
            self.last_child.push(NodeIdx::NONE);
            self.prev_sibling.push(NodeIdx::NONE);
            self.next_sibling.push(NodeIdx::NONE);
            self.kind.push(kind);
            self.schema_type_key.push(schema_type_key);
            self.command_id.push(Some(command_id));
            self.payload.push(0);
            self.flags.push(NodeFlags::NONE);
            self.dirty.push(initial_dirty);
            self.stacking_ctx.push(stacking_ctx);
            (idx, 1)
        };

        self.live_count = self.live_count.saturating_add(1);
        let effective_after = self.resolve_seat_after(parent, after, kind);
        self.link_child(idx, parent, effective_after);
        if initial_dirty.0 != 0 {
            self.mark_dirty(idx, initial_dirty);
        }
        if parent.is_some() {
            self.mark_dirty(parent, DirtyBits::LAYOUT_CHILDREN);
        }

        NodeId { idx, generation }
    }

    /// Move `node` under `new_parent`, right after `after` (or first after any
    /// leading `LayoutComponentStyle` when `after` is `None`), in O(1).
    ///
    /// Returns `true` if `node`'s parent or sibling position actually changed.
    pub fn move_node(
        &mut self,
        node: NodeIdx,
        new_parent: NodeIdx,
        after: Option<NodeIdx>,
    ) -> bool {
        let old_parent = self.parent(node);
        let node_kind = self.kind(node);
        let effective_after = self.resolve_seat_after(new_parent, after, node_kind);

        // No-op detection: already under `new_parent` right after `effective_after`.
        if old_parent == new_parent {
            let current_prev = self.prev_sibling(node);
            let same_place = match effective_after {
                Some(anchor) => anchor == node || current_prev == anchor,
                None => current_prev.is_none(),
            };
            if same_place {
                return false;
            }
        }

        self.unlink_child(node);
        self.link_child(node, new_parent, effective_after);

        if old_parent.is_some() {
            self.mark_dirty(old_parent, DirtyBits::LAYOUT_CHILDREN);
        }
        if new_parent.is_some() {
            self.mark_dirty(new_parent, DirtyBits::LAYOUT_CHILDREN);
        }
        self.mark_dirty(
            node,
            DirtyBits::WORLD_TRANSFORM
                .union(DirtyBits::OPACITY)
                .union(DirtyBits::LAYOUT_STYLE),
        );
        true
    }

    /// Unlink `root` in O(1) and retire its entire subtree into the free list.
    ///
    /// Appends every retired `(NodeIdx, Option<CommandId>)` (in pre-order) into `retired_out`.
    pub fn drop_subtree(
        &mut self,
        root: NodeIdx,
        retired_out: &mut Vec<(NodeIdx, Option<CommandId>)>,
    ) {
        if !self.is_idx_alive(root) || root == NodeIdx::ROOT {
            return;
        }
        let parent = self.parent(root);
        self.unlink_child(root);
        if parent.is_some() {
            self.mark_dirty(parent, DirtyBits::LAYOUT_CHILDREN);
        }

        let start_len = retired_out.len();
        retired_out.push((root, self.command_id(root)));
        let mut cursor = start_len;
        while cursor < retired_out.len() {
            let Some(&(node, _)) = retired_out.get(cursor) else {
                break;
            };
            let mut child = self.first_child(node);
            while child.is_some() {
                let next = self.next_sibling(child);
                retired_out.push((child, self.command_id(child)));
                child = next;
            }
            cursor = cursor.saturating_add(1);
        }

        for &(node, _) in retired_out.get(start_len..).unwrap_or(&[]) {
            let i = node.as_usize();
            if let Some(a) = self.alive.get_mut(i) {
                *a = false;
            }
            if let Some(g) = self.generation.get_mut(i) {
                *g = g.wrapping_add(1);
                if *g == 0 {
                    *g = 1;
                }
            }
            if let Some(p) = self.parent.get_mut(i) {
                *p = NodeIdx::NONE;
            }
            if let Some(fc) = self.first_child.get_mut(i) {
                *fc = NodeIdx::NONE;
            }
            if let Some(lc) = self.last_child.get_mut(i) {
                *lc = NodeIdx::NONE;
            }
            if let Some(ps) = self.prev_sibling.get_mut(i) {
                *ps = NodeIdx::NONE;
            }
            if let Some(ns) = self.next_sibling.get_mut(i) {
                *ns = NodeIdx::NONE;
            }
            if let Some(cid) = self.command_id.get_mut(i) {
                *cid = None;
            }
            if let Some(d) = self.dirty.get_mut(i) {
                *d = DirtyBits::NONE;
            }
            self.free_list.push(node);
            self.live_count = self.live_count.saturating_sub(1);
        }
    }

    fn resolve_seat_after(
        &self,
        parent: NodeIdx,
        after: Option<NodeIdx>,
        inserting_kind: NodeKind,
    ) -> Option<NodeIdx> {
        if after.is_some() || inserting_kind == NodeKind::LayoutStyle {
            return after;
        }
        let first = self.first_child(parent);
        if first.is_some() && self.kind(first) == NodeKind::LayoutStyle {
            Some(first)
        } else {
            None
        }
    }

    fn link_child(&mut self, node: NodeIdx, parent: NodeIdx, after: Option<NodeIdx>) {
        let ni = node.as_usize();
        let pi = parent.as_usize();
        if let Some(p) = self.parent.get_mut(ni) {
            *p = parent;
        }
        match after {
            None => {
                let old_first = self.first_child(parent);
                if let Some(ps) = self.prev_sibling.get_mut(ni) {
                    *ps = NodeIdx::NONE;
                }
                if let Some(ns) = self.next_sibling.get_mut(ni) {
                    *ns = old_first;
                }
                if old_first.is_some() {
                    if let Some(ps) = self.prev_sibling.get_mut(old_first.as_usize()) {
                        *ps = node;
                    }
                } else if let Some(lc) = self.last_child.get_mut(pi) {
                    *lc = node;
                }
                if let Some(fc) = self.first_child.get_mut(pi) {
                    *fc = node;
                }
            }
            Some(anchor) => {
                let next = self.next_sibling(anchor);
                if let Some(ps) = self.prev_sibling.get_mut(ni) {
                    *ps = anchor;
                }
                if let Some(ns) = self.next_sibling.get_mut(ni) {
                    *ns = next;
                }
                if let Some(ans) = self.next_sibling.get_mut(anchor.as_usize()) {
                    *ans = node;
                }
                if next.is_some() {
                    if let Some(nps) = self.prev_sibling.get_mut(next.as_usize()) {
                        *nps = node;
                    }
                } else if let Some(lc) = self.last_child.get_mut(pi) {
                    *lc = node;
                }
            }
        }
    }

    fn unlink_child(&mut self, node: NodeIdx) {
        let parent = self.parent(node);
        let prev = self.prev_sibling(node);
        let next = self.next_sibling(node);

        if prev.is_some() {
            if let Some(pns) = self.next_sibling.get_mut(prev.as_usize()) {
                *pns = next;
            }
        } else if parent.is_some()
            && let Some(fc) = self.first_child.get_mut(parent.as_usize())
        {
            *fc = next;
        }

        if next.is_some() {
            if let Some(nps) = self.prev_sibling.get_mut(next.as_usize()) {
                *nps = prev;
            }
        } else if parent.is_some()
            && let Some(lc) = self.last_child.get_mut(parent.as_usize())
        {
            *lc = prev;
        }

        let ni = node.as_usize();
        if let Some(p) = self.parent.get_mut(ni) {
            *p = NodeIdx::NONE;
        }
        if let Some(ps) = self.prev_sibling.get_mut(ni) {
            *ps = NodeIdx::NONE;
        }
        if let Some(ns) = self.next_sibling.get_mut(ni) {
            *ns = NodeIdx::NONE;
        }
    }
}

/// Iterator over a parent's direct children via intrusive sibling links.
pub struct ChildIter<'a> {
    tree: &'a TreeTable,
    next: NodeIdx,
}

impl Iterator for ChildIter<'_> {
    type Item = NodeIdx;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        if self.next.is_none() {
            return None;
        }
        let current = self.next;
        self.next = self.tree.next_sibling(current);
        Some(current)
    }
}
