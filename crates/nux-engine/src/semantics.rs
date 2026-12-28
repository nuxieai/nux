//! Flat accessibility/semantics pool (`SemanticsTable`, `SemanticData = 668`)
//! and single-pass preorder snapshot builder.

use crate::compact_map::{CompactU64HashMap, CompactU64U32Map};

use nux_kernels::math::{aabb::Aabb, vec2d::Vec2D};

use crate::id::{BoxId, NodeIdx, SemanticId, TextId, TextInputId};
use crate::input::InputTable;
use crate::layout::LayoutTable;
use crate::nxcb::BorrowedValue;
use crate::text::TextTable;
use crate::transform::TransformTable;
use crate::tree::{NodeFlags, NodeKind, TreeTable};

/// Schema type key for `SemanticData`.
pub const TYPE_SEMANTIC_DATA: u16 = 668;

/// Schema property keys for `SemanticData` (668).
pub const PROP_SEMANTIC_ROLE: u16 = 982;
pub const PROP_SEMANTIC_LABEL: u16 = 983;
pub const PROP_SEMANTIC_VALUE: u16 = 984;
pub const PROP_SEMANTIC_HINT: u16 = 985;
pub const PROP_SEMANTIC_HEADING_LEVEL: u16 = 986;
pub const PROP_SEMANTIC_TRAIT_FLAGS: u16 = 987;
pub const PROP_SEMANTIC_STATE_FLAGS: u16 = 988;
pub const PROP_SEMANTIC_IS_EXPANDABLE: u16 = 989;
pub const PROP_SEMANTIC_IS_SELECTABLE: u16 = 990;
pub const PROP_SEMANTIC_IS_CHECKABLE: u16 = 991;
pub const PROP_SEMANTIC_IS_TOGGLEABLE: u16 = 992;
pub const PROP_SEMANTIC_IS_REQUIRABLE: u16 = 993;
pub const PROP_SEMANTIC_IS_ENABLABLE: u16 = 994;
pub const PROP_SEMANTIC_IS_FOCUSABLE: u16 = 995;
pub const PROP_SEMANTIC_IS_EXPANDED: u16 = 996;
pub const PROP_SEMANTIC_IS_SELECTED: u16 = 997;
pub const PROP_SEMANTIC_IS_CHECKED: u16 = 998;
pub const PROP_SEMANTIC_IS_TOGGLED: u16 = 1000;
pub const PROP_SEMANTIC_IS_REQUIRED: u16 = 1001;
pub const PROP_SEMANTIC_IS_DISABLED: u16 = 1002;
pub const PROP_SEMANTIC_IS_FOCUSED: u16 = 1003;
pub const PROP_SEMANTIC_IS_HIDDEN: u16 = 1004;
pub const PROP_SEMANTIC_IS_LIVE_REGION: u16 = 1005;
pub const PROP_SEMANTIC_IS_READ_ONLY: u16 = 1006;
pub const PROP_SEMANTIC_IS_MODAL: u16 = 1007;
pub const PROP_SEMANTIC_IS_OBSCURED: u16 = 1008;
pub const PROP_SEMANTIC_IS_MULTILINE: u16 = 1009;

pub const TRAIT_BIT_FOCUSABLE: u32 = 1 << 6;
pub const STATE_BIT_CHECKED_MASK: u32 = 0b11 << 2;
pub const STATE_BIT_DISABLED: u32 = 1 << 6;
pub const STATE_BIT_FOCUSED: u32 = 1 << 7;
pub const STATE_BIT_HIDDEN: u32 = 1 << 8;
pub const STATE_BIT_OBSCURED: u32 = 1 << 12;

#[inline]
pub const fn is_interactive_role(role: u32) -> bool {
    matches!(role, 1 | 2 | 3 | 4 | 5 | 11 | 12 | 17)
}

pub struct SemanticEntry {
    pub alive: bool,
    pub semantic_id: u32,
    pub node: NodeIdx,
    pub owner_node: NodeIdx,
    pub role: u32,
    pub label: String,
    pub value: String,
    pub hint: String,
    pub heading_level: u32,
    pub trait_flags: u32,
    pub state_flags: u32,
}

