//! Flat pools for scroll containers (`ScrollConstraint`) and drag sources
//! (`DraggableConstraint`), including inertia physics, child scroll-offset
//! propagation, and direct `AnimationFollow` source sampling.

use std::collections::HashMap;

use crate::id::{BoxId, DragId, NodeIdx, ObjectRef, ScrollId};
use crate::layout::LayoutTable;
use crate::nxcb::BorrowedValue;
use crate::transform::TransformTable;
use crate::tree::{DirtyBits, NodeFlags, NodeKind, TreeTable};

/// Schema type keys.
pub const TYPE_DRAGGABLE_CONSTRAINT: u16 = 520;
pub const TYPE_SCROLL_CONSTRAINT: u16 = 521;
pub const TYPE_CLAMPED_SCROLL_PHYSICS: u16 = 524;
pub const TYPE_ELASTIC_SCROLL_PHYSICS: u16 = 525;
pub const TYPE_DRAG_SOURCE: u16 = 60007;

/// `DraggableConstraint` (520) / `ScrollConstraint` (521) property keys.
pub const PROP_DRAG_DIRECTION: u16 = 722;
pub const PROP_SCROLL_SNAP: u16 = 724;
pub const PROP_SCROLL_PHYSICS_ID: u16 = 726;
pub const PROP_SCROLL_PHYSICS_TYPE: u16 = 727;
pub const PROP_ELASTIC_FRICTION: u16 = 728;
pub const PROP_ELASTIC_SPEED_MULT: u16 = 729;
pub const PROP_ELASTIC_FACTOR: u16 = 730;
pub const PROP_SCROLL_OFFSET_X: u16 = 759;
pub const PROP_SCROLL_OFFSET_Y: u16 = 760;
pub const PROP_SCROLL_PERCENT_X: u16 = 761;
pub const PROP_SCROLL_PERCENT_Y: u16 = 762;
pub const PROP_SCROLL_INTERACTIVE: u16 = 891;
pub const PROP_SCROLL_THRESHOLD: u16 = 894;
pub const PROP_SCROLL_VELOCITY_X: u16 = 1023;
pub const PROP_SCROLL_VELOCITY_Y: u16 = 1024;
pub const PROP_SCROLL_DRAG_MULTIPLIER: u16 = 1029;
pub const PROP_SCROLL_WHEEL_INTERACTIVE: u16 = 467;

/// `DragSource` (60007) property keys.
pub const PROP_DRAG_SOURCE_AXIS: u16 = 60044;
pub const PROP_DRAG_SOURCE_ARMED_POS: u16 = 60045;
pub const PROP_DRAG_SOURCE_ARMED_NEG: u16 = 60046;
pub const PROP_DRAG_SOURCE_TRAVEL: u16 = 60047;

/// Distance in points at which `DragSource` resistance begins and lift commits a swipe.
pub const SWIPE_THRESHOLD_POINTS: f32 = 64.0;
/// Fraction of finger movement applied past `SWIPE_THRESHOLD_POINTS`.
pub const SWIPE_PAST_RESISTANCE: f32 = 0.2;

/// Exponential velocity decay rate per second for inertial scrolling.
const SCROLL_FRICTION: f32 = 6.0;
const SCROLL_STOP_VELOCITY: f32 = 4.0;
const ELASTIC_BOUNCE_RATE: f32 = 14.0;
const SNAP_PULL_RATE: f32 = 12.0;
const SETTLE_EPSILON: f32 = 0.1;
/// Duration of an animated focus-reveal scroll when `reduce_motion` is false.
const REVEAL_DURATION: f32 = 0.25;

/// Multi-frame animated scroll reveal state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RevealAnim {
    pub start_x: f32,
    pub start_y: f32,
    pub target_x: f32,
    pub target_y: f32,
    pub elapsed: f32,
    pub duration: f32,
}

/// Scroll physics mode attached to a `ScrollConstraint`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScrollPhysicsKind {
    Clamped,
    Elastic {
        friction: f32,
        speed_multiplier: f32,
        elastic_factor: f32,
    },
}

impl Default for ScrollPhysicsKind {
    fn default() -> Self {
        Self::Clamped
    }
}

/// Direction a committed `DragSource` swipe ended in (matches `nuxie_runtime::drag_source::SwipeDirection`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum SwipeDirection {
    Right = 0,
    Left = 1,
    Down = 2,
    Up = 3,
}

/// One swipe committed when the pointer lifted at or past 64pt in an armed direction.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SwipeReport {
    pub node: NodeIdx,
    /// Object identity captured when the swipe committed, before any same-step
    /// driver rounds can drop `node`.
    pub object: Option<ObjectRef>,
    pub direction: SwipeDirection,
    pub displacement: f32,
}