/// Immutable snapshot entry emitted for platform accessibility bridges.
#[derive(Clone, Debug, PartialEq)]
pub struct SemanticNodeSnapshot {
    pub semantic_id: u32,
    pub parent_id: u32,
    pub sibling_index: u32,
    pub node: NodeIdx,
    pub role: u32,
    pub label: String,
    pub value: String,
    pub hint: String,
    pub heading_level: u32,
    pub trait_flags: u32,
    pub state_flags: u32,
    pub actions: u32,
    pub bounds: Aabb,
    pub focused: bool,
}

/// Flat pool of `SemanticData` entries attached to scene nodes.
pub struct SemanticsTable {
    entries: Vec<SemanticEntry>,
    free_list: Vec<SemanticId>,
    owner_to_semantic: CompactU64U32Map<NodeIdx, SemanticId>,
    id_to_semantic: CompactU64U32Map<u32, SemanticId>,
    next_semantic_id: u32,
}

impl SemanticsTable {
    pub fn new() -> Self {
        Self {
            entries: Vec::new(),
            free_list: Vec::new(),
            owner_to_semantic: CompactU64U32Map::new(),
            id_to_semantic: CompactU64U32Map::new(),
            next_semantic_id: 1,
        }
    }

    #[inline]
    pub fn entry(&self, id: SemanticId) -> Option<&SemanticEntry> {
        self.entries.get(id.as_usize()).filter(|e| e.alive)
    }

    #[inline]
    pub fn owner_node(&self, id: SemanticId) -> Option<NodeIdx> {
        self.entry(id).map(|e| e.owner_node)
    }

    #[inline]
    pub fn semantic_id_for_owner(&self, owner: NodeIdx) -> Option<u32> {
        let sem_id = self.owner_to_semantic.get(&owner)?;
        self.entry(sem_id).map(|e| e.semantic_id)
    }

    #[inline]
    pub fn entry_by_semantic_id(&self, semantic_id: u32) -> Option<&SemanticEntry> {
        let sem_id = self.id_to_semantic.get(&semantic_id)?;
        self.entry(sem_id)
    }

    /// Whether `start` or any ancestor has a disabled `SemanticData`.
    pub fn nearest_disabled(&self, tree: &TreeTable, mut cursor: NodeIdx) -> bool {
        while cursor.is_some() {
            if let Some(sem_id) = self.owner_to_semantic.get(&cursor)
                && let Some(e) = self.entry(sem_id)
                && (e.state_flags & STATE_BIT_DISABLED) != 0
            {
                return true;
            }
            cursor = tree.parent(cursor);
        }
        false
    }

    #[inline]
    pub fn is_focusable(&self, id: SemanticId) -> bool {
        self.entry(id)
            .is_some_and(|e| (e.trait_flags & TRAIT_BIT_FOCUSABLE) != 0)
    }

    pub fn alloc_semantic(&mut self, node: NodeIdx, owner_node: NodeIdx) -> SemanticId {
        let semantic_id = self.next_semantic_id;
        self.next_semantic_id = self.next_semantic_id.saturating_add(1).max(1);
        let id = if let Some(reused) = self.free_list.pop() {
            if let Some(e) = self.entries.get_mut(reused.as_usize()) {
                *e = SemanticEntry {
                    alive: true,
                    semantic_id,
                    node,
                    owner_node,
                    role: 0,
                    label: String::new(),
                    value: String::new(),
                    hint: String::new(),
                    heading_level: 0,
                    trait_flags: 0,
                    state_flags: 0,
                };
            }
            reused
        } else {
            let id = SemanticId(self.entries.len() as u32);
            self.entries.push(SemanticEntry {
                alive: true,
                semantic_id,
                node,
                owner_node,
                role: 0,
                label: String::new(),
                value: String::new(),
                hint: String::new(),
                heading_level: 0,
                trait_flags: 0,
                state_flags: 0,
            });
            id
        };
        self.owner_to_semantic.insert(owner_node, id);
        self.id_to_semantic.insert(semantic_id, id);
        id
    }

    pub fn retire_semantic(&mut self, id: SemanticId) {
        if let Some(e) = self.entries.get_mut(id.as_usize())
            && e.alive
        {
            e.alive = false;
            self.owner_to_semantic.remove(&e.owner_node);
            self.id_to_semantic.remove(&e.semantic_id);
            e.label.clear();
            e.value.clear();
            e.hint.clear();
            self.free_list.push(id);
        }
    }

    pub fn set_property(
        &mut self,
        id: SemanticId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(e) = self.entries.get_mut(id.as_usize()) else {
            return false;
        };
        if !e.alive {
            return false;
        }
        match (property, value) {
            (PROP_SEMANTIC_ROLE, BorrowedValue::Unsigned(v)) => e.role = v,
            (PROP_SEMANTIC_LABEL, BorrowedValue::Text(s)) => {
                e.label.clear();
                e.label.push_str(s);
            }
            (PROP_SEMANTIC_VALUE, BorrowedValue::Text(s)) => {
                e.value.clear();
                e.value.push_str(s);
            }
            (PROP_SEMANTIC_HINT, BorrowedValue::Text(s)) => {
                e.hint.clear();
                e.hint.push_str(s);
            }
            (PROP_SEMANTIC_HEADING_LEVEL, BorrowedValue::Unsigned(v)) => e.heading_level = v,
            (PROP_SEMANTIC_TRAIT_FLAGS, BorrowedValue::Unsigned(v)) => e.trait_flags = v,
            (PROP_SEMANTIC_STATE_FLAGS, BorrowedValue::Unsigned(v)) => e.state_flags = v,
            (PROP_SEMANTIC_IS_EXPANDABLE..=PROP_SEMANTIC_IS_FOCUSABLE, BorrowedValue::Bool(b)) => {
                let bit = 1u32 << (property - PROP_SEMANTIC_IS_EXPANDABLE);
                set_bit(&mut e.trait_flags, bit, b);
            }
            (PROP_SEMANTIC_IS_CHECKED, BorrowedValue::Unsigned(v)) => {
                e.state_flags = (e.state_flags & !STATE_BIT_CHECKED_MASK) | ((v & 3) << 2);
            }
            (PROP_SEMANTIC_IS_CHECKED, BorrowedValue::Bool(b)) => {
                e.state_flags =
                    (e.state_flags & !STATE_BIT_CHECKED_MASK) | if b { 1 << 2 } else { 0 };
            }
            (PROP_SEMANTIC_IS_EXPANDED..=PROP_SEMANTIC_IS_MULTILINE, BorrowedValue::Bool(b)) => {
                let bit = 1u32 << (property - PROP_SEMANTIC_IS_EXPANDED);
                set_bit(&mut e.state_flags, bit, b);
            }
            _ => return false,
        }
        true
    }

    /// Check whether `bounds` of `node` intersects every clipping ancestor box
    /// (including scroll viewports and `overflow: hidden` / `clip` containers).
    pub fn is_within_ancestor_clips(
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        node: NodeIdx,
        bounds: Aabb,
    ) -> bool {
        if bounds.max_x <= bounds.min_x || bounds.max_y <= bounds.min_y {
            return true;
        }
        let mut cursor = tree.parent(node);
        while cursor.is_some() {
            if tree.kind(cursor).is_layout_box() && cursor != NodeIdx::ROOT {
                let anc_box = BoxId(tree.payload(cursor));
                let (cx, cy) = layout.box_overflow_axes(anc_box);
                let clips = cx || cy || tree.flags(cursor).contains(NodeFlags::CLIPS);
                if clips {
                    let arect = layout.solved_rect(anc_box);
                    let aworld = transforms.world(cursor);
                    let cp0 = aworld * Vec2D::new(0.0, 0.0);
                    let cp1 = aworld * Vec2D::new(arect.width, arect.height);
                    let cmin_x = cp0.x.min(cp1.x);
                    let cmax_x = cp0.x.max(cp1.x);
                    let cmin_y = cp0.y.min(cp1.y);
                    let cmax_y = cp0.y.max(cp1.y);
                    let clip_x = cx || !cy;
                    let clip_y = cy || !cx;
                    if (clip_x && (bounds.max_x <= cmin_x || bounds.min_x >= cmax_x))
                        || (clip_y && (bounds.max_y <= cmin_y || bounds.min_y >= cmax_y))
                    {
                        return false;
                    }
                }
            }
            cursor = tree.parent(cursor);
        }
        true
    }