/// Presented displacement for raw finger delta `delta` along a `DragSource` axis:
/// 1:1 up to 64 points, then 0.2x past 64 points.
#[inline]
pub fn held_displacement(delta: f32) -> f32 {
    let mag = delta.abs();
    if mag <= SWIPE_THRESHOLD_POINTS {
        delta
    } else {
        delta.signum()
            * (SWIPE_THRESHOLD_POINTS + SWIPE_PAST_RESISTANCE * (mag - SWIPE_THRESHOLD_POINTS))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum ScrollDirection {
    Horizontal = 0,
    Vertical = 1,
    Both = 2,
}

impl ScrollDirection {
    fn from_u32(v: u32) -> Self {
        match v {
            0 => Self::Horizontal,
            1 => Self::Vertical,
            _ => Self::Both,
        }
    }

    #[inline]
    pub fn allows_x(self) -> bool {
        matches!(self, Self::Both | Self::Horizontal)
    }

    #[inline]
    pub fn allows_y(self) -> bool {
        matches!(self, Self::Both | Self::Vertical)
    }
}

pub struct ScrollEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_box: BoxId,
    pub owner_node: NodeIdx,
    pub direction: ScrollDirection,
    pub offset_x: f32,
    pub offset_y: f32,
    pub velocity_x: f32,
    pub velocity_y: f32,
    pub content_width: f32,
    pub content_height: f32,
    pub viewport_width: f32,
    pub viewport_height: f32,
    pub interactive: bool,
    pub wheel_interactive: bool,
    pub snap: bool,
    pub physics: ScrollPhysicsKind,
    pub snap_target_x: Option<f32>,
    pub snap_target_y: Option<f32>,
    pub reveal: Option<RevealAnim>,
    pub threshold: f32,
    pub drag_multiplier: f32,
    pub active_drag: bool,
    pub moved_this_frame: bool,
    last_applied_x: f32,
    last_applied_y: f32,
}

impl ScrollEntry {
    #[inline]
    pub fn max_scroll_x(&self) -> f32 {
        (self.content_width - self.viewport_width).max(0.0)
    }

    #[inline]
    pub fn max_scroll_y(&self) -> f32 {
        (self.content_height - self.viewport_height).max(0.0)
    }

    #[inline]
    pub fn is_elastic(&self) -> bool {
        matches!(self.physics, ScrollPhysicsKind::Elastic { .. })
    }

    /// Destination scroll offset along X (in-flight reveal target when animating).
    #[inline]
    pub fn target_offset_x(&self) -> f32 {
        self.reveal.map_or(self.offset_x, |r| r.target_x)
    }

    /// Destination scroll offset along Y (in-flight reveal target when animating).
    #[inline]
    pub fn target_offset_y(&self) -> f32 {
        self.reveal.map_or(self.offset_y, |r| r.target_y)
    }

    /// Whether a focus-reveal scroll animation is currently active.
    #[inline]
    pub fn has_active_reveal(&self) -> bool {
        self.reveal.is_some()
    }

    /// Whether this scroller has non-zero remaining room along `axis` (`0=Y, 1=X`)
    /// for a scroll offset delta `delta_offset` (positive scrolls toward `max_scroll`).
    pub fn has_scroll_room(&self, axis: u8, delta_offset: f32) -> bool {
        if delta_offset.abs() <= 1e-6 {
            return false;
        }
        let (allowed, offset, max_s) = if axis == 1 {
            (
                self.direction.allows_x(),
                self.offset_x,
                self.max_scroll_x(),
            )
        } else {
            (
                self.direction.allows_y(),
                self.offset_y,
                self.max_scroll_y(),
            )
        };
        if !allowed || max_s <= 1e-4 {
            return false;
        }
        if delta_offset > 0.0 {
            offset < max_s - 0.5
        } else {
            offset > 0.5
        }
    }

    /// Apply a raw pointer-scroll offset delta `(delta_x, delta_y)` with optional
    /// elastic rubber-banding. Returns `(unconsumed_dx, unconsumed_dy)` so an
    /// outer nested scroller can consume overflow delta cleanly.
    pub fn apply_scroll_delta(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        dt: f32,
        allow_overscroll: bool,
    ) -> (f32, f32) {
        self.apply_scroll_delta_with_vel(delta_x, delta_y, delta_x, delta_y, dt, allow_overscroll)
    }

    pub fn apply_scroll_delta_with_vel(
        &mut self,
        delta_x: f32,
        delta_y: f32,
        vel_dx: f32,
        vel_dy: f32,
        dt: f32,
        allow_overscroll: bool,
    ) -> (f32, f32) {
        self.snap_target_x = None;
        self.snap_target_y = None;
        self.reveal = None;
        let speed_mult = match self.physics {
            ScrollPhysicsKind::Elastic {
                speed_multiplier, ..
            } => speed_multiplier,
            ScrollPhysicsKind::Clamped => 1.0,
        };

        let mut rem_x = delta_x;
        let mut rem_y = delta_y;
        self.moved_this_frame = true;

        if self.direction.allows_x() {
            if delta_x.abs() <= 1e-6 {
                self.velocity_x = 0.0;
            } else {
                let max_x = self.max_scroll_x();
                let prev = self.offset_x;
                if allow_overscroll && self.is_elastic() {
                    self.offset_x += delta_x;
                    if dt > 1e-4 && max_x > 1e-4 {
                        let raw_v = vel_dx / dt;
                        self.velocity_x = if raw_v.abs() > 100.0 {
                            raw_v * 0.25 * speed_mult
                        } else {
                            0.0
                        };
                    } else {
                        self.velocity_x = 0.0;
                    }
                    rem_x = 0.0;
                } else {
                    let target = (prev + delta_x).clamp(0.0, max_x);
                    let consumed = target - prev;
                    self.offset_x = target;
                    rem_x = delta_x - consumed;
                    if dt > 1e-4 && consumed.abs() > 1e-4 {
                        let raw_v = vel_dx / dt;
                        self.velocity_x = if raw_v.abs() > 100.0 {
                            raw_v * 0.25 * speed_mult
                        } else {
                            0.0
                        };
                    } else {
                        self.velocity_x = 0.0;
                    }
                }
            }
        }

        if self.direction.allows_y() {
            if delta_y.abs() <= 1e-6 {
                self.velocity_y = 0.0;
            } else {
                let max_y = self.max_scroll_y();
                let prev = self.offset_y;
                if allow_overscroll && self.is_elastic() {
                    self.offset_y += delta_y;
                    if dt > 1e-4 && max_y > 1e-4 {
                        let raw_v = vel_dy / dt;
                        self.velocity_y = if raw_v.abs() > 100.0 {
                            raw_v * 0.25 * speed_mult
                        } else {
                            0.0
                        };
                    } else {
                        self.velocity_y = 0.0;
                    }
                    rem_y = 0.0;
                } else {
                    let target = (prev + delta_y).clamp(0.0, max_y);
                    let consumed = target - prev;
                    self.offset_y = target;
                    rem_y = delta_y - consumed;
                    if dt > 1e-4 && consumed.abs() > 1e-4 {
                        let raw_v = vel_dy / dt;
                        self.velocity_y = if raw_v.abs() > 100.0 {
                            raw_v * 0.25 * speed_mult
                        } else {
                            0.0
                        };
                    } else {
                        self.velocity_y = 0.0;
                    }
                }
            }
        }

        (rem_x, rem_y)
    }

    pub fn clamp_offsets(&mut self) {
        let max_x = self.max_scroll_x();
        let max_y = self.max_scroll_y();
        self.offset_x = self.offset_x.clamp(0.0, max_x);
        self.offset_y = self.offset_y.clamp(0.0, max_y);
    }
}

pub struct DragEntry {
    pub alive: bool,
    pub node: NodeIdx,
    pub owner_node: NodeIdx,
    pub direction: ScrollDirection,
    pub offset_x: f32,
    pub offset_y: f32,
    pub travel_x: f32,
    pub travel_y: f32,
    pub active: bool,
    pub is_drag_source: bool,
    pub axis: u8,
    pub armed_positive: bool,
    pub armed_negative: bool,
    pub raw_delta: f32,
    pub presented: f32,
}

impl DragEntry {
    /// Evaluate whether releasing this `DragSource` commits a 64pt swipe.
    pub fn evaluate_swipe_on_release(&self) -> Option<SwipeReport> {
        if !self.is_drag_source {
            return None;
        }
        if self.raw_delta >= SWIPE_THRESHOLD_POINTS && self.armed_positive {
            let direction = if self.axis == 1 {
                SwipeDirection::Right
            } else {
                SwipeDirection::Down
            };
            return Some(SwipeReport {
                node: self.owner_node,
                object: None,
                direction,
                displacement: self.presented,
            });
        }
        if self.raw_delta <= -SWIPE_THRESHOLD_POINTS && self.armed_negative {
            let direction = if self.axis == 1 {
                SwipeDirection::Left
            } else {
                SwipeDirection::Up
            };
            return Some(SwipeReport {
                node: self.owner_node,
                object: None,
                direction,
                displacement: self.presented,
            });
        }
        None
    }
}

/// Statistics returned by [`ScrollTable::advance`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollAdvanceStats {
    pub active_scrolls: usize,
    pub offsets_applied: usize,
    pub owes_time: bool,
}

/// Flat pools for scroll containers and drag sources.
pub struct ScrollTable {
    scrolls: Vec<ScrollEntry>,
    free_scrolls: Vec<ScrollId>,
    box_to_scroll: HashMap<NodeIdx, ScrollId>,

    drags: Vec<DragEntry>,
    free_drags: Vec<DragId>,
    node_to_drag: HashMap<NodeIdx, DragId>,

    physics_nodes: HashMap<NodeIdx, (ScrollPhysicsKind, Option<ScrollId>)>,
}

impl ScrollTable {
    pub fn new() -> Self {
        Self {
            scrolls: Vec::new(),
            free_scrolls: Vec::new(),
            box_to_scroll: HashMap::new(),
            drags: Vec::new(),
            free_drags: Vec::new(),
            node_to_drag: HashMap::new(),
            physics_nodes: HashMap::new(),
        }
    }

    /// Register a `ScrollPhysics` node (`ClampedScrollPhysics` / `ElasticScrollPhysics`).
    pub fn register_physics_node(
        &mut self,
        node: NodeIdx,
        kind: ScrollPhysicsKind,
        scroll: Option<ScrollId>,
    ) {
        self.physics_nodes.insert(node, (kind, scroll));
        if let Some(sid) = scroll {
            self.set_scroll_physics(sid, kind);
        }
    }

    /// Link a `ScrollConstraint` to a `ScrollPhysics` node referenced by `PROP_SCROLL_PHYSICS_ID` (726).
    pub fn link_physics_node(&mut self, scroll_id: ScrollId, physics_node: NodeIdx) -> bool {
        let Some((kind, linked)) = self.physics_nodes.get_mut(&physics_node) else {
            return false;
        };
        let kind_copy = *kind;
        *linked = Some(scroll_id);
        self.set_scroll_physics(scroll_id, kind_copy)
    }

    /// Update an elastic physics property on a `ScrollPhysics` node (and any linked `ScrollConstraint`).
    pub fn set_physics_node_property(
        &mut self,
        physics_node: NodeIdx,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some((kind, linked)) = self.physics_nodes.get_mut(&physics_node) else {
            return false;
        };
        let ScrollPhysicsKind::Elastic {
            friction,
            speed_multiplier,
            elastic_factor,
        } = kind
        else {
            return false;
        };
        let changed = match (property, value) {
            (PROP_ELASTIC_FRICTION, BorrowedValue::Number(v)) => {
                *friction = v.max(0.5);
                true
            }
            (PROP_ELASTIC_SPEED_MULT, BorrowedValue::Number(v)) => {
                *speed_multiplier = v.max(0.0);
                true
            }
            (PROP_ELASTIC_FACTOR, BorrowedValue::Number(v)) => {
                *elastic_factor = v.clamp(0.05, 1.0);
                true
            }
            _ => false,
        };
        if changed && let Some(sid) = *linked {
            let kind_copy = *kind;
            self.set_scroll_physics(sid, kind_copy);
        }
        changed
    }

    pub fn retire_physics_node(&mut self, physics_node: NodeIdx) {
        self.physics_nodes.remove(&physics_node);
    }

    #[inline]
    pub fn scroll(&self, id: ScrollId) -> Option<&ScrollEntry> {
        self.scrolls.get(id.as_usize()).filter(|s| s.alive)
    }

    #[inline]
    pub fn scroll_mut(&mut self, id: ScrollId) -> Option<&mut ScrollEntry> {
        self.scrolls.get_mut(id.as_usize()).filter(|s| s.alive)
    }

    #[inline]
    pub fn scroll_for_node(&self, owner_node: NodeIdx) -> Option<ScrollId> {
        self.box_to_scroll.get(&owner_node).copied()
    }

    #[inline]
    pub fn drag(&self, id: DragId) -> Option<&DragEntry> {
        self.drags.get(id.as_usize()).filter(|d| d.alive)
    }

    #[inline]
    pub fn drag_mut(&mut self, id: DragId) -> Option<&mut DragEntry> {
        self.drags.get_mut(id.as_usize()).filter(|d| d.alive)
    }

    #[inline]
    pub fn drag_for_node(&self, owner_node: NodeIdx) -> Option<DragId> {
        self.node_to_drag.get(&owner_node).copied()
    }