    /// Build a flat accessibility snapshot in preorder, skipping sleeping,
    /// collapsed, leaving, and semantically hidden subtrees, passing through
    /// `visibility: hidden` nodes so explicitly visible children remain reachable,
    /// inferring `Text` labels and synthesizing interactive node labels from
    /// non-interactive descendants.
    pub fn build_snapshot(
        &self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        input: &InputTable,
        texts: &TextTable,
    ) -> Vec<SemanticNodeSnapshot> {
        let mut nodes = Vec::new();
        let mut roots = Vec::new();
        self.collect_tree(
            tree,
            transforms,
            layout,
            input,
            texts,
            NodeIdx::ROOT,
            None,
            &mut roots,
            &mut nodes,
        );
        let mut derived_labels: CompactU64HashMap<usize, String> = CompactU64HashMap::new();
        let mut excluded: Vec<bool> = vec![false; nodes.len()];
        for &root in &roots {
            Self::derive_visit(root, &nodes, &mut derived_labels, &mut excluded);
        }
        let mut out = Vec::with_capacity(nodes.len());
        let mut root_sibling = 0u32;
        for &root in &roots {
            Self::flatten_tree(
                root,
                &nodes,
                &derived_labels,
                &excluded,
                0,
                &mut root_sibling,
                &mut out,
            );
        }
        out
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_tree(
        &self,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        input: &InputTable,
        texts: &TextTable,
        node: NodeIdx,
        parent_temp: Option<usize>,
        roots: &mut Vec<usize>,
        nodes: &mut Vec<TempSemNode>,
    ) {
        let flags = tree.flags(node);
        if flags.intersects(NodeFlags(
            NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0,
        )) {
            return;
        }
        let mut child_parent = parent_temp;
        if let Some(sem_id) = self.owner_to_semantic.get(&node)
            && let Some(e) = self.entry(sem_id)
        {
            if (e.state_flags & STATE_BIT_HIDDEN) != 0 {
                return;
            }
            let passed_through = !tree.node_is_css_visible(node);
            let mut role = e.role;
            let mut label = e.label.clone();
            if role == 0 && label.is_empty() && tree.kind(node) == NodeKind::Text {
                let text = texts.settled_text(TextId(tree.payload(node)));
                if !text.is_empty() {
                    role = 7;
                    label = text;
                }
            }
            let world = transforms.world(node);
            let rect = if tree.kind(node).is_layout_box() {
                layout.solved_rect(BoxId(tree.payload(node)))
            } else {
                layout.leaf_solved_rect(node)
            };
            let p0 = world * Vec2D::new(0.0, 0.0);
            let p1 = world * Vec2D::new(rect.width, rect.height);
            let bounds = Aabb::new(
                p0.x.min(p1.x),
                p0.y.min(p1.y),
                p0.x.max(p1.x),
                p0.y.max(p1.y),
            );
            let text_input_node = crate::input::find_input_box_text_input(tree, node);
            let focused = input.focused_node() == Some(node)
                || (text_input_node.is_some() && input.focused_node() == text_input_node);
            let mut state_flags = e.state_flags;
            if focused {
                state_flags |= STATE_BIT_FOCUSED;
            }
            let mut value = e.value.clone();
            if let Some(ti_node) = text_input_node
                && let Some(ti) = input.text_input(TextInputId(tree.payload(ti_node)))
            {
                if ti.obscured {
                    state_flags |= STATE_BIT_OBSCURED;
                    value.clear();
                } else if value.is_empty() && !ti.text.is_empty() {
                    value = ti.text.clone();
                }
            }
            let disabled =
                (state_flags & STATE_BIT_DISABLED) != 0 || self.nearest_disabled(tree, node);
            let pressable = tree.flags(node).contains(NodeFlags::PRESSABLE);
            let visible_in_clips =
                Self::is_within_ancestor_clips(tree, transforms, layout, node, bounds);
            let actions = if !disabled && pressable && visible_in_clips {
                1u32
            } else {
                0u32
            };
            let idx = nodes.len();
            nodes.push(TempSemNode {
                semantic_id: e.semantic_id,
                node,
                role,
                label,
                value,
                hint: e.hint.clone(),
                heading_level: e.heading_level,
                trait_flags: e.trait_flags,
                state_flags,
                actions,
                bounds,
                focused,
                passed_through,
                children: Vec::new(),
            });
            if let Some(p) = parent_temp {
                nodes[p].children.push(idx);
            } else {
                roots.push(idx);
            }
            child_parent = Some(idx);
        }
        let mut child = tree.first_child(node);
        while child.is_some() {
            self.collect_tree(
                tree,
                transforms,
                layout,
                input,
                texts,
                child,
                child_parent,
                roots,
                nodes,
            );
            child = tree.next_sibling(child);
        }
    }

    fn normalize_label(input: &str) -> String {
        let mut result = String::with_capacity(input.len());
        let mut last_was_space = true;
        for ch in input.chars() {
            if u32::from(ch) <= u32::from(b' ') {
                if !last_was_space && !result.is_empty() {
                    result.push(' ');
                    last_was_space = true;
                }
            } else {
                result.push(ch);
                last_was_space = false;
            }
        }
        if result.ends_with(' ') {
            result.pop();
        }
        result
    }

    fn collect_labels(
        idx: usize,
        nodes: &[TempSemNode],
        text: &mut String,
        image: &mut String,
        absorbed: &mut Vec<usize>,
    ) {
        let n = &nodes[idx];
        if n.passed_through {
            for &c in &n.children {
                Self::collect_labels(c, nodes, text, image, absorbed);
            }
            return;
        }
        if is_interactive_role(n.role) {
            return;
        }
        absorbed.push(idx);
        if n.role == 7 && !n.label.is_empty() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(&n.label);
        } else if n.role == 8 && image.is_empty() && !n.label.is_empty() {
            image.push_str(&n.label);
        }
        for &c in &n.children {
            Self::collect_labels(c, nodes, text, image, absorbed);
        }
    }