    pub fn alloc_scroll(
        &mut self,
        node: NodeIdx,
        owner_box: BoxId,
        owner_node: NodeIdx,
    ) -> ScrollId {
        let id = if let Some(reused) = self.free_scrolls.pop() {
            if let Some(entry) = self.scrolls.get_mut(reused.as_usize()) {
                *entry = ScrollEntry {
                    alive: true,
                    node,
                    owner_box,
                    owner_node,
                    direction: ScrollDirection::Vertical,
                    offset_x: 0.0,
                    offset_y: 0.0,
                    velocity_x: 0.0,
                    velocity_y: 0.0,
                    content_width: 0.0,
                    content_height: 0.0,
                    viewport_width: 0.0,
                    viewport_height: 0.0,
                    interactive: true,
                    wheel_interactive: true,
                    snap: false,
                    physics: ScrollPhysicsKind::Clamped,
                    snap_target_x: None,
                    snap_target_y: None,
                    reveal: None,
                    threshold: 10.0,
                    drag_multiplier: 1.0,
                    active_drag: false,
                    moved_this_frame: false,
                    last_applied_x: f32::NAN,
                    last_applied_y: f32::NAN,
                };
            }
            reused
        } else {
            let id = ScrollId(self.scrolls.len() as u32);
            self.scrolls.push(ScrollEntry {
                alive: true,
                node,
                owner_box,
                owner_node,
                direction: ScrollDirection::Vertical,
                offset_x: 0.0,
                offset_y: 0.0,
                velocity_x: 0.0,
                velocity_y: 0.0,
                content_width: 0.0,
                content_height: 0.0,
                viewport_width: 0.0,
                viewport_height: 0.0,
                interactive: true,
                wheel_interactive: true,
                snap: false,
                physics: ScrollPhysicsKind::Clamped,
                snap_target_x: None,
                snap_target_y: None,
                reveal: None,
                threshold: 10.0,
                drag_multiplier: 1.0,
                active_drag: false,
                moved_this_frame: false,
                last_applied_x: f32::NAN,
                last_applied_y: f32::NAN,
            });
            id
        };
        self.box_to_scroll.insert(owner_node, id);
        id
    }

    pub fn retire_scroll(&mut self, id: ScrollId) {
        if let Some(entry) = self.scrolls.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            self.box_to_scroll.remove(&entry.owner_node);
            self.free_scrolls.push(id);
        }
    }

    pub fn alloc_drag(
        &mut self,
        node: NodeIdx,
        owner_node: NodeIdx,
        is_drag_source: bool,
    ) -> DragId {
        let entry_val = DragEntry {
            alive: true,
            node,
            owner_node,
            direction: if is_drag_source {
                ScrollDirection::Vertical
            } else {
                ScrollDirection::Both
            },
            offset_x: 0.0,
            offset_y: 0.0,
            travel_x: 1.0,
            travel_y: 1.0,
            active: false,
            is_drag_source,
            axis: 0,
            armed_positive: false,
            armed_negative: false,
            raw_delta: 0.0,
            presented: 0.0,
        };
        let id = if let Some(reused) = self.free_drags.pop() {
            if let Some(entry) = self.drags.get_mut(reused.as_usize()) {
                *entry = entry_val;
            }
            reused
        } else {
            let id = DragId(self.drags.len() as u32);
            self.drags.push(entry_val);
            id
        };
        self.node_to_drag.insert(owner_node, id);
        id
    }

    /// Attach `ElasticScrollPhysics` or `ClampedScrollPhysics` to `id`.
    pub fn set_scroll_physics(&mut self, id: ScrollId, physics: ScrollPhysicsKind) -> bool {
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        entry.physics = physics;
        true
    }

    /// Update an elastic physics property (`friction=728`, `speedMultiplier=729`, `elasticFactor=730`).
    pub fn set_physics_property(
        &mut self,
        id: ScrollId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        let ScrollPhysicsKind::Elastic {
            friction,
            speed_multiplier,
            elastic_factor,
        } = &mut entry.physics
        else {
            return false;
        };
        match (property, value) {
            (PROP_ELASTIC_FRICTION, BorrowedValue::Number(v)) => {
                *friction = v.max(0.5);
                true
            }
            (PROP_ELASTIC_SPEED_MULT, BorrowedValue::Number(v)) => {
                *speed_multiplier = v.max(0.0);
                true
            }
            (PROP_ELASTIC_FACTOR, BorrowedValue::Number(v)) => {
                *elastic_factor = v.clamp(0.05, 1.0);
                true
            }
            _ => false,
        }
    }

    /// Compute and latch the nearest direct child snap target for `id` when `snap == true`.
    pub fn latch_snap_target(&mut self, id: ScrollId, tree: &TreeTable, layout: &LayoutTable) {
        let Some(s) = self.scrolls.get_mut(id.as_usize()) else {
            return;
        };
        if !s.alive || !s.snap {
            return;
        }
        let friction = match s.physics {
            ScrollPhysicsKind::Elastic { friction, .. } => friction.max(0.5),
            ScrollPhysicsKind::Clamped => SCROLL_FRICTION,
        };
        let proj_x = (s.offset_x + s.velocity_x / friction).clamp(0.0, s.max_scroll_x());
        let proj_y = (s.offset_y + s.velocity_y / friction).clamp(0.0, s.max_scroll_y());

        let mut best_x: Option<(f32, f32)> = None;
        let mut best_y: Option<(f32, f32)> = None;
        let max_x = s.max_scroll_x();
        let max_y = s.max_scroll_y();
        let mut child = tree.first_child(s.owner_node);
        while child.is_some() {
            if !tree.flags(child).intersects(NodeFlags::COLLAPSED)
                && !tree.flags(child).intersects(NodeFlags::LEAVING)
            {
                let r = match tree.kind(child) {
                    NodeKind::Box => Some(layout.solved_rect(BoxId(tree.payload(child)))),
                    NodeKind::Text | NodeKind::Image => Some(layout.leaf_solved_rect(child)),
                    _ => None,
                };
                if let Some(r) = r {
                    if s.direction.allows_x() {
                        let cand = r.x.clamp(0.0, max_x);
                        let dist = (cand - proj_x).abs();
                        if best_x.is_none_or(|(d, _)| dist < d) {
                            best_x = Some((dist, cand));
                        }
                    }
                    if s.direction.allows_y() {
                        let cand = r.y.clamp(0.0, max_y);
                        let dist = (cand - proj_y).abs();
                        if best_y.is_none_or(|(d, _)| dist < d) {
                            best_y = Some((dist, cand));
                        }
                    }
                }
            }
            child = tree.next_sibling(child);
        }
        if let Some((_, tx)) = best_x {
            s.snap_target_x = Some(tx);
            s.velocity_x = 0.0;
            s.reveal = None;
        }
        if let Some((_, ty)) = best_y {
            s.snap_target_y = Some(ty);
            s.velocity_y = 0.0;
            s.reveal = None;
        }
    }

    pub fn retire_drag(&mut self, id: DragId) {
        if let Some(entry) = self.drags.get_mut(id.as_usize())
            && entry.alive
        {
            entry.alive = false;
            self.node_to_drag.remove(&entry.owner_node);
            self.free_drags.push(id);
        }
    }

    pub fn set_scroll_property(
        &mut self,
        id: ScrollId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        match (property, value) {
            (PROP_DRAG_DIRECTION, BorrowedValue::Unsigned(v)) => {
                entry.direction = ScrollDirection::from_u32(v);
                true
            }
            (PROP_SCROLL_OFFSET_X, BorrowedValue::Number(v)) => {
                entry.offset_x = v;
                entry.velocity_x = 0.0;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_OFFSET_Y, BorrowedValue::Number(v)) => {
                entry.offset_y = v;
                entry.velocity_y = 0.0;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_PERCENT_X, BorrowedValue::Number(p)) => {
                entry.offset_x = p.clamp(0.0, 1.0) * entry.max_scroll_x();
                entry.velocity_x = 0.0;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_PERCENT_Y, BorrowedValue::Number(p)) => {
                entry.offset_y = p.clamp(0.0, 1.0) * entry.max_scroll_y();
                entry.velocity_y = 0.0;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_INTERACTIVE, BorrowedValue::Bool(b)) => {
                entry.interactive = b;
                true
            }
            (PROP_SCROLL_WHEEL_INTERACTIVE, BorrowedValue::Bool(b)) => {
                entry.wheel_interactive = b;
                true
            }
            (PROP_SCROLL_SNAP, BorrowedValue::Bool(b)) => {
                entry.snap = b;
                true
            }
            (PROP_SCROLL_PHYSICS_TYPE, BorrowedValue::Unsigned(v)) => {
                entry.physics = if v == 0 {
                    ScrollPhysicsKind::Elastic {
                        friction: 8.0,
                        speed_multiplier: 1.0,
                        elastic_factor: 0.66,
                    }
                } else {
                    ScrollPhysicsKind::Clamped
                };
                true
            }
            (PROP_SCROLL_THRESHOLD, BorrowedValue::Number(v)) => {
                entry.threshold = v.max(0.0);
                true
            }
            (PROP_SCROLL_DRAG_MULTIPLIER, BorrowedValue::Number(v)) => {
                entry.drag_multiplier = v;
                true
            }
            (PROP_SCROLL_VELOCITY_X, BorrowedValue::Number(v)) => {
                entry.velocity_x = v;
                entry.reveal = None;
                true
            }
            (PROP_SCROLL_VELOCITY_Y, BorrowedValue::Number(v)) => {
                entry.velocity_y = v;
                entry.reveal = None;
                true
            }
            _ => false,
        }
    }

    pub fn set_drag_property(
        &mut self,
        id: DragId,
        property: u16,
        value: BorrowedValue<'_>,
    ) -> bool {
        let Some(entry) = self.drags.get_mut(id.as_usize()) else {
            return false;
        };
        if !entry.alive {
            return false;
        }
        match (property, value) {
            (PROP_DRAG_DIRECTION, BorrowedValue::Unsigned(v)) => {
                entry.direction = ScrollDirection::from_u32(v);
                true
            }
            (PROP_DRAG_SOURCE_AXIS, BorrowedValue::Unsigned(v)) => {
                // DragSource axis: 0 = y (vertical), 1 = x (horizontal).
                entry.axis = if v == 1 { 1 } else { 0 };
                entry.direction = if v == 1 {
                    ScrollDirection::Horizontal
                } else {
                    ScrollDirection::Vertical
                };
                true
            }
            (PROP_DRAG_SOURCE_TRAVEL, BorrowedValue::Number(v)) => {
                let travel = v.max(0.0);
                entry.travel_x = travel;
                entry.travel_y = travel;
                true
            }
            (PROP_DRAG_SOURCE_ARMED_POS, BorrowedValue::Bool(b)) => {
                entry.armed_positive = b;
                true
            }
            (PROP_DRAG_SOURCE_ARMED_NEG, BorrowedValue::Bool(b)) => {
                entry.armed_negative = b;
                true
            }
            _ => false,
        }
    }

    /// Apply a wheel scroll delta `(dx, dy)` in points to `id`, returning
    /// `(changed, remaining_dx, remaining_dy)` so nested scroll containers can
    /// arbitrate overflow cleanly.
    pub fn scroll_wheel_overflow(&mut self, id: ScrollId, dx: f32, dy: f32) -> (bool, f32, f32) {
        let Some(entry) = self.scrolls.get_mut(id.as_usize()) else {
            return (false, dx, dy);
        };
        if !entry.alive || !entry.wheel_interactive {
            return (false, dx, dy);
        }
        let prev = (entry.offset_x, entry.offset_y);
        let (rem_x, rem_y) = entry.apply_scroll_delta(dx, dy, 0.0, false);
        entry.velocity_x = 0.0;
        entry.velocity_y = 0.0;
        let changed = entry.offset_x.to_bits() != prev.0.to_bits()
            || entry.offset_y.to_bits() != prev.1.to_bits();
        (changed, rem_x, rem_y)
    }

    /// Apply a wheel scroll delta `(dx, dy)` in points to `id`.
    pub fn scroll_wheel(&mut self, id: ScrollId, dx: f32, dy: f32) -> bool {
        self.scroll_wheel_overflow(id, dx, dy).0
    }

    /// Sample `(position, travel)` for an `AnimationFollow` source node (either
    /// a `ScrollConstraint`, its owning scroll box, or a `DraggableConstraint`).
    pub fn sample_follow_source(&self, source_node: NodeIdx, axis: u8) -> Option<(f32, f32)> {
        if let Some(scroll_id) = self.box_to_scroll.get(&source_node).copied()
            && let Some(s) = self.scroll(scroll_id)
        {
            return if axis == 1 {
                Some((s.offset_x, s.max_scroll_x()))
            } else {
                Some((s.offset_y, s.max_scroll_y()))
            };
        }
        if let Some(s) = self
            .scrolls
            .iter()
            .find(|s| s.alive && s.node == source_node)
        {
            return if axis == 1 {
                Some((s.offset_x, s.max_scroll_x()))
            } else {
                Some((s.offset_y, s.max_scroll_y()))
            };
        }
        if let Some(drag_id) = self.node_to_drag.get(&source_node).copied()
            && let Some(d) = self.drag(drag_id)
        {
            return if axis == 1 {
                Some((d.offset_x, d.travel_x))
            } else {
                Some((d.offset_y, d.travel_y))
            };
        }
        if let Some(d) = self.drags.iter().find(|d| d.alive && d.node == source_node) {
            return if axis == 1 {
                Some((d.offset_x, d.travel_x))
            } else {
                Some((d.offset_y, d.travel_y))
            };
        }
        None
    }

    /// Update viewport & content extents from solved `LayoutTable` rects,
    /// step scroll inertia physics, and apply scroll offsets to scrolled children.
    pub fn sync_and_advance(
        &mut self,
        dt: f32,
        tree: &mut TreeTable,
        layout: &LayoutTable,
        transforms: &mut TransformTable,
    ) -> ScrollAdvanceStats {
        if self.scrolls.is_empty() {
            return ScrollAdvanceStats::default();
        }
        let mut stats = ScrollAdvanceStats::default();
        let decay = (-SCROLL_FRICTION * dt.max(0.0)).exp();

        for s in &mut self.scrolls {
            if !s.alive || !tree.is_idx_alive(s.owner_node) {
                continue;
            }
            if tree.flags(s.owner_node).intersects(NodeFlags::ASLEEP) {
                continue;
            }
            // Refresh viewport & content extents from solved LayoutTable rects.
            // In CSS scroll containers, `ScrollConstraint` lives on the inner
            // content box whose parent is the scrolling viewport box (with
            // `overflow: scroll|hidden|clip`). Use the viewport's CSS padding
            // box and Taffy's scrollable overflow range (`scroll_width/height`)
            // so `max-height`, end padding, and shrink-to-fit match CSS exactly.
            let vp_parent = tree.parent(s.owner_node);
            let css_viewport = (vp_parent.is_some()
                && vp_parent != NodeIdx::ROOT
                && tree.kind(vp_parent) == NodeKind::Box
                && !tree.flags(vp_parent).contains(NodeFlags::HAS_SCROLL))
            .then(|| BoxId(tree.payload(vp_parent)))
            .filter(|&vp_box| layout.has_css_style(vp_box) && layout.box_clips_overflow(vp_box));

            if let Some(vp_box) = css_viewport {
                let vp = layout.solved_rect(vp_box);
                let [bt, br, bb, bl] = layout.solved_border(vp_box);
                s.viewport_width = (vp.width - bl - br).max(0.0);
                s.viewport_height = (vp.height - bt - bb).max(0.0);
                let (sw, sh) = layout.solved_scroll_range(vp_box);
                s.content_width = s.viewport_width + sw.max(0.0);
                s.content_height = s.viewport_height + sh.max(0.0);
            } else {
                let vp = layout.solved_rect(s.owner_box);
                s.viewport_width = vp.width;
                s.viewport_height = vp.height;

                let mut max_right = 0.0f32;
                let mut max_bottom = 0.0f32;
                let mut child = tree.first_child(s.owner_node);
                while child.is_some() {
                    if !tree.flags(child).intersects(NodeFlags::COLLAPSED) {
                        let r = match tree.kind(child) {
                            NodeKind::Box => Some(layout.solved_rect(BoxId(tree.payload(child)))),
                            NodeKind::Text | NodeKind::Image | NodeKind::Video => {
                                Some(layout.leaf_solved_rect(child))
                            }
                            _ => None,
                        };
                        if let Some(r) = r {
                            max_right = max_right.max(r.x + r.width);
                            max_bottom = max_bottom.max(r.y + r.height);
                        }
                    }
                    child = tree.next_sibling(child);
                }
                s.content_width = max_right;
                s.content_height = max_bottom;
            }

            // Step animated reveal, inertial velocity, elastic bounce-back, and snap-to-child
            // when not actively dragging.
            if !s.active_drag {
                let max_x = s.max_scroll_x();
                let max_y = s.max_scroll_y();
                if let Some(mut anim) = s.reveal {
                    anim.start_x = anim.start_x.clamp(0.0, max_x);
                    anim.start_y = anim.start_y.clamp(0.0, max_y);
                    anim.target_x = anim.target_x.clamp(0.0, max_x);
                    anim.target_y = anim.target_y.clamp(0.0, max_y);
                    anim.elapsed += dt.max(0.0);
                    let no_remaining_travel = (anim.target_x - anim.start_x).abs() <= 1e-4
                        && (anim.target_y - anim.start_y).abs() <= 1e-4;
                    if anim.elapsed >= anim.duration || anim.duration <= 0.0 || no_remaining_travel
                    {
                        s.offset_x = anim.target_x;
                        s.offset_y = anim.target_y;
                        s.reveal = None;
                    } else {
                        let u = (anim.elapsed / anim.duration).clamp(0.0, 1.0);
                        let eased = 1.0 - (1.0 - u) * (1.0 - u);
                        s.offset_x = (anim.start_x + (anim.target_x - anim.start_x) * eased)
                            .clamp(0.0, max_x);
                        s.offset_y = (anim.start_y + (anim.target_y - anim.start_y) * eased)
                            .clamp(0.0, max_y);
                        s.reveal = Some(anim);
                        stats.owes_time = true;
                    }
                    s.velocity_x = 0.0;
                    s.velocity_y = 0.0;
                } else {
                    let friction = match s.physics {
                        ScrollPhysicsKind::Elastic { friction, .. } => friction.max(0.5),
                        ScrollPhysicsKind::Clamped => SCROLL_FRICTION,
                    };
                    let s_decay = (-friction * dt.max(0.0)).exp();
                    let bounce_alpha = 1.0 - (-ELASTIC_BOUNCE_RATE * dt.max(0.0)).exp();
                    let snap_alpha = 1.0 - (-SNAP_PULL_RATE * dt.max(0.0)).exp();

                    // X axis
                    if let Some(target_x) = s.snap_target_x {
                        let diff = target_x - s.offset_x;
                        if diff.abs() <= SETTLE_EPSILON {
                            s.offset_x = target_x;
                            s.snap_target_x = None;
                        } else {
                            s.offset_x += diff * snap_alpha;
                            stats.owes_time = true;
                        }
                        s.velocity_x = 0.0;
                    } else {
                        if s.velocity_x.abs() > SCROLL_STOP_VELOCITY {
                            s.offset_x += s.velocity_x * dt;
                            s.velocity_x *= s_decay;
                            stats.owes_time = true;
                        } else {
                            s.velocity_x = 0.0;
                        }
                        if s.is_elastic() {
                            if s.offset_x < 0.0 {
                                s.velocity_x = 0.0;
                                if -s.offset_x <= SETTLE_EPSILON {
                                    s.offset_x = 0.0;
                                } else {
                                    s.offset_x += (0.0 - s.offset_x) * bounce_alpha;
                                    stats.owes_time = true;
                                }
                            } else if s.offset_x > max_x {
                                s.velocity_x = 0.0;
                                if (s.offset_x - max_x) <= SETTLE_EPSILON {
                                    s.offset_x = max_x;
                                } else {
                                    s.offset_x += (max_x - s.offset_x) * bounce_alpha;
                                    stats.owes_time = true;
                                }
                            }
                        } else {
                            s.offset_x = s.offset_x.clamp(0.0, max_x);
                            if s.offset_x == 0.0 || s.offset_x == max_x {
                                s.velocity_x = 0.0;
                            }
                        }
                    }

                    // Y axis
                    if let Some(target_y) = s.snap_target_y {
                        let diff = target_y - s.offset_y;
                        if diff.abs() <= SETTLE_EPSILON {
                            s.offset_y = target_y;
                            s.snap_target_y = None;
                        } else {
                            s.offset_y += diff * snap_alpha;
                            stats.owes_time = true;
                        }
                        s.velocity_y = 0.0;
                    } else {
                        if s.velocity_y.abs() > SCROLL_STOP_VELOCITY {
                            s.offset_y += s.velocity_y * dt;
                            s.velocity_y *= s_decay;
                            stats.owes_time = true;
                        } else {
                            s.velocity_y = 0.0;
                        }
                        if s.is_elastic() {
                            if s.offset_y < 0.0 {
                                s.velocity_y = 0.0;
                                if -s.offset_y <= SETTLE_EPSILON {
                                    s.offset_y = 0.0;
                                } else {
                                    s.offset_y += (0.0 - s.offset_y) * bounce_alpha;
                                    stats.owes_time = true;
                                }
                            } else if s.offset_y > max_y {
                                s.velocity_y = 0.0;
                                if (s.offset_y - max_y) <= SETTLE_EPSILON {
                                    s.offset_y = max_y;
                                } else {
                                    s.offset_y += (max_y - s.offset_y) * bounce_alpha;
                                    stats.owes_time = true;
                                }
                            }
                        } else {
                            s.offset_y = s.offset_y.clamp(0.0, max_y);
                            if s.offset_y == 0.0 || s.offset_y == max_y {
                                s.velocity_y = 0.0;
                            }
                        }
                    }
                }
            } else {
                s.reveal = None;
                if !s.moved_this_frame {
                    s.velocity_x = 0.0;
                    s.velocity_y = 0.0;
                }
                s.moved_this_frame = false;
                if !s.is_elastic() {
                    s.clamp_offsets();
                }
            }
            let _ = decay;

            stats.active_scrolls = stats.active_scrolls.saturating_add(1);

            // Apply scroll translation `(-offset_x, -offset_y)` to direct layout children
            // whenever the scroll offset changed or children were just laid out.
            let changed = s.offset_x.to_bits() != s.last_applied_x.to_bits()
                || s.offset_y.to_bits() != s.last_applied_y.to_bits();
            if changed || s.offset_x != 0.0 || s.offset_y != 0.0 {
                let mut child = tree.first_child(s.owner_node);
                while child.is_some() {
                    let kind = tree.kind(child);
                    if matches!(
                        kind,
                        NodeKind::Box | NodeKind::Text | NodeKind::Image | NodeKind::Video
                    ) {
                        let base = if kind == NodeKind::Box {
                            layout.solved_rect(BoxId(tree.payload(child)))
                        } else {
                            layout.leaf_solved_rect(child)
                        };
                        let target_x = base.x - s.offset_x;
                        let target_y = base.y - s.offset_y;
                        let ci = child.as_usize();
                        let mut moved = false;
                        if let Some(lx) = transforms.layout_x.get_mut(ci)
                            && lx.to_bits() != target_x.to_bits()
                        {
                            *lx = target_x;
                            moved = true;
                        }
                        if let Some(ly) = transforms.layout_y.get_mut(ci)
                            && ly.to_bits() != target_y.to_bits()
                        {
                            *ly = target_y;
                            moved = true;
                        }
                        if moved {
                            tree.mark_dirty(child, DirtyBits::WORLD_TRANSFORM);
                            stats.offsets_applied = stats.offsets_applied.saturating_add(1);
                        }
                    }
                    child = tree.next_sibling(child);
                }
                s.last_applied_x = s.offset_x;
                s.last_applied_y = s.offset_y;
            }
        }
        stats
    }

    /// Iterate all live `(ScrollId, &ScrollEntry)` pairs in pool order.
    pub fn live_scrolls(&self) -> impl Iterator<Item = (ScrollId, &ScrollEntry)> {
        self.scrolls
            .iter()
            .enumerate()
            .filter(|(_, s)| s.alive)
            .map(|(i, s)| (ScrollId(i as u32), s))
    }

    /// Directly set a scroller's content offset in artboard-local content units,
    /// stopping active inertia. Returns `Some(changed)` or `None` if not alive.
    pub fn set_content_offset(
        &mut self,
        id: ScrollId,
        offset_x: f32,
        offset_y: f32,
    ) -> Option<bool> {
        let s = self.scrolls.get_mut(id.as_usize()).filter(|s| s.alive)?;
        let next_x = if s.direction.allows_x() {
            offset_x
        } else {
            0.0
        };
        let next_y = if s.direction.allows_y() {
            offset_y
        } else {
            0.0
        };
        if s.offset_x.to_bits() == next_x.to_bits()
            && s.offset_y.to_bits() == next_y.to_bits()
            && s.reveal.is_none()
        {
            return Some(false);
        }
        s.offset_x = next_x;
        s.offset_y = next_y;
        s.velocity_x = 0.0;
        s.velocity_y = 0.0;
        s.snap_target_x = None;
        s.snap_target_y = None;
        s.reveal = None;
        Some(true)
    }

    /// Snap any active reveal animations directly to their target offsets (used
    /// when `reduce_motion` is turned on while a reveal is in flight).
    pub fn snap_active_reveals(&mut self) -> bool {
        let mut snapped = false;
        for s in &mut self.scrolls {
            if !s.alive {
                continue;
            }
            if let Some(anim) = s.reveal.take() {
                s.offset_x = anim.target_x.clamp(0.0, s.max_scroll_x());
                s.offset_y = anim.target_y.clamp(0.0, s.max_scroll_y());
                s.velocity_x = 0.0;
                s.velocity_y = 0.0;
                snapped = true;
            }
        }
        snapped
    }

    /// Move `id`'s content by `(dx, dy)` in wheel-delta sense (negative `dy` moves
    /// content up, increasing `offset_y`), clamped to `0..=max_scroll`.
    /// Returns `true` iff either scroll offset changed.
    pub fn scroll_by_clamped(&mut self, id: ScrollId, dx: f32, dy: f32) -> bool {
        let Some(s) = self.scrolls.get_mut(id.as_usize()).filter(|s| s.alive) else {
            return false;
        };
        let mut moved = false;
        let base_x = s.target_offset_x();
        let base_y = s.target_offset_y();
        if s.direction.allows_x() && dx.is_finite() && dx != 0.0 {
            let max_x = s.max_scroll_x();
            let next_x = (base_x - dx).clamp(0.0, max_x);
            if (next_x - base_x).abs() > 1e-4 {
                s.offset_x = next_x;
                s.velocity_x = 0.0;
                s.snap_target_x = None;
                s.reveal = None;
                moved = true;
            }
        }
        if s.direction.allows_y() && dy.is_finite() && dy != 0.0 {
            let max_y = s.max_scroll_y();
            let next_y = (base_y - dy).clamp(0.0, max_y);
            if (next_y - base_y).abs() > 1e-4 {
                s.offset_y = next_y;
                s.velocity_y = 0.0;
                s.snap_target_y = None;
                s.reveal = None;
                moved = true;
            }
        }
        moved
    }

    /// Minimally scroll ancestor `ScrollConstraint`s to bring `target`'s world
    /// bounds into view. When `reduce_motion` is `false`, starts a multi-frame
    /// eased reveal animation (`owes_time = true` until settled); when
    /// `reduce_motion` is `true`, snaps immediately. Returns `true` iff any
    /// scroller moved or began revealing.
    pub fn reveal_node(
        &mut self,
        target: NodeIdx,
        tree: &TreeTable,
        transforms: &TransformTable,
        layout: &LayoutTable,
        reduce_motion: bool,
    ) -> bool {
        use nux_kernels::math::vec2d::Vec2D;
        let t_world = transforms.world(target);
        let t_rect = if tree.kind(target).is_layout_box() {
            layout.solved_rect(BoxId(tree.payload(target)))
        } else {
            layout.leaf_solved_rect(target)
        };
        let tp0 = t_world * Vec2D::new(0.0, 0.0);
        let tp1 = t_world * Vec2D::new(t_rect.width, t_rect.height);
        let t_min_x = tp0.x.min(tp1.x);
        let t_max_x = tp0.x.max(tp1.x);
        let t_min_y = tp0.y.min(tp1.y);
        let t_max_y = tp0.y.max(tp1.y);

        let mut any_moved = false;
        let mut cursor = tree.parent(target);
        while cursor.is_some() {
            if let Some(&sid) = self.box_to_scroll.get(&cursor)
                && let Some(s) = self.scrolls.get_mut(sid.as_usize())
                && s.alive
            {
                let vp_parent = tree.parent(s.owner_node);
                let vp_node = if vp_parent.is_some()
                    && vp_parent != NodeIdx::ROOT
                    && tree.kind(vp_parent) == NodeKind::Box
                    && !tree.flags(vp_parent).contains(NodeFlags::HAS_SCROLL)
                    && layout.has_css_style(BoxId(tree.payload(vp_parent)))
                    && layout.box_clips_overflow(BoxId(tree.payload(vp_parent)))
                {
                    vp_parent
                } else {
                    s.owner_node
                };
                let vp_box = BoxId(tree.payload(vp_node));
                let v_world = transforms.world(vp_node);
                let v_rect = layout.solved_rect(vp_box);
                let [bt, br, bb, bl] = layout.solved_border(vp_box);
                let vp0 = v_world * Vec2D::new(bl, bt);
                let vp1 =
                    v_world * Vec2D::new((v_rect.width - br).max(bl), (v_rect.height - bb).max(bt));
                let v_min_x = vp0.x.min(vp1.x);
                let v_max_x = vp0.x.max(vp1.x);
                let v_min_y = vp0.y.min(vp1.y);
                let v_max_y = vp0.y.max(vp1.y);

                let mut target_x = s.offset_x;
                let mut target_y = s.offset_y;
                let mut scroller_moved = false;
                if s.direction.allows_x() {
                    let target_w = t_max_x - t_min_x;
                    let vp_w = v_max_x - v_min_x;
                    let delta = if t_min_x < v_min_x {
                        t_min_x - v_min_x
                    } else if t_max_x > v_max_x {
                        if target_w > vp_w {
                            t_min_x - v_min_x
                        } else {
                            t_max_x - v_max_x
                        }
                    } else {
                        0.0
                    };
                    let next_x = (s.offset_x + delta).clamp(0.0, s.max_scroll_x());
                    if (next_x - s.offset_x).abs() > 1e-4 {
                        target_x = next_x;
                        scroller_moved = true;
                    }
                }
                if s.direction.allows_y() {
                    let target_h = t_max_y - t_min_y;
                    let vp_h = v_max_y - v_min_y;
                    let delta = if t_min_y < v_min_y {
                        t_min_y - v_min_y
                    } else if t_max_y > v_max_y {
                        if target_h > vp_h {
                            t_min_y - v_min_y
                        } else {
                            t_max_y - v_max_y
                        }
                    } else {
                        0.0
                    };
                    let next_y = (s.offset_y + delta).clamp(0.0, s.max_scroll_y());
                    if (next_y - s.offset_y).abs() > 1e-4 {
                        target_y = next_y;
                        scroller_moved = true;
                    }
                }
                if scroller_moved {
                    s.velocity_x = 0.0;
                    s.velocity_y = 0.0;
                    s.snap_target_x = None;
                    s.snap_target_y = None;
                    if reduce_motion {
                        s.offset_x = target_x;
                        s.offset_y = target_y;
                        s.reveal = None;
                    } else {
                        s.reveal = Some(RevealAnim {
                            start_x: s.offset_x,
                            start_y: s.offset_y,
                            target_x,
                            target_y,
                            elapsed: 0.0,
                            duration: REVEAL_DURATION,
                        });
                    }
                    any_moved = true;
                } else if s.reveal.is_some() {
                    s.reveal = None;
                }
            }
            cursor = tree.parent(cursor);
        }
        any_moved
    }
}

impl Default for ScrollTable {
    fn default() -> Self {
        Self::new()
    }
}