    fn derive_visit(
        idx: usize,
        nodes: &[TempSemNode],
        derived_labels: &mut CompactU64HashMap<usize, String>,
        excluded: &mut [bool],
    ) {
        let n = &nodes[idx];
        if !n.passed_through && is_interactive_role(n.role) && n.label.is_empty() {
            let mut text = String::new();
            let mut image = String::new();
            let mut absorbed = Vec::new();
            for &c in &n.children {
                Self::collect_labels(c, nodes, &mut text, &mut image, &mut absorbed);
            }
            let text = Self::normalize_label(&text);
            let label = if text.is_empty() {
                Self::normalize_label(&image)
            } else {
                text
            };
            if !label.is_empty() {
                derived_labels.insert(idx, label);
                for a in absorbed {
                    excluded[a] = true;
                }
            }
        }
        for &c in &n.children {
            if !excluded[c] {
                Self::derive_visit(c, nodes, derived_labels, excluded);
            }
        }
    }

    fn flatten_tree(
        idx: usize,
        nodes: &[TempSemNode],
        derived_labels: &CompactU64HashMap<usize, String>,
        excluded: &[bool],
        parent_semantic_id: u32,
        sibling_counter: &mut u32,
        out: &mut Vec<SemanticNodeSnapshot>,
    ) {
        let n = &nodes[idx];
        if excluded[idx] || n.passed_through {
            for &c in &n.children {
                Self::flatten_tree(
                    c,
                    nodes,
                    derived_labels,
                    excluded,
                    parent_semantic_id,
                    sibling_counter,
                    out,
                );
            }
            return;
        }
        let sib_idx = *sibling_counter;
        *sibling_counter = sibling_counter.saturating_add(1);
        let label = derived_labels
            .get(&idx)
            .cloned()
            .unwrap_or_else(|| n.label.clone());
        out.push(SemanticNodeSnapshot {
            semantic_id: n.semantic_id,
            parent_id: parent_semantic_id,
            sibling_index: sib_idx,
            node: n.node,
            role: n.role,
            label,
            value: n.value.clone(),
            hint: n.hint.clone(),
            heading_level: n.heading_level,
            trait_flags: n.trait_flags,
            state_flags: n.state_flags,
            actions: n.actions,
            bounds: n.bounds,
            focused: n.focused,
        });
        let mut child_sibling = 0u32;
        for &c in &n.children {
            Self::flatten_tree(
                c,
                nodes,
                derived_labels,
                excluded,
                n.semantic_id,
                &mut child_sibling,
                out,
            );
        }
    }
}

struct TempSemNode {
    semantic_id: u32,
    node: NodeIdx,
    role: u32,
    label: String,
    value: String,
    hint: String,
    heading_level: u32,
    trait_flags: u32,
    state_flags: u32,
    actions: u32,
    bounds: Aabb,
    focused: bool,
    passed_through: bool,
    children: Vec<usize>,
}

impl Default for SemanticsTable {
    fn default() -> Self {
        Self::new()
    }
}

#[inline]
fn set_bit(bits: &mut u32, mask: u32, on: bool) {
    if on {
        *bits |= mask;
    } else {
        *bits &= !mask;
    }
}
