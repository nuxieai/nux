//! Content made by command: what an arm on the created route
//! (`ArmRoute::Created`) makes when it starts showing, what an instance
//! makes when it is made (`ElementAt::Instance`), the ids their objects
//! take, and where each sits among its holder's children.
//!
//! An arm on the created route either makes inline elements
//! (`Shows::Object`, [`created_object`]) or places a wholly-made component
//! instance in its parent (`Shows::Component`, [`placed`]). A placed
//! instance owns no artboard of its own: its commands carry the path of the
//! nearest ancestor that owns an artboard, and its top (`ObjectId(0)`)
//! resolves through its parent's holder for the placing region
//! ([`object_ref`]).
//!
//! An arm's inline content is its elements: the one at the arm (its root),
//! then each made under an object of one of them (`ElementAt::Under`), in
//! row order. An instance's content is every element of its component made
//! with the instance, its roots and the elements under them, in row order.
//! The plan works out both as it loads ([`Plan::arm_content`],
//! [`Plan::instance_content`]). The objects of either take ids one each
//! from the presented instance's counter (`InstanceView::next_id`), in
//! element order and each element's objects in order, so the view keeps
//! one id per content: the first (`ComponentView::made` for a region's
//! inline created arm, `ComponentView::made_with` for the instance's).
//! Every object's id follows from it.
//!
//! Dropping a root element's first object drops everything made under it,
//! nested arms' content and placed uses inside it included, so a hidden
//! inline arm writes one `Drop`, and an instance that ends while its place
//! or engine occurrence lives on writes one for each of its present
//! top-level objects: its roots, each created inline arm showing in a
//! non-made holder, and each placed child in a non-made holder by the same
//! rule ([`ended`]).

use primer_plan::{
    ArmId, ArmRow, ComponentId, ElementAt, ElementId, ElementObjectId, EngineValue, ExitAnimationId, FollowId, FollowPartId, FollowRef, MotionId, MotionPartId, MotionTarget, ObjectId, Plan, RegionId,
    RegionKind, RegionRow, RowId, Seat, Tables, TimingCurve, TimingHalf, Value,
};

use crate::effect::{CommandValue, DropExit, ObjectRef, Write};
use crate::eval::{Budget, Trip, TripKind, trip};
use crate::event::{Key, Moment, Step};
use crate::fault::{Body, Fault};
use crate::view::{CarryCurveKey, CarryDefKey, CarryDefs, CarryTrack, CarryTrackKey, CarryValue, ComponentView, LiveMotion, MAX_CARRY_DEFS, Nested, Tree};

/// `EventBase::TYPE_KEY` in the Rive schema.
const EVENT_BASE_TYPE_KEY: u16 = 128;
/// `ComponentBase::NAME_PROPERTY_KEY` in the Rive schema.
const COMPONENT_NAME_PROPERTY_KEY: u16 = 4;
/// `PropertyTransition::TYPE_KEY` in `nux-runtime`.
pub(crate) const PROPERTY_TRANSITION_TYPE_KEY: u16 = 60005;
/// `PropertyTransitionBase::propertyKeyPropertyKey` in `nux-runtime`.
pub(crate) const PROPERTY_TRANSITION_PROPERTY_KEY: u16 = 60033;

// Upstream Rive + fork schema type and property keys for command-built carry easing
// `LinearAnimation` definitions (`artboard_motions.rs`).
const CUBIC_EASE_INTERPOLATOR_TYPE_KEY: u16 = 28;
const CUBIC_X1_PROPERTY_KEY: u16 = 63;
const CUBIC_Y1_PROPERTY_KEY: u16 = 64;
const CUBIC_X2_PROPERTY_KEY: u16 = 65;
const CUBIC_Y2_PROPERTY_KEY: u16 = 66;
const SPRING_INTERPOLATOR_TYPE_KEY: u16 = 60004;
const SPRING_BOUNCE_PROPERTY_KEY: u16 = 60029;
const SPRING_STIFFNESS_PROPERTY_KEY: u16 = 60030;
const SPRING_DAMPING_PROPERTY_KEY: u16 = 60031;
const SPRING_MASS_PROPERTY_KEY: u16 = 60032;
/// Engine type key for `LayoutComponentBase`.
const LAYOUT_COMPONENT_TYPE_KEY: u16 = 409;
const LINEAR_ANIMATION_TYPE_KEY: u16 = 31;
const LINEAR_ANIMATION_FPS_PROPERTY_KEY: u16 = 56;
const LINEAR_ANIMATION_DURATION_PROPERTY_KEY: u16 = 57;
const LINEAR_ANIMATION_SPEED_PROPERTY_KEY: u16 = 58;
const LINEAR_ANIMATION_LOOP_VALUE_PROPERTY_KEY: u16 = 59;
const KEYED_OBJECT_TYPE_KEY: u16 = 25;
const KEYED_OBJECT_OBJECT_ID_PROPERTY_KEY: u16 = 51;
const KEYED_PROPERTY_TYPE_KEY: u16 = 26;
const KEYED_PROPERTY_KEY_PROPERTY_KEY: u16 = 53;
const KEYFRAME_FRAME_PROPERTY_KEY: u16 = 67;
const INTERPOLATING_KEYFRAME_TYPE_PROPERTY_KEY: u16 = 68;
const INTERPOLATING_KEYFRAME_INTERPOLATOR_ID_PROPERTY_KEY: u16 = 69;
const KEYFRAME_DOUBLE_TYPE_KEY: u16 = 30;
const KEYFRAME_DOUBLE_VALUE_PROPERTY_KEY: u16 = 70;
const KEYFRAME_COLOR_TYPE_KEY: u16 = 37;
const KEYFRAME_COLOR_VALUE_PROPERTY_KEY: u16 = 88;

/// Whether an arm is on the created route and makes inline objects
/// (`ArmRoute::Created` with `Shows::Object`).
pub(crate) fn created_object(t: &Tables, arm: ArmId) -> bool {
    t.arms.get(arm.index()).is_some_and(ArmRow::is_created_object)
}

/// Whether an arm is on the created route and places a component instance
/// in its parent (`ArmRoute::Created` with `Shows::Component`).
pub(crate) fn placed(t: &Tables, arm: ArmId) -> bool {
    t.arms.get(arm.index()).is_some_and(ArmRow::is_placed)
}

/// The id of an element's first object while its content is made: its
/// instance's, or its arm's while the arm shows. The plan says whose
/// content it is and the ids taken before it there
/// ([`Plan::instance_place`], [`Plan::element_place`]).
pub(crate) fn element_id(plan: &Plan, state: &ComponentView, element: ElementId) -> Option<u64> {
    if let Some(before) = plan.instance_place(element) {
        return state.made_with?.checked_add(before);
    }
    let t = plan.tables();
    let (arm, before) = plan.element_place(element)?;
    let region = t.arms.get(arm.index())?.region;
    let row = t.regions.get(region.index())?;
    let k = region_index(t, row.component, region)?;
    let position = arm.0.checked_sub(row.arms.start)?;
    if state.showing.get(k).copied().flatten() != Some(position) {
        return None;
    }
    state.made.get(k).copied().flatten()?.checked_add(before)
}

/// A region's place among its component's regions.
fn region_index(t: &Tables, component: ComponentId, region: RegionId) -> Option<usize> {
    let row = t.components.get(component.index())?;
    let offset = region.0.checked_sub(row.regions.start)?;
    (offset < row.regions.len).then_some(offset as usize)
}

/// How a write names `object` of the instance at `start` in `tree`: by its
/// id while it is made and its content shows, or by the scene file's object
/// when the instance owns an artboard. `ObjectId(0)` of a placed instance
/// resolves through its parent's holder for the placing region, iteratively
/// up to `MAX_VIEW_DEPTH + 1` steps. `None` for a made object whose content
/// is not made, or a non-zero file object on a placed instance.
pub(crate) fn object_ref(
    plan: &Plan,
    tree: &Tree,
    start: Option<u32>,
    mut object: ObjectId,
    budget: &mut Budget,
) -> Result<Option<ObjectRef>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let max_depth = plan.limits().max_view_depth as usize;
    let mut cur = start;
    for _ in 0..=max_depth {
        budget.spend(1, 0).map_err(view_fault)?;
        let Some(component) = tree.component(cur) else { return Ok(None) };
        let Some(state) = tree.state(cur) else { return Ok(None) };
        if let Some((element, position)) = plan.made_object(component, object) {
            return Ok(element_id(plan, state, element)
                .and_then(|first| first.checked_add(u64::from(position)))
                .map(ObjectRef::Id));
        }
        if !tree.is_placed(t, cur) {
            return Ok(Some(ObjectRef::File(object)));
        }
        if object != ObjectId(0) {
            return Ok(None);
        }
        let Some((parent, step)) = tree.parent_step(cur) else {
            return Ok(None);
        };
        let Some(region) = t.regions.get(step.region.index()) else {
            return Ok(None);
        };
        object = region.object;
        cur = parent;
    }
    Err(Fault::mismatch())
}

/// What a seat belongs to: the content of a region's created arms, by the
/// region's place among its component's regions, or a root element made
/// with the instance.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Seated {
    Region(usize),
    Element(ElementId),
}

/// One kind of seated place under a holder that the `after` walk inspects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// A root element made with the instance (`ElementAt::Instance`).
    Element(ElementId),
    /// A region showing a created arm of inline content (`Shows::Object`),
    /// by the region's position among its component's regions.
    Arm(usize),
    /// A region showing a created arm that places a component instance
    /// (`Shows::Component`), by the region's id and the showing arm's
    /// position.
    Placed(RegionId, u32),
    /// A placed `for` region with one or more live rows, by its region id.
    For(RegionId),
    /// One already-resolved placed child instance node (expanded from `For`).
    Node(u32),
}

/// One frame of the iterative `after` descent into placed instances.
struct Frame {
    node: Option<u32>,
    /// Candidate places sorted by ascending `seat.order`, so `pop` yields
    /// the nearest earlier place first.
    places: Vec<(u32, Place)>,
}

/// Collect seated places under `holder` in `node`, optionally filtered to
/// one static sibling (`after_filter`) and orders strictly below
/// `limit_order`, sorted by ascending `seat.order`. Charged to `budget`.
fn collect_places(
    plan: &Plan,
    tree: &Tree,
    node: Option<u32>,
    holder: ObjectId,
    after_filter: Option<Option<ObjectId>>,
    limit_order: Option<u32>,
    budget: &mut Budget,
) -> Result<Vec<(u32, Place)>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let component = tree.component(node).ok_or_else(Fault::mismatch)?;
    let state = tree.state(node).ok_or_else(Fault::mismatch)?;
    let comp_row = t.components.get(component.index()).ok_or_else(Fault::mismatch)?;
    let regions = t.regions_of(component).ok_or_else(Fault::mismatch)?;
    budget.spend(seat_cost(plan, component).max(1), 0).map_err(view_fault)?;

    let mut places: Vec<(u32, Place)> = Vec::new();
    let matches_filter = |other: Seat| -> bool {
        if after_filter.is_some_and(|want| other.after != want) {
            return false;
        }
        if limit_order.is_some_and(|limit| other.order >= limit) {
            return false;
        }
        true
    };

    for (j, region) in regions.iter().enumerate() {
        let Some(other_seat) = region.seat else { continue };
        if region.object != holder || !matches_filter(other_seat) {
            continue;
        }
        if region.kind == RegionKind::For {
            if state.showing.get(j).copied().flatten().unwrap_or(0) > 0
                && region.arms.nth(0).is_some_and(|arm_id| placed(t, arm_id))
            {
                let region_id = RegionId(comp_row.regions.start.saturating_add(u32::try_from(j).unwrap_or(u32::MAX)));
                places.push((other_seat.order, Place::For(region_id)));
            }
            continue;
        }
        let Some(arm_pos) = state.showing.get(j).copied().flatten() else {
            continue;
        };
        if region.kind == RegionKind::Children {
            let region_id = RegionId(comp_row.regions.start.saturating_add(u32::try_from(j).unwrap_or(u32::MAX)));
            places.push((other_seat.order, Place::Placed(region_id, arm_pos)));
            continue;
        }
        let Some(arm_id) = region.arms.nth(arm_pos) else {
            continue;
        };
        if created_object(t, arm_id) {
            if state.made.get(j).copied().flatten().is_some() {
                places.push((other_seat.order, Place::Arm(j)));
            }
        } else if placed(t, arm_id) {
            let region_id = RegionId(comp_row.regions.start.saturating_add(u32::try_from(j).unwrap_or(u32::MAX)));
            places.push((other_seat.order, Place::Placed(region_id, arm_pos)));
        }
    }

    if state.made_with.is_some() {
        for element in plan.instance_content(component) {
            if let Some(ElementAt::Instance { holder: other, seat: other_seat }) = t.elements.get(element.index()).map(|row| row.at)
                && other == holder
                && matches_filter(other_seat)
            {
                places.push((other_seat.order, Place::Element(*element)));
            }
        }
    }

    let count = u32::try_from(places.len()).unwrap_or(u32::MAX);
    let log = u32::BITS.saturating_sub(count.leading_zeros()).saturating_add(1);
    budget.spend(count.saturating_mul(log), 0).map_err(view_fault)?;
    primer_plan::compact_sort::sort_by_key(&mut places, |(order, _)| *order);
    Ok(places)
}

/// The last present object among earlier places under `holder` in
/// `start_node`, walking nearest first and descending iteratively into
/// placed instances (bounded by `MAX_VIEW_DEPTH`).
#[allow(clippy::too_many_arguments)]
fn last_before(
    plan: &Plan,
    tree: &Tree,
    start_node: Option<u32>,
    holder: ObjectId,
    after_filter: Option<Option<ObjectId>>,
    limit_order: Option<u32>,
    for_create: bool,
    budget: &mut Budget,
) -> Result<Option<u64>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let initial = collect_places(plan, tree, start_node, holder, after_filter, limit_order, budget)?;
    if initial.is_empty() {
        return Ok(None);
    }
    let mut frames: Vec<Frame> = vec![Frame { node: start_node, places: initial }];
    while let Some(frame) = frames.last_mut() {
        budget.spend(1, 0).map_err(view_fault)?;
        let Some((_, place)) = frame.places.pop() else {
            frames.pop();
            continue;
        };
        let here = frame.node;
        match place {
            Place::Element(element) => {
                let state = tree.state(here).ok_or_else(Fault::mismatch)?;
                let id = state
                    .made_with
                    .and_then(|base| plan.instance_place(element).and_then(|before| base.checked_add(before)))
                    .ok_or_else(Fault::mismatch)?;
                return Ok(Some(id));
            }
            Place::Arm(j) => {
                let component = tree.component(here).ok_or_else(Fault::mismatch)?;
                let state = tree.state(here).ok_or_else(Fault::mismatch)?;
                let region = t.regions_of(component).and_then(|r| r.get(j)).ok_or_else(Fault::mismatch)?;
                let arm_pos = state.showing.get(j).copied().flatten().ok_or_else(Fault::mismatch)?;
                let arm = region.arms.nth(arm_pos).ok_or_else(Fault::mismatch)?;
                let base = state.made.get(j).copied().flatten().ok_or_else(Fault::mismatch)?;
                let id = base.checked_add(plan.arm_last_root(arm)).ok_or_else(Fault::mismatch)?;
                return Ok(Some(id));
            }
            Place::Placed(region_id, arm_pos) => {
                if for_create
                    && let Some(stable) = tree.reordered_for_anchor(here, region_id, budget)?
                {
                    match stable {
                        Some(ObjectRef::Id(id)) => return Ok(Some(id)),
                        Some(ObjectRef::File(_)) | None => continue,
                    }
                }
                if frames.len() > plan.limits().max_view_depth as usize {
                    return Err(Fault::mismatch());
                }
                let Some(child) = tree.child_for(here, region_id, arm_pos, budget)? else {
                    continue;
                };
                let child_places = collect_places(plan, tree, Some(child), ObjectId(0), None, None, budget)?;
                if !child_places.is_empty() {
                    frames.push(Frame {
                        node: Some(child),
                        places: child_places,
                    });
                }
            }
            Place::For(region_id) => {
                if for_create
                    && let Some(stable) = tree.reordered_for_anchor(here, region_id, budget)?
                {
                    match stable {
                        Some(ObjectRef::Id(id)) => return Ok(Some(id)),
                        Some(ObjectRef::File(_)) | None => continue,
                    }
                }
                let rows = tree.children_of_region(here, region_id, budget)?;
                // Push in ascending order so `frame.places.pop()` visits the
                // last row first without increasing frame depth.
                if let Some(current) = frames.last_mut() {
                    current.places.extend(rows.into_iter().map(|row| (0, Place::Node(row))));
                }
            }
            Place::Node(child) => {
                if frames.len() > plan.limits().max_view_depth as usize {
                    return Err(Fault::mismatch());
                }
                let child_places = collect_places(plan, tree, Some(child), ObjectId(0), None, None, budget)?;
                if !child_places.is_empty() {
                    frames.push(Frame {
                        node: Some(child),
                        places: child_places,
                    });
                }
            }
        }
    }
    Ok(None)
}

/// The last live top-level box id of placed instance `node` (`ObjectId(0)`),
/// if any.
pub(crate) fn last_top_root(plan: &Plan, tree: &Tree, node: u32, budget: &mut Budget) -> Result<Option<u64>, Fault> {
    last_before(plan, tree, Some(node), ObjectId(0), None, None, false, budget)
}

/// Every live top-level box id of placed instance `node` (`ObjectId(0)`), in
/// final child order, descending iteratively into nested placed instances and
/// placed `for` rows (bounded by `MAX_VIEW_DEPTH` and charged to `budget`).
pub(crate) fn live_top_roots(plan: &Plan, tree: &Tree, node: u32, budget: &mut Budget) -> Result<Vec<u64>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let mut initial = collect_places(plan, tree, Some(node), ObjectId(0), None, None, budget)?;
    if initial.is_empty() {
        return Ok(Vec::new());
    }
    // Reverse so `pop()` visits earliest `seat.order` first.
    initial.reverse();
    let mut out = Vec::new();
    let mut frames: Vec<Frame> = vec![Frame {
        node: Some(node),
        places: initial,
    }];
    while let Some(frame) = frames.last_mut() {
        budget.spend(1, 0).map_err(view_fault)?;
        let Some((_, place)) = frame.places.pop() else {
            frames.pop();
            continue;
        };
        let here = frame.node;
        match place {
            Place::Element(element) => {
                let state = tree.state(here).ok_or_else(Fault::mismatch)?;
                let id = state
                    .made_with
                    .and_then(|base| plan.instance_place(element).and_then(|before| base.checked_add(before)))
                    .ok_or_else(Fault::mismatch)?;
                out.push(id);
            }
            Place::Arm(j) => {
                let component = tree.component(here).ok_or_else(Fault::mismatch)?;
                let state = tree.state(here).ok_or_else(Fault::mismatch)?;
                let region = t.regions_of(component).and_then(|r| r.get(j)).ok_or_else(Fault::mismatch)?;
                let arm_pos = state.showing.get(j).copied().flatten().ok_or_else(Fault::mismatch)?;
                let arm = region.arms.nth(arm_pos).ok_or_else(Fault::mismatch)?;
                let base = state.made.get(j).copied().flatten().ok_or_else(Fault::mismatch)?;
                for element in plan.arm_content(arm) {
                    if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_))) {
                        let id = plan
                            .element_place(*element)
                            .and_then(|(_, before)| base.checked_add(before))
                            .ok_or_else(Fault::mismatch)?;
                        out.push(id);
                    }
                }
            }
            Place::Placed(region_id, arm_pos) => {
                if frames.len() > plan.limits().max_view_depth as usize {
                    return Err(Fault::mismatch());
                }
                let Some(child) = tree.child_for(here, region_id, arm_pos, budget)? else {
                    continue;
                };
                let mut child_places = collect_places(plan, tree, Some(child), ObjectId(0), None, None, budget)?;
                if !child_places.is_empty() {
                    child_places.reverse();
                    frames.push(Frame {
                        node: Some(child),
                        places: child_places,
                    });
                }
            }
            Place::For(region_id) => {
                let rows = tree.children_of_region(here, region_id, budget)?;
                // Push in reverse so `frame.places.pop()` visits rows in ascending order.
                if let Some(current) = frames.last_mut() {
                    current.places.extend(rows.into_iter().rev().map(|row| (0, Place::Node(row))));
                }
            }
            Place::Node(child) => {
                if frames.len() > plan.limits().max_view_depth as usize {
                    return Err(Fault::mismatch());
                }
                let mut child_places = collect_places(plan, tree, Some(child), ObjectId(0), None, None, budget)?;
                if !child_places.is_empty() {
                    child_places.reverse();
                    frames.push(Frame {
                        node: Some(child),
                        places: child_places,
                    });
                }
            }
        }
    }
    Ok(out)
}

/// The one place that says what made content comes after among its
/// holder's children: the nearest earlier sibling present. Walks earlier
/// places under the same holder nearest first: an element made with the
/// instance gives its first object; a region with a created inline arm
/// showing gives its content's last root; a placed component region gives
/// the last present top-level object of its instance by this same walk.
/// With none found, falls back to the seat's static sibling (resolved by
/// [`object_ref`]); when that is none at the top (`ObjectId(0)`) of a
/// placed instance, continues in the parent before the placing region's
/// seat. Iterative, bounded by `MAX_VIEW_DEPTH`, and charged to `budget`.
pub(crate) fn after_for_create(
    plan: &Plan,
    tree: &Tree,
    start: Option<u32>,
    seated: Seated,
    budget: &mut Budget,
) -> Result<Option<ObjectRef>, Fault> {
    after_impl(plan, tree, start, seated, true, budget)
}

pub(crate) fn after_for_move(
    plan: &Plan,
    tree: &Tree,
    start: Option<u32>,
    seated: Seated,
    budget: &mut Budget,
) -> Result<Option<ObjectRef>, Fault> {
    after_impl(plan, tree, start, seated, false, budget)
}

fn after_impl(
    plan: &Plan,
    tree: &Tree,
    start: Option<u32>,
    seated: Seated,
    for_create: bool,
    budget: &mut Budget,
) -> Result<Option<ObjectRef>, Fault> {
    let t = plan.tables();
    let start_component = tree.component(start).ok_or_else(Fault::mismatch)?;
    let (mut holder, mut seat) = match seated {
        Seated::Region(k) => {
            let Some(region) = t.regions_of(start_component).and_then(|regions| regions.get(k)) else {
                return Ok(None);
            };
            let Some(seat) = region.seat else { return Ok(None) };
            (region.object, seat)
        }
        Seated::Element(element) => match t.elements.get(element.index()).map(|row| row.at) {
            Some(ElementAt::Instance { holder, seat }) => (holder, seat),
            _ => return Ok(None),
        },
    };
    let mut cur = start;
    // When creating a new top-level root inside a moved `for` row, seat it at
    // the row's new stable anchor so it lands in final order during Step 2
    // (`Create`) without ever needing `MoveId` (which the engine refuses for
    // objects created in the same batch).
    if for_create
        && holder == ObjectId(0)
        && let Some(anchor) = tree.moved_for_anchor(t, cur)
    {
        return Ok(anchor);
    }
    let max_depth = plan.limits().max_view_depth as usize;
    for _ in 0..=max_depth {
        if let Some(id) = last_before(plan, tree, cur, holder, Some(seat.after), Some(seat.order), for_create, budget)? {
            return Ok(Some(ObjectRef::Id(id)));
        }
        if let Some(sibling) = seat.after {
            return object_ref(plan, tree, cur, sibling, budget);
        }
        if holder == ObjectId(0) && tree.is_placed(t, cur) {
            let Some((parent, step)) = tree.parent_step(cur) else {
                return Ok(None);
            };
            if matches!(step.key, Key::Row(_)) {
                let region_id = step.region;
                if for_create
                    && let Some(anchor) = tree.placed_for_anchor(parent, region_id)
                {
                    return Ok(anchor);
                }
                if let Some(cur_idx) = cur {
                    let prev_rows = tree.rows_before_in_region(parent, region_id, cur_idx, budget)?;
                    for row in prev_rows.into_iter().rev() {
                        if let Some(id) = last_top_root(plan, tree, row, budget)? {
                            return Ok(Some(ObjectRef::Id(id)));
                        }
                    }
                }
            }
            let Some(region) = t.regions.get(step.region.index()) else {
                return Ok(None);
            };
            let Some(parent_seat) = region.seat else {
                return Ok(None);
            };
            cur = parent;
            holder = region.object;
            seat = parent_seat;
            continue;
        }
        return Ok(None);
    }
    Err(Fault::mismatch())
}

/// What one place scan walks: the component's regions and the content made
/// with its instance.
fn seat_cost(plan: &Plan, component: ComponentId) -> u32 {
    let regions = plan.tables().regions_of(component).map_or(0, <[RegionRow]>::len);
    let instance = plan.instance_content(component).len();
    u32::try_from(regions.saturating_add(instance)).unwrap_or(u32::MAX)
}

/// The order seated regions of a component are worked out in: outer arms
/// before inner arms (`arm_depth`), then by holder (its first region
/// first), then by seat order within one holder, so an earlier sibling is
/// worked out before one seated after it can name it.
pub(crate) fn region_order(plan: &Plan, component: ComponentId, regions: &[RegionRow], k: usize) -> (u32, usize, u32, usize) {
    let Some(region) = regions.get(k) else { return (0, k, 0, k) };
    let start = plan.tables().components.get(component.index()).map_or(0, |row| row.regions.start);
    let mut depth: u32 = 0;
    let mut current = RegionId(start.saturating_add(u32::try_from(k).unwrap_or(u32::MAX)));
    let mut steps = regions.len();
    while let Some(at) = plan.region_under(current) {
        let Some(left) = steps.checked_sub(1) else { break };
        steps = left;
        depth = depth.saturating_add(1);
        current = RegionId(start.saturating_add(at.region));
    }
    let group = regions.iter().position(|other| other.object == region.object).unwrap_or(k);
    (depth, group, region.seat.map_or(0, |seat| seat.order), k)
}

/// Everything showing inline created arm `arm` of region `k` of `owner`
/// writes, its ids taken from `tree.next_id`: one `Create` for each object
/// of its content, then one `SetId` for each constant not overridden by a
/// placing arm (when `arm` sits at `ObjectId(0)` of a placed instance), then
/// one `SetId` for each `site_constants` row of that placing arm naming this
/// arm's root. The content's first id is kept in `state.made[k]`. Past the
/// counter's last id, the fault that ends the Experience
/// (`TripKind::IdsRanOut`).
pub(crate) fn show(
    plan: &Plan,
    tree: &mut Tree,
    owner: Option<u32>,
    k: usize,
    arm: ArmId,
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let component = tree.component(owner).ok_or_else(Fault::mismatch)?;
    let elements = plan.arm_content(arm);
    let root = elements.first().copied().ok_or_else(Fault::mismatch)?;
    let size = plan.content_size(arm);
    let base = tree.next_id;
    let next = base.checked_add(size).ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
    let regions = t.regions_of(component).ok_or_else(Fault::mismatch)?;
    let holder = regions.get(k).ok_or_else(Fault::mismatch)?.object;
    let parent = object_ref(plan, tree, owner, holder, budget)?.ok_or_else(Fault::mismatch)?;
    let first_after = after_for_create(plan, tree, owner, Seated::Region(k), budget)?;
    tree.next_id = next;
    if let Some(slot) = tree.state_mut(owner).and_then(|state| state.made.get_mut(k)) {
        *slot = Some(base);
    }
    if holder == ObjectId(0)
        && let Some(last_root) = base.checked_add(plan.arm_last_root(arm))
    {
        tree.advance_moved_for_anchor(t, owner, last_root);
    }
    let placing_arms = if holder == ObjectId(0) {
        tree.placed_arm_chain(plan, owner, budget)?
    } else {
        Vec::new()
    };
    if !placing_arms.is_empty()
        && let Some(child_idx) = owner
    {
        tree.shown_top_arms.push((child_idx, arm));
    }
    let (at, path_cost) = tree.engine_path(owner);
    let at_owned = at.to_vec();
    let ab_owner = tree.artboard_owner(t, owner);
    let first_of = |element: ElementId| plan.element_place(element).filter(|(of, _)| *of == arm).and_then(|(_, before)| base.checked_add(before));
    let mut writes = make(plan, tree, ab_owner, &placing_arms, elements, (base, size), &first_of, &[(root, parent, first_after)], (&at_owned, path_cost), budget)?;
    if !placing_arms.is_empty() {
        let component_roots = plan.instance_roots(component);
        for (idx, &placing) in placing_arms.iter().enumerate() {
            let outer = placing_arms.get(idx.saturating_add(1)..).unwrap_or(&[]);
            let site = t.site_constants_of(placing).ok_or_else(Fault::mismatch)?;
            budget
                .spend(u32::try_from(site.len()).unwrap_or(u32::MAX), 0)
                .map_err(view_fault)?;
            for sc in site {
                if super::view::any_site_overrides(plan, outer, sc.root, sc.position, sc.property, budget).map_err(view_fault)? {
                    continue;
                }
                let root_el = *component_roots.get(sc.root as usize).ok_or_else(Fault::mismatch)?;
                let Some(first) = first_of(root_el) else {
                    continue;
                };
                let id = first
                    .checked_add(u64::from(sc.position))
                    .ok_or_else(Fault::mismatch)?;
                let value = command_value(t, &sc.value, None)?;
                let bytes = command_value_bytes(&value);
                budget
                    .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                    .map_err(view_fault)?;
                writes.push(Write::SetId {
                    at: at_owned.clone(),
                    id,
                    property: sc.property,
                    value,
                });
            }
        }
    }
    if let Some(exit_id) = plan.element_exit(root) {
        let mut def_writes = ensure_exit_def(plan, tree, owner, exit_id, (&at_owned, path_cost), budget)?;
        writes.append(&mut def_writes);
    }
    Ok(writes)
}

/// Everything a fresh instance at `owner` writes for the content made with
/// it, its ids taken from `tree.next_id`: one `Create` for each object,
/// then one `SetId` for each constant not overridden by its placing arm,
/// then one `SetId` for each `site_constants` row of its placing arm, each
/// root in its holder at its seat. The content's first id is kept in
/// `state.made_with`. Nothing for a component with no such content. Past
/// the counter's last id, the fault that ends the Experience
/// (`TripKind::IdsRanOut`).
pub(crate) fn start(
    plan: &Plan,
    tree: &mut Tree,
    owner: Option<u32>,
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let component = tree.component(owner).ok_or_else(Fault::mismatch)?;
    let elements = plan.instance_content(component);
    if elements.is_empty() {
        return Ok(Vec::new());
    }
    let size = plan.instance_size(component);
    let base = tree.next_id;
    let next = base.checked_add(size).ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
    tree.next_id = next;
    if let Some(state) = tree.state_mut(owner) {
        state.made_with = Some(base);
    }
    // Each root in its holder after the sibling its seat finds: the plan
    // lists an instance's roots in one holder in seat order, each after an
    // object the file holds or a root before it, so each is made after the
    // one it follows. When no region is showing yet (the normal fresh mount),
    // track the last root per `(holder, seat.after)` so mounting N sibling
    // roots stays O(N) instead of O(N^2 log N).
    let regions_empty = tree.state(owner).is_some_and(|s| s.showing.iter().all(Option::is_none));
    let mut last_root_by_group: primer_plan::compact_map::EncodedMap<(ObjectId, Option<ObjectId>), (u32, u64)> =
        primer_plan::compact_map::EncodedMap::new();
    let mut roots = Vec::new();
    for element in elements {
        let Some(ElementAt::Instance { holder, seat }) = t.elements.get(element.index()).map(|row| row.at) else {
            continue;
        };
        let parent = object_ref(plan, tree, owner, holder, budget)?.ok_or_else(Fault::mismatch)?;
        let root_id = plan.instance_place(*element).and_then(|before| base.checked_add(before));
        let first_after = if regions_empty
            && let Some(&(prev_order, prev_root_id)) = last_root_by_group.get(&(holder, seat.after))
            && seat.order > prev_order
        {
            budget.spend(1, 0).map_err(view_fault)?;
            Some(ObjectRef::Id(prev_root_id))
        } else {
            after_for_create(plan, tree, owner, Seated::Element(*element), budget)?
        };
        if regions_empty && let Some(id) = root_id {
            last_root_by_group.insert((holder, seat.after), (seat.order, id));
        }
        if holder == ObjectId(0)
            && let Some(root_id) = root_id
        {
            tree.advance_moved_for_anchor(t, owner, root_id);
        }
        roots.push((*element, parent, first_after));
    }
    let placing_arms = tree.placed_arm_chain(plan, owner, budget)?;
    let (at, path_cost) = tree.engine_path(owner);
    let at_owned = at.to_vec();
    let ab_owner = tree.artboard_owner(t, owner);
    let first_of = |element: ElementId| plan.instance_place(element).and_then(|before| base.checked_add(before));
    let mut writes = make(plan, tree, ab_owner, &placing_arms, elements, (base, size), &first_of, &roots, (&at_owned, path_cost), budget)?;
    if !placing_arms.is_empty() {
        let component_roots = plan.instance_roots(component);
        for (idx, &arm) in placing_arms.iter().enumerate() {
            let outer = placing_arms.get(idx.saturating_add(1)..).unwrap_or(&[]);
            let site = t.site_constants_of(arm).ok_or_else(Fault::mismatch)?;
            budget
                .spend(u32::try_from(site.len()).unwrap_or(u32::MAX), 0)
                .map_err(view_fault)?;
            for sc in site {
                if super::view::any_site_overrides(plan, outer, sc.root, sc.position, sc.property, budget).map_err(view_fault)? {
                    continue;
                }
                let root_el = *component_roots.get(sc.root as usize).ok_or_else(Fault::mismatch)?;
                let Some(first) = first_of(root_el) else {
                    continue;
                };
                let id = first
                    .checked_add(u64::from(sc.position))
                    .ok_or_else(Fault::mismatch)?;
                let value = command_value(t, &sc.value, None)?;
                let bytes = command_value_bytes(&value);
                budget
                    .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                    .map_err(view_fault)?;
                writes.push(Write::SetId {
                    at: at_owned.clone(),
                    id,
                    property: sc.property,
                    value,
                });
            }
        }
    }
    for (root_el, ..) in &roots {
        if let Some(exit_id) = plan.element_exit(*root_el) {
            let mut def_writes = ensure_exit_def(plan, tree, owner, exit_id, (&at_owned, path_cost), budget)?;
            writes.append(&mut def_writes);
        }
    }
    Ok(writes)
}

/// Ensure the exit animation definition `exit_id` exists on `owner`'s artboard
/// owner. On first creation, allocates ids from `tree.next_id`, emits
/// parentless `Create` and `SetId` writes for the definition's objects, and
/// caches `(exit_id, definition_id)` on the artboard owner's `ComponentView`
/// so repeated toggles reuse it.
fn ensure_exit_def(
    plan: &Plan,
    tree: &mut Tree,
    owner: Option<u32>,
    exit_id: ExitAnimationId,
    (at, path_cost): (&[Step], u32),
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let ab_owner = tree.artboard_owner(t, owner);
    if let Some(state) = tree.state(ab_owner) {
        budget
            .spend(u32::try_from(state.exit_defs.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
            .map_err(view_fault)?;
        if state.exit_defs.iter().any(|(id, _)| *id == exit_id) {
            return Ok(Vec::new());
        }
    }
    let exit_row = t.exit_animations.get(exit_id.index()).ok_or_else(Fault::mismatch)?;
    let objects = t.exit_objects_of(exit_id).ok_or_else(Fault::mismatch)?;
    let count = u64::from(exit_row.objects.len);
    let def_base = tree.next_id;
    let next = def_base.checked_add(count).ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
    tree.next_id = next;
    let def_id = def_base.checked_add(u64::from(exit_row.definition)).ok_or_else(Fault::mismatch)?;
    let mut creates = Vec::with_capacity(objects.len());
    let mut sets = Vec::new();
    for (position, obj) in (0u32..).zip(objects) {
        budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
        let id = def_base.saturating_add(u64::from(position));
        creates.push(Write::Create {
            at: at.to_vec(),
            id,
            kind: obj.kind,
            parent: None,
            after: None,
        });
        let row_number = exit_row.objects.start.saturating_add(position);
        for constant in t.exit_constants_of(row_number).ok_or_else(Fault::mismatch)? {
            let value = command_value(t, &constant.value, Some((def_base, &[])))?;
            let bytes = command_value_bytes(&value);
            budget
                .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                .map_err(view_fault)?;
            sets.push(Write::SetId {
                at: at.to_vec(),
                id,
                property: constant.property,
                value,
            });
        }
    }
    if let Some(state) = tree.state_mut(ab_owner) {
        let pos = state.exit_defs.binary_search_by_key(&exit_id, |(id, _)| *id).unwrap_or_else(|p| p);
        state.exit_defs.insert(pos, (exit_id, def_id));
    }
    creates.append(&mut sets);
    Ok(creates)
}

/// `PropertyTransition.endEvent` (fork-band schema key 60051, string).
const PROP_PROP_TRANSITION_END_EVENT: u16 = 60051;

/// Build the [`DropExit`] for dropping an inline created arm `arm` whose
/// content started at `first`, using the artboard owner's cached `exit_defs`.
pub(crate) fn drop_exit_for_arm(
    plan: &Plan,
    arm: ArmId,
    first: u64,
    exit_defs: &[(ExitAnimationId, u64)],
    budget: &mut Budget,
) -> Result<Option<DropExit>, Fault> {
    let Some(root) = plan.arm_content(arm).first().copied() else {
        return Ok(None);
    };
    drop_exit_for_element(
        plan,
        root,
        &|element| plan.element_place(element).filter(|(of, _)| *of == arm).and_then(|(_, before)| first.checked_add(before)),
        exit_defs,
        budget,
    )
}

/// Build the [`DropExit`] for dropping a root `element` whose subtree objects
/// resolve through `first_of`, using the artboard owner's cached `exit_defs`.
fn drop_exit_for_element(
    plan: &Plan,
    element: ElementId,
    first_of: &dyn Fn(ElementId) -> Option<u64>,
    exit_defs: &[(ExitAnimationId, u64)],
    budget: &mut Budget,
) -> Result<Option<DropExit>, Fault> {
    let Some(exit_id) = plan.element_exit(element) else {
        return Ok(None);
    };
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    budget
        .spend(u32::try_from(exit_defs.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
        .map_err(view_fault)?;
    let Some(definition) = exit_defs.iter().find(|(id, _)| *id == exit_id).map(|(_, def)| *def) else {
        return Ok(None);
    };
    let targets_rows = plan.tables().exit_targets_of(exit_id).ok_or_else(Fault::mismatch)?;
    budget
        .spend(u32::try_from(targets_rows.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
        .map_err(view_fault)?;
    let mut targets = Vec::with_capacity(targets_rows.len());
    for row in targets_rows {
        let base = first_of(row.element).ok_or_else(Fault::mismatch)?;
        let id = base.checked_add(u64::from(row.position)).ok_or_else(Fault::mismatch)?;
        targets.push(id);
    }
    Ok(Some(DropExit { definition, targets }))
}

/// Convert one `EngineValue` from the plan into a `CommandValue`. `first` is
/// the element's first object id (plus any cached parentless definition ids by
/// local position) when `EngineValue::Object` is allowed, or `None` for a
/// `site_constants` row where `EngineValue::Object` is refused.
fn command_value(t: &Tables, value: &EngineValue, first: Option<(u64, &[Option<u64>])>) -> Result<CommandValue, Fault> {
    match value {
        EngineValue::Number(n) => Ok(CommandValue::Number(*n)),
        EngineValue::Unsigned(n) => Ok(CommandValue::Unsigned(*n)),
        EngineValue::Bool(b) => Ok(CommandValue::Bool(*b)),
        EngineValue::Color(c) => Ok(CommandValue::Color(*c)),
        EngineValue::Text(s) => Ok(CommandValue::Text(t.string(*s).ok_or_else(Fault::mismatch)?.to_owned())),
        EngineValue::Asset(s) => Ok(CommandValue::Asset(t.string(*s).ok_or_else(Fault::mismatch)?.to_owned())),
        EngineValue::Bytes(bytes) => Ok(CommandValue::Bytes(bytes.clone())),
        EngineValue::Object(at) => {
            let Some((base, parentless)) = first else {
                return Err(Fault::mismatch());
            };
            let resolved = parentless
                .get(*at as usize)
                .copied()
                .flatten()
                .or_else(|| base.checked_add(u64::from(*at)))
                .ok_or_else(Fault::mismatch)?;
            Ok(CommandValue::Id(resolved))
        }
    }
}

fn command_value_bytes(value: &CommandValue) -> usize {
    match value {
        CommandValue::Text(text) | CommandValue::Asset(text) => text.len(),
        CommandValue::Bytes(bytes) => bytes.len(),
        _ => 0,
    }
}

/// The writes that make `elements`, whose objects take the `size` ids from
/// `base` up, each element's first id `first_of` it: one `Create` for each
/// object (reusing any already-created parentless trailing definition object
/// cached on `ab_owner` so repeated arm toggles and placed mounts never leak
/// interpolators), then one `SetId` for each constant not overridden by
/// `placing_arm`. Each root is made in the parent and after the sibling
/// `roots` gives it, the roots in the order of `elements`; every other
/// element under the object of one before it.
#[allow(clippy::too_many_arguments)]
fn make(
    plan: &Plan,
    tree: &mut Tree,
    ab_owner: Option<u32>,
    placing_arms: &[ArmId],
    elements: &[ElementId],
    (base, size): (u64, u64),
    first_of: &dyn Fn(ElementId) -> Option<u64>,
    roots: &[(ElementId, ObjectRef, Option<ObjectRef>)],
    (at, path_cost): (&[Step], u32),
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    // The last child made so far under each object of the content, by its
    // id less `base`.
    let mut last: Vec<Option<u64>> = vec![None; usize::try_from(size).unwrap_or(usize::MAX).min(t.element_objects.len())];
    let mut roots = roots.iter();
    let mut creates = Vec::new();
    let mut sets = Vec::new();
    for element in elements {
        let row = t.elements.get(element.index()).ok_or_else(Fault::mismatch)?;
        let first = first_of(*element).ok_or_else(Fault::mismatch)?;
        let rows = t.element_objects_of(*element).ok_or_else(Fault::mismatch)?;
        let root_idx = (!placing_arms.is_empty()).then(|| plan.instance_root_index(*element)).flatten();
        let root = match row.at {
            ElementAt::Arm(_) | ElementAt::Instance { .. } => match roots.next() {
                Some((root, parent, after)) if root == element => Some((*parent, *after)),
                _ => return Err(Fault::mismatch()),
            },
            ElementAt::Under { .. } => None,
        };
        // Resolve or register parentless trailing definition objects
        // (`position > 0 && parent.is_none()`, e.g., transition interpolators)
        // on the artboard owner so each distinct definition is created at most
        // once per artboard instance.
        let mut parentless_ids: Vec<Option<u64>> = vec![None; rows.len()];
        let mut skip_create: Vec<bool> = vec![false; rows.len()];
        for (position, object) in (0u32..).zip(rows) {
            if position > 0 && object.parent.is_none() {
                let def_key = ElementObjectId(row.objects.start.saturating_add(position));
                let ab_state = tree.state_mut(ab_owner).ok_or_else(Fault::mismatch)?;
                budget
                    .spend(u32::try_from(ab_state.shared_defs.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
                    .map_err(view_fault)?;
                let pos_idx = position as usize;
                match ab_state.shared_defs.binary_search_by_key(&def_key, |(k, _)| *k) {
                    Ok(found) => {
                        let cached_id = ab_state.shared_defs.get(found).ok_or_else(Fault::mismatch)?.1;
                        if let Some(slot) = parentless_ids.get_mut(pos_idx) {
                            *slot = Some(cached_id);
                        }
                        if let Some(slot) = skip_create.get_mut(pos_idx) {
                            *slot = true;
                        }
                    }
                    Err(insert_at) => {
                        let id = first.saturating_add(u64::from(position));
                        ab_state.shared_defs.insert(insert_at, (def_key, id));
                        if let Some(slot) = parentless_ids.get_mut(pos_idx) {
                            *slot = Some(id);
                        }
                    }
                }
            }
        }
        for (position, object) in (0u32..).zip(rows) {
            if skip_create.get(position as usize).copied().unwrap_or(false) {
                continue;
            }
            budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
            let id = first.saturating_add(u64::from(position));
            let (parent, after) = match (position, object.parent, row.at, root) {
                (0, None, _, Some((parent, after))) => (Some(parent), after),
                (0, None, ElementAt::Under { element, position }, None) => {
                    let above = first_of(element).ok_or_else(Fault::mismatch)?.saturating_add(u64::from(position));
                    (Some(ObjectRef::Id(above)), slot(&mut last, base, above, id))
                }
                (pos, None, _, _) if pos > 0 => (None, None),
                (_, Some(parent), ..) if parent < position => {
                    let above = first.saturating_add(u64::from(parent));
                    (Some(ObjectRef::Id(above)), slot(&mut last, base, above, id))
                }
                _ => return Err(Fault::mismatch()),
            };
            creates.push(Write::Create {
                at: at.to_vec(),
                id,
                kind: object.kind,
                parent,
                after,
            });
            let row_number = row.objects.start.saturating_add(position);
            for constant in t.constants_of(row_number).ok_or_else(Fault::mismatch)? {
                if let Some(root_idx) = root_idx
                    && super::view::any_site_overrides(plan, placing_arms, root_idx, position, constant.property, budget).map_err(view_fault)?
                {
                    continue;
                }
                let mut value = command_value(t, &constant.value, Some((first, &parentless_ids)))?;
                if constant.property == PROP_PROP_TRANSITION_END_EVENT
                    && let CommandValue::Text(orig) = value
                {
                    value = CommandValue::Text(format!("#t {first} {orig}"));
                }
                let bytes = command_value_bytes(&value);
                budget
                    .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                    .map_err(view_fault)?;
                sets.push(Write::SetId {
                    at: at.to_vec(),
                    id,
                    property: constant.property,
                    value,
                });
            }
        }
    }
    creates.append(&mut sets);
    Ok(creates)
}

/// The engine's `after` for an object made under `parent`, an object of
/// the same content made earlier in this batch: the last child made under
/// it so far, which `child` now is.
fn slot(last: &mut [Option<u64>], base: u64, parent: u64, child: u64) -> Option<ObjectRef> {
    let place = usize::try_from(parent.checked_sub(base)?).ok()?;
    let entry = last.get_mut(place)?;
    let before = entry.replace(child);
    before.map(ObjectRef::Id)
}

/// The drops an instance of `component` in `state` writes when it ends
/// while its place or engine occurrence, at `at`, lives on: one for each
/// root made with it, and one for each created inline arm it shows in a
/// non-made holder (an arm's content made in a made object is dropped with
/// that object). Placed children in non-made holders are walked by the
/// caller ([`crate::view::Bindings::ended`]). Nothing for content it has
/// not made.
pub(crate) fn ended(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    at: &[Step],
    exit_defs: &[(ExitAnimationId, u64)],
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let mut drops = end_follows(state, at);
    drops.extend(end_motions(state, at));
    if let Some(base) = state.made_with {
        let first_of = |element: ElementId| plan.instance_place(element).and_then(|before| base.checked_add(before));
        for element in plan.instance_content(component) {
            if matches!(t.elements.get(element.index()).ok_or_else(Fault::mismatch)?.at, ElementAt::Instance { .. }) {
                let id = first_of(*element).ok_or_else(Fault::mismatch)?;
                let exit = drop_exit_for_element(plan, *element, &first_of, exit_defs, budget)?;
                drops.push(Write::Drop { at: at.to_vec(), id, exit });
            }
        }
    }
    let regions = t.regions_of(component).ok_or_else(Fault::mismatch)?;
    for ((region, made), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
        if let (Some(id), None) = (made, plan.made_object(component, region.object)) {
            let exit = match showing.and_then(|arm| region.arms.nth(arm)) {
                Some(arm_id) => drop_exit_for_arm(plan, arm_id, *id, exit_defs, budget)?,
                None => None,
            };
            drops.push(Write::Drop { at: at.to_vec(), id: *id, exit });
        }
    }
    Ok(drops)
}

/// Drops for a replaced/vacated placed component on a separate `.riv` artboard
/// whose `ElementAt::Instance` roots are kept alive so an active `.riv`
/// `LiveMove` flying element never loses its parent: ends live follow/command
/// motions and drops every live inline created arm (`state.made`) whose holder
/// is either non-made or an `ElementAt::Instance` element (skipping nested arms
/// whose holder is inside an enclosing inline arm that is itself dropped here).
pub(crate) fn ended_keeping_instance_roots(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    at: &[Step],
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let mut drops = end_follows(state, at);
    drops.extend(end_motions(state, at));
    let regions = t.regions_of(component).ok_or_else(Fault::mismatch)?;
    for (region, made) in regions.iter().zip(&state.made) {
        let Some(id) = made else {
            continue;
        };
        let inside_dropped_arm = plan
            .made_object(component, region.object)
            .is_some_and(|(holder_el, _)| plan.element_place(holder_el).is_some());
        if !inside_dropped_arm {
            drops.push(Write::Drop {
                at: at.to_vec(),
                id: *id,
                exit: None,
            });
        }
    }
    Ok(drops)
}

/// `Write::End` for every live follow motion held by `state`, used when its
/// instance ends (including when a placed child's elements are dropped by an
/// enclosing arm's `Drop`).
pub(crate) fn end_follows(state: &ComponentView, at: &[Step]) -> Vec<Write> {
    state
        .follow_motions
        .iter()
        .filter_map(|one| one.map(|(motion, _)| Write::End { at: at.to_vec(), motion }))
        .collect()
}

/// `Write::End` for every live command-route animation/animator motion (and
/// active carry easing motion) held by `state`, used when its instance ends.
pub(crate) fn end_motions(state: &ComponentView, at: &[Step]) -> Vec<Write> {
    let mut writes: Vec<Write> = state
        .live_motions
        .iter()
        .filter_map(|one| one.as_ref().map(|lm| Write::End { at: at.to_vec(), motion: lm.motion }))
        .collect();
    if let Some(carry) = &state.carry_easing
        && carry.motion != 0
    {
        writes.push(Write::End {
            at: at.to_vec(),
            motion: carry.motion,
        });
    }
    writes
}

/// Ensure the parentless interpolator + `LinearAnimation` definition parts for
/// easing carried numeric/color bindings (`tracks`) along `timing`. Reuses the
/// artboard owner's cached interpolators and pooled `LinearAnimation`
/// definitions (`ComponentView::carry_defs`) so repeated carries with matching
/// property deltas and timing allocate zero new parentless definitions.
///
/// Enforces [`MAX_CARRY_DEFS`] as a hard cap on runtime `Motions::definitions`
/// allocations: when the cache is already at [`MAX_CARRY_DEFS`] entries and
/// `tracks` misses the cache, returns `Ok(None)` without emitting any
/// `Write::Create` so the caller snaps cleanly via direct `Write::SetId`.
pub(crate) fn emit_carry_easing_def(
    plan: &Plan,
    tree: &mut Tree,
    owner: Option<u32>,
    tracks: &[CarryTrack],
    timing: TimingHalf,
    budget: &mut Budget,
) -> Result<Option<(u64, Vec<Option<ObjectRef>>, Vec<Write>)>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let ab_owner = tree.artboard_owner(t, owner);
    let (at, path_cost) = {
        let (path, cost) = tree.engine_path(owner);
        (path.to_vec(), cost)
    };
    let duration_ms = timing.duration_ms.max(1);
    let curve_key = CarryCurveKey::from_curve(timing.curve);
    // Group tracks by target object id, preserving first-seen target order,
    // and sort each target's tracks by property so the cache key is canonical.
    let mut target_ids: Vec<u64> = Vec::new();
    let mut grouped: Vec<Vec<&CarryTrack>> = Vec::new();
    for track in tracks {
        budget
            .spend(u32::try_from(target_ids.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
            .map_err(view_fault)?;
        if let Some(slot) = target_ids.iter().position(|&id| id == track.target) {
            if let Some(bucket) = grouped.get_mut(slot) {
                bucket.push(track);
            }
        } else {
            target_ids.push(track.target);
            grouped.push(vec![track]);
        }
    }
    let mut key_tracks: Vec<CarryTrackKey> = Vec::with_capacity(tracks.len());
    for (slot_idx, bucket) in grouped.iter_mut().enumerate() {
        let b_len = u32::try_from(bucket.len()).unwrap_or(u32::MAX);
        let b_log = u32::BITS.saturating_sub(b_len.leading_zeros()).saturating_add(1);
        budget.spend(b_len.saturating_mul(b_log).saturating_add(1), 0).map_err(view_fault)?;
        primer_plan::compact_sort::sort_by_key(bucket, |track| track.property);
        let slot_u32 = u32::try_from(slot_idx).map_err(|_| Fault::mismatch())?;
        for track in bucket.iter() {
            key_tracks.push(CarryTrackKey::from_track(slot_u32, track));
        }
    }
    let def_key = CarryDefKey {
        duration_ms,
        curve: curve_key,
        tracks: key_tracks,
    };
    let targets: Vec<Option<ObjectRef>> = target_ids.into_iter().map(|id| Some(ObjectRef::Id(id))).collect();

    // Check the artboard owner's pooled carry animation definitions first.
    let (cached_interp, cached_anim, cache_full) = {
        let ab_state = tree.state(ab_owner).ok_or_else(Fault::mismatch)?;
        if let Some(cd) = ab_state.carry_defs.as_deref() {
            let n = u32::try_from(cd.animations.len()).unwrap_or(u32::MAX);
            let log = u32::BITS.saturating_sub(n.leading_zeros()).saturating_add(1);
            let k = u32::try_from(def_key.tracks.len()).unwrap_or(u32::MAX).saturating_add(1);
            budget.spend(log.saturating_mul(k), 0).map_err(view_fault)?;
            let interp = cd
                .interpolators
                .binary_search_by_key(&curve_key, |(k, _)| *k)
                .ok()
                .and_then(|idx| cd.interpolators.get(idx).map(|(_, id)| *id));
            let found = cd
                .animations
                .binary_search_by(|(existing, _)| existing.cmp(&def_key))
                .ok()
                .and_then(|idx| cd.animations.get(idx).map(|(_, id)| *id));
            (interp, found, cd.animations.len() >= MAX_CARRY_DEFS)
        } else {
            (None, None, false)
        }
    };
    if let Some(anim_id) = cached_anim {
        return Ok(Some((anim_id, targets, Vec::new())));
    }
    if cache_full {
        return Ok(None);
    }

    // Parts: optional 1 interpolator + 1 LinearAnimation + per target (1 KeyedObject + 3 parts per track).
    let base_parts: u64 = if cached_interp.is_some() { 1 } else { 2 };
    let part_count: u64 = base_parts
        .saturating_add(u64::try_from(grouped.len()).map_err(|_| Fault::mismatch())?)
        .saturating_add(u64::try_from(tracks.len()).map_err(|_| Fault::mismatch())?.saturating_mul(3));
    let base = tree.next_id;
    let next = base
        .checked_add(part_count)
        .ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
    tree.next_id = next;

    let mut next_part = base;
    let mut alloc = || -> Result<u64, Fault> {
        let id = next_part;
        next_part = next_part.checked_add(1).ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
        Ok(id)
    };
    let mut creates: Vec<Write> = Vec::with_capacity(usize::try_from(part_count).unwrap_or(0));
    let mut sets: Vec<Write> = Vec::new();
    let set_cost = path_cost.saturating_add(1);

    // 1. Shared interpolator (`CubicEaseInterpolator` or `SpringInterpolator`),
    //    created at most once per unique curve per artboard/page.
    let interp_id = match cached_interp {
        Some(id) => id,
        None => {
            let id = alloc()?;
            budget.spend(set_cost.saturating_mul(5), 0).map_err(view_fault)?;
            match timing.curve {
                TimingCurve::CubicBezier([x1, y1, x2, y2]) => {
                    creates.push(Write::Create {
                        at: at.clone(),
                        id,
                        kind: CUBIC_EASE_INTERPOLATOR_TYPE_KEY,
                        parent: None,
                        after: None,
                    });
                    for (prop, val) in [
                        (CUBIC_X1_PROPERTY_KEY, x1),
                        (CUBIC_Y1_PROPERTY_KEY, y1),
                        (CUBIC_X2_PROPERTY_KEY, x2),
                        (CUBIC_Y2_PROPERTY_KEY, y2),
                    ] {
                        sets.push(Write::SetId {
                            at: at.clone(),
                            id,
                            property: prop,
                            value: CommandValue::Number(val),
                        });
                    }
                }
                TimingCurve::SpringBounce { bounce, .. } => {
                    creates.push(Write::Create {
                        at: at.clone(),
                        id,
                        kind: SPRING_INTERPOLATOR_TYPE_KEY,
                        parent: None,
                        after: None,
                    });
                    sets.push(Write::SetId {
                        at: at.clone(),
                        id,
                        property: SPRING_BOUNCE_PROPERTY_KEY,
                        value: CommandValue::Number(bounce),
                    });
                }
                TimingCurve::SpringPhysics { stiffness, damping, mass } => {
                    creates.push(Write::Create {
                        at: at.clone(),
                        id,
                        kind: SPRING_INTERPOLATOR_TYPE_KEY,
                        parent: None,
                        after: None,
                    });
                    for (prop, val) in [
                        (SPRING_STIFFNESS_PROPERTY_KEY, stiffness),
                        (SPRING_DAMPING_PROPERTY_KEY, damping),
                        (SPRING_MASS_PROPERTY_KEY, mass),
                    ] {
                        sets.push(Write::SetId {
                            at: at.clone(),
                            id,
                            property: prop,
                            value: CommandValue::Number(val),
                        });
                    }
                }
            }
            id
        }
    };

    // 2. LinearAnimation (fps = 1000, duration = duration_ms, speed = 1.0, oneShot).
    let anim_id = alloc()?;
    budget.spend(set_cost.saturating_mul(5), 0).map_err(view_fault)?;
    creates.push(Write::Create {
        at: at.clone(),
        id: anim_id,
        kind: LINEAR_ANIMATION_TYPE_KEY,
        parent: None,
        after: None,
    });
    for (prop, val) in [
        (LINEAR_ANIMATION_FPS_PROPERTY_KEY, CommandValue::Unsigned(1000)),
        (LINEAR_ANIMATION_DURATION_PROPERTY_KEY, CommandValue::Unsigned(duration_ms)),
        (LINEAR_ANIMATION_SPEED_PROPERTY_KEY, CommandValue::Number(1.0)),
        (LINEAR_ANIMATION_LOOP_VALUE_PROPERTY_KEY, CommandValue::Unsigned(0)),
    ] {
        sets.push(Write::SetId {
            at: at.clone(),
            id: anim_id,
            property: prop,
            value: val,
        });
    }

    // 3. KeyedObject -> KeyedProperty -> Start KeyFrame (cubic) + End KeyFrame (linear).
    for (slot_idx, slot_tracks) in grouped.into_iter().enumerate() {
        let ko_id = alloc()?;
        let slot_u32 = u32::try_from(slot_idx).map_err(|_| Fault::mismatch())?;
        budget.spend(set_cost.saturating_mul(2), 0).map_err(view_fault)?;
        creates.push(Write::Create {
            at: at.clone(),
            id: ko_id,
            kind: KEYED_OBJECT_TYPE_KEY,
            parent: None,
            after: None,
        });
        sets.push(Write::SetId {
            at: at.clone(),
            id: ko_id,
            property: KEYED_OBJECT_OBJECT_ID_PROPERTY_KEY,
            value: CommandValue::Unsigned(slot_u32),
        });
        for track in slot_tracks {
            let kp_id = alloc()?;
            let kf0_id = alloc()?;
            let kf1_id = alloc()?;
            budget.spend(set_cost.saturating_mul(11), 0).map_err(view_fault)?;
            creates.push(Write::Create {
                at: at.clone(),
                id: kp_id,
                kind: KEYED_PROPERTY_TYPE_KEY,
                parent: None,
                after: None,
            });
            sets.push(Write::SetId {
                at: at.clone(),
                id: kp_id,
                property: KEYED_PROPERTY_KEY_PROPERTY_KEY,
                value: CommandValue::Unsigned(u32::from(track.property)),
            });
            let (kf_kind, val_key, start_val, end_val) = match (track.start, track.end) {
                (CarryValue::Number(a), CarryValue::Number(b)) => (
                    KEYFRAME_DOUBLE_TYPE_KEY,
                    KEYFRAME_DOUBLE_VALUE_PROPERTY_KEY,
                    CommandValue::Number(a),
                    CommandValue::Number(b),
                ),
                (CarryValue::Color(a), CarryValue::Color(b)) => (
                    KEYFRAME_COLOR_TYPE_KEY,
                    KEYFRAME_COLOR_VALUE_PROPERTY_KEY,
                    CommandValue::Color(a),
                    CommandValue::Color(b),
                ),
                _ => return Err(Fault::mismatch()),
            };
            creates.push(Write::Create {
                at: at.clone(),
                id: kf0_id,
                kind: kf_kind,
                parent: None,
                after: None,
            });
            sets.push(Write::SetId {
                at: at.clone(),
                id: kf0_id,
                property: KEYFRAME_FRAME_PROPERTY_KEY,
                value: CommandValue::Unsigned(0),
            });
            sets.push(Write::SetId {
                at: at.clone(),
                id: kf0_id,
                property: val_key,
                value: start_val,
            });
            sets.push(Write::SetId {
                at: at.clone(),
                id: kf0_id,
                property: INTERPOLATING_KEYFRAME_TYPE_PROPERTY_KEY,
                value: CommandValue::Unsigned(2),
            });
            sets.push(Write::SetId {
                at: at.clone(),
                id: kf0_id,
                property: INTERPOLATING_KEYFRAME_INTERPOLATOR_ID_PROPERTY_KEY,
                value: CommandValue::Id(interp_id),
            });
            creates.push(Write::Create {
                at: at.clone(),
                id: kf1_id,
                kind: kf_kind,
                parent: None,
                after: None,
            });
            sets.push(Write::SetId {
                at: at.clone(),
                id: kf1_id,
                property: KEYFRAME_FRAME_PROPERTY_KEY,
                value: CommandValue::Unsigned(duration_ms),
            });
            sets.push(Write::SetId {
                at: at.clone(),
                id: kf1_id,
                property: val_key,
                value: end_val,
            });
            sets.push(Write::SetId {
                at: at.clone(),
                id: kf1_id,
                property: INTERPOLATING_KEYFRAME_TYPE_PROPERTY_KEY,
                value: CommandValue::Unsigned(1),
            });
        }
    }

    // Record the shared interpolator and (up to `MAX_CARRY_DEFS`) the new
    // animation definition on the artboard owner for reuse on future carries.
    let ab_state = tree.state_mut(ab_owner).ok_or_else(Fault::mismatch)?;
    let cd = ab_state.carry_defs.get_or_insert_with(|| Box::new(CarryDefs::default()));
    if let Err(insert_at) = cd.interpolators.binary_search_by_key(&curve_key, |(k, _)| *k)
        && cd.interpolators.len() < MAX_CARRY_DEFS
    {
        budget
            .spend(u32::try_from(cd.interpolators.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
            .map_err(view_fault)?;
        cd.interpolators.insert(insert_at, (curve_key, interp_id));
    }
    if cd.animations.len() < MAX_CARRY_DEFS {
        budget
            .spend(u32::try_from(cd.animations.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
            .map_err(view_fault)?;
        if let Err(insert_at) = cd.animations.binary_search_by(|(existing, _)| existing.cmp(&def_key)) {
            cd.animations.insert(insert_at, (def_key, anim_id));
        }
    }

    creates.append(&mut sets);
    Ok(Some((anim_id, targets, creates)))
}

/// Emit `Write::Play` for a carry easing `LinearAnimation` definition created
/// earlier in the same batch by [`emit_carry_easing_def`].
pub(crate) fn emit_carry_easing_play(
    tree: &mut Tree,
    owner: Option<u32>,
    anim_id: u64,
    targets: Vec<Option<ObjectRef>>,
    budget: &mut Budget,
) -> Result<(u64, Write), Fault> {
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let (at, path_cost) = {
        let (path, cost) = tree.engine_path(owner);
        (path.to_vec(), cost)
    };
    let motion = tree.next_id;
    tree.next_id = motion
        .checked_add(1)
        .ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
    budget
        .spend(
            path_cost
                .saturating_add(u32::try_from(targets.len()).unwrap_or(u32::MAX))
                .saturating_add(1),
            0,
        )
        .map_err(view_fault)?;
    Ok((
        motion,
        Write::Play {
            at,
            motion,
            definition: anim_id,
            targets,
        },
    ))
}

/// Resolve one [`MotionTarget`] of `state` to an [`ObjectRef`] if its object is
/// currently live (`None` when it sits in a created arm that is not showing).
pub(crate) fn resolve_motion_target(plan: &Plan, state: &ComponentView, target: MotionTarget, def_base: u64) -> Option<ObjectRef> {
    match target {
        MotionTarget::File(object) => Some(ObjectRef::File(object)),
        MotionTarget::Made { element, position } => {
            let base = element_id(plan, state, element)?;
            Some(ObjectRef::Id(base.checked_add(u64::from(position))?))
        }
        MotionTarget::Part(pos) => Some(ObjectRef::Id(def_base.checked_add(u64::from(pos))?)),
    }
}

/// Create the definition parts (`Create` + `SetId`) for every active
/// command-route motion of `owner` that does not yet have one.
///
/// All definitions are cached as sorted `(MotionId, def_base)` pairs on
/// `tree.artboard_owner(t, owner)`. Non-placed motions and placed motions
/// with no `Event` parts share one cached definition per `MotionId` across
/// remounts and siblings. Placed motions with `Event` parts tag each `Event`
/// name as `#m <def_base> <orig>` and reuse any idle cached `(MotionId, def_base)`
/// not reserved in `tree.used_event_defs` (which reserves every `def_base` live
/// on the rebuilt tree, live at the start of this step, replaced/vacated during
/// this step, or live on another row of a shared surface), allocating a new
/// definition only when all cached definitions for that `MotionId` are
/// reserved. Repeated mount/unmount toggles across steps allocate zero
/// additional definitions, while same-step swaps ping-pong between at most two
/// definitions without misrouting queued end reports.
/// Already-live motions (including carried placed components) ensure their
/// `(MotionId, lm.def_base)` is registered on their new owning artboard.
pub(crate) fn ensure_motion_defs(
    plan: &Plan,
    tree: &mut Tree,
    owner: Option<u32>,
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let component = tree.component(owner).ok_or_else(Fault::mismatch)?;
    let first_motion = t.motions.partition_point(|row| row.component < component);
    let motions = t.motions_of(component);
    if motions.is_empty() {
        return Ok(Vec::new());
    }
    let is_placed = tree.is_placed(t, owner);
    let ab_owner = tree.artboard_owner(t, owner);
    let (at, path_cost) = {
        let (path, cost) = tree.engine_path(owner);
        (path.to_vec(), cost)
    };
    let mut writes = Vec::new();
    for (idx, motion) in motions.iter().enumerate() {
        budget.spend(1, 0).map_err(view_fault)?;
        let motion_id = MotionId(u32::try_from(first_motion.saturating_add(idx)).map_err(|_| Fault::mismatch())?);
        let (active, live_base) = {
            let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
            let active = match motion.arm {
                None => true,
                Some(arm) => arm_made_showing(plan, state, arm),
            };
            let live_base = state.live_motions.get(idx).and_then(|one| one.as_ref().map(|lm| lm.def_base));
            (active, live_base)
        };
        if !active {
            continue;
        }
        if let Some(def_base) = live_base {
            // Already live (including after `carry` across pages): ensure
            // `(motion_id, def_base)` is recorded in the owning artboard's
            // sorted `motion_defs` so `settle`/`fits` accepts it cleanly.
            let ab_state = tree.state_mut(ab_owner).ok_or_else(Fault::mismatch)?;
            let log = u32::BITS.saturating_sub(ab_state.motion_defs.len().leading_zeros()).saturating_add(1);
            budget.spend(log, 0).map_err(view_fault)?;
            if let Err(pos) = ab_state.motion_defs.binary_search(&(motion_id, def_base)) {
                budget
                    .spend(u32::try_from(ab_state.motion_defs.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
                    .map_err(view_fault)?;
                ab_state.motion_defs.insert(pos, (motion_id, def_base));
            }
            continue;
        }
        let per_instance = (is_placed || tree.shared_surface) && motion.has_events;
        if per_instance {
            // Reuse any idle cached `(motion_id, base)` not currently claimed
            // by a live motion in this instance.
            let reused = {
                let ab_state = tree.state(ab_owner).ok_or_else(Fault::mismatch)?;
                let log = u32::BITS.saturating_sub(ab_state.motion_defs.len().leading_zeros()).saturating_add(1);
                budget.spend(log, 0).map_err(view_fault)?;
                let start = ab_state.motion_defs.partition_point(|&(id, _)| id < motion_id);
                let mut found = None;
                for &(id, base) in ab_state.motion_defs.get(start..).unwrap_or(&[]) {
                    if id != motion_id {
                        break;
                    }
                    budget.spend(1, 0).map_err(view_fault)?;
                    if !tree.used_event_defs.contains(&base) {
                        found = Some(base);
                        break;
                    }
                }
                found
            };
            if let Some(base) = reused {
                tree.used_event_defs.insert(base);
                tree.pending_motion_defs.insert((owner, idx), base);
                continue;
            }
        } else {
            let already_cached = {
                let ab_state = tree.state(ab_owner).ok_or_else(Fault::mismatch)?;
                let log = u32::BITS.saturating_sub(ab_state.motion_defs.len().leading_zeros()).saturating_add(1);
                budget.spend(log, 0).map_err(view_fault)?;
                let start = ab_state.motion_defs.partition_point(|&(id, _)| id < motion_id);
                ab_state.motion_defs.get(start).is_some_and(|&(id, _)| id == motion_id)
            };
            if already_cached {
                continue;
            }
        }
        let parts = t.motion_parts_of(motion_id).ok_or_else(Fault::mismatch)?;
        let part_count = u64::try_from(parts.len()).map_err(|_| Fault::mismatch())?;
        let base = tree.next_id;
        let next = base.checked_add(part_count).ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
        tree.next_id = next;
        let mut creates = Vec::with_capacity(parts.len());
        let mut sets = Vec::new();
        for (pos, part) in (0u32..).zip(parts) {
            budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
            let id = base.saturating_add(u64::from(pos));
            creates.push(Write::Create {
                at: at.clone(),
                id,
                kind: part.kind,
                parent: None,
                after: None,
            });
            let part_id = MotionPartId(motion.parts.start.saturating_add(pos));
            let constants = t.motion_constants_of(part_id).ok_or_else(Fault::mismatch)?;
            for constant in constants {
                let mut value = command_value(t, &constant.value, Some((base, &[])))?;
                if per_instance
                    && part.kind == EVENT_BASE_TYPE_KEY
                    && constant.property == COMPONENT_NAME_PROPERTY_KEY
                    && let CommandValue::Text(orig) = value
                {
                    value = CommandValue::Text(format!("#m {base} {orig}"));
                }
                let bytes = command_value_bytes(&value);
                budget
                    .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                    .map_err(view_fault)?;
                sets.push(Write::SetId {
                    at: at.clone(),
                    id,
                    property: constant.property,
                    value,
                });
            }
        }
        writes.append(&mut creates);
        writes.append(&mut sets);
        {
            let ab_state = tree.state_mut(ab_owner).ok_or_else(Fault::mismatch)?;
            budget
                .spend(u32::try_from(ab_state.motion_defs.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
                .map_err(view_fault)?;
            if let Err(pos) = ab_state.motion_defs.binary_search(&(motion_id, base)) {
                ab_state.motion_defs.insert(pos, (motion_id, base));
            }
        }
        if per_instance {
            tree.used_event_defs.insert(base);
            tree.pending_motion_defs.insert((owner, idx), base);
        }
    }
    Ok(writes)
}

/// Reconcile every command-route time-based animation and animator of `owner`
/// once every live node's elements and definitions are created: ends motions
/// whose arm closed, starts `Play` (and initial `MotionInput`s) for newly
/// active motions, emits `Bind` when a live motion's target slot becomes live
/// or moves to a new id, and emits `MotionInput` for changed animator inputs.
pub(crate) fn reconcile_motions(
    plan: &Plan,
    tree: &mut Tree,
    owner: Option<u32>,
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let component = tree.component(owner).ok_or_else(Fault::mismatch)?;
    let comp_row = t.components.get(component.index()).ok_or_else(Fault::mismatch)?;
    let first_motion = t.motions.partition_point(|row| row.component < component);
    let motions = t.motions_of(component);
    if motions.is_empty() {
        return Ok(Vec::new());
    }
    let is_placed = tree.is_placed(t, owner);
    let ab_owner = tree.artboard_owner(t, owner);
    let (at, path_cost) = {
        let (path, cost) = tree.engine_path(owner);
        (path.to_vec(), cost)
    };
    let mut writes = Vec::new();
    for (idx, motion) in motions.iter().enumerate() {
        budget.spend(1, 0).map_err(view_fault)?;
        let motion_id = MotionId(u32::try_from(first_motion.saturating_add(idx)).map_err(|_| Fault::mismatch())?);
        let (active, was_live) = {
            let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
            let active = match motion.arm {
                None => true,
                Some(arm) => arm_made_showing(plan, state, arm),
            };
            let was_live = state.live_motions.get(idx).and_then(Clone::clone);
            (active, was_live)
        };
        if !active {
            if let Some(lm) = was_live {
                budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
                writes.push(Write::End { at: at.clone(), motion: lm.motion });
                if let Some(slot) = tree.state_mut(owner).and_then(|s| s.live_motions.get_mut(idx)) {
                    *slot = None;
                }
            }
            continue;
        }
        let target_rows = t.motion_targets_of(motion_id).ok_or_else(Fault::mismatch)?;
        let input_rows = t.motion_inputs_of(motion_id).ok_or_else(Fault::mismatch)?;
        match was_live {
            None => {
                let per_instance = (is_placed || tree.shared_surface) && motion.has_events;
                let def_base = if per_instance {
                    let log = u32::BITS.saturating_sub(tree.pending_motion_defs.len().leading_zeros()).saturating_add(1);
                    budget.spend(log, 0).map_err(view_fault)?;
                    tree.pending_motion_defs
                        .get(&(owner, idx))
                        .copied()
                        .ok_or_else(Fault::mismatch)?
                } else {
                    let ab_state = tree.state(ab_owner).ok_or_else(Fault::mismatch)?;
                    let log = u32::BITS.saturating_sub(ab_state.motion_defs.len().leading_zeros()).saturating_add(1);
                    budget.spend(log, 0).map_err(view_fault)?;
                    let start = ab_state.motion_defs.partition_point(|&(id, _)| id < motion_id);
                    ab_state
                        .motion_defs
                        .get(start)
                        .filter(|&&(id, _)| id == motion_id)
                        .map(|&(_, base)| base)
                        .ok_or_else(Fault::mismatch)?
                };
                let definition = def_base.checked_add(u64::from(motion.definition)).ok_or_else(Fault::mismatch)?;
                let targets = {
                    let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
                    let mut out = Vec::with_capacity(target_rows.len());
                    for row in target_rows {
                        out.push(resolve_motion_target(plan, state, row.target, def_base));
                    }
                    out
                };
                let motion_cmd = tree.next_id;
                tree.next_id = motion_cmd.checked_add(1).ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
                budget
                    .spend(path_cost.saturating_add(u32::try_from(targets.len()).unwrap_or(u32::MAX)).saturating_add(1), 0)
                    .map_err(view_fault)?;
                writes.push(Write::Play {
                    at: at.clone(),
                    motion: motion_cmd,
                    definition,
                    targets: targets.clone(),
                });
                {
                    let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
                    for mi in input_rows {
                        let Some(offset) = mi.input.0.checked_sub(comp_row.inputs.start) else { continue };
                        let value = match state.inputs.get(offset as usize).and_then(Option::as_ref) {
                            Some(Value::Bool(holds)) => CommandValue::Number(if *holds { 1.0 } else { 0.0 }),
                            Some(Value::Number(n)) => CommandValue::Number(n.get() as f32),
                            _ => continue,
                        };
                        let input_cmd = def_base.checked_add(u64::from(mi.part)).ok_or_else(Fault::mismatch)?;
                        budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
                        writes.push(Write::MotionInput {
                            at: at.clone(),
                            motion: motion_cmd,
                            input: input_cmd,
                            value,
                        });
                    }
                }
                for &(fire_owner, fire_motion, part_pos) in &tree.pending_motion_fires {
                    if fire_owner == owner && fire_motion == motion_id {
                        let input_cmd = def_base.checked_add(u64::from(part_pos)).ok_or_else(Fault::mismatch)?;
                        budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
                        writes.push(Write::MotionFire {
                            at: at.clone(),
                            motion: motion_cmd,
                            input: input_cmd,
                        });
                    }
                }
                if let Some(slot) = tree.state_mut(owner).and_then(|s| s.live_motions.get_mut(idx)) {
                    *slot = Some(LiveMotion {
                        motion: motion_cmd,
                        def_base,
                        targets,
                    });
                }
            }
            Some(lm) => {
                let current_targets = {
                    let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
                    let mut out = Vec::with_capacity(target_rows.len());
                    for row in target_rows {
                        out.push(resolve_motion_target(plan, state, row.target, lm.def_base));
                    }
                    out
                };
                for (slot, (cur, prev)) in current_targets.iter().zip(&lm.targets).enumerate() {
                    if cur != prev
                        && let Some(object) = *cur
                    {
                        budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
                        writes.push(Write::Bind {
                            at: at.clone(),
                            motion: lm.motion,
                            slot: u32::try_from(slot).map_err(|_| Fault::mismatch())?,
                            object,
                        });
                    }
                }
                {
                    let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
                    let changed_log = u32::BITS.saturating_sub(tree.changed_inputs.len().leading_zeros()).saturating_add(1);
                    for mi in input_rows {
                        budget.spend(changed_log, 0).map_err(view_fault)?;
                        let Some(offset) = mi.input.0.checked_sub(comp_row.inputs.start) else { continue };
                        if !tree.changed_inputs.contains(&(owner, offset)) {
                            continue;
                        }
                        let value = match state.inputs.get(offset as usize).and_then(Option::as_ref) {
                            Some(Value::Bool(holds)) => CommandValue::Number(if *holds { 1.0 } else { 0.0 }),
                            Some(Value::Number(n)) => CommandValue::Number(n.get() as f32),
                            _ => continue,
                        };
                        let input_cmd = lm.def_base.checked_add(u64::from(mi.part)).ok_or_else(Fault::mismatch)?;
                        budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
                        writes.push(Write::MotionInput {
                            at: at.clone(),
                            motion: lm.motion,
                            input: input_cmd,
                            value,
                        });
                    }
                }
                for &(fire_owner, fire_motion, part_pos) in &tree.pending_motion_fires {
                    if fire_owner == owner && fire_motion == motion_id {
                        let input_cmd = lm.def_base.checked_add(u64::from(part_pos)).ok_or_else(Fault::mismatch)?;
                        budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
                        writes.push(Write::MotionFire {
                            at: at.clone(),
                            motion: lm.motion,
                            input: input_cmd,
                        });
                    }
                }
                if let Some(slot) = tree.state_mut(owner).and_then(|s| s.live_motions.get_mut(idx)) {
                    *slot = Some(LiveMotion {
                        motion: lm.motion,
                        def_base: lm.def_base,
                        targets: current_targets,
                    });
                }
            }
        }
    }
    Ok(writes)
}

/// Return the machine-space command ID of the presented route's primary root
/// `LayoutComponent` box, which hosts `PROP_PRESENTATION_PROGRESS` (62050) for
/// `FollowRef::Presentation` (`animation-timeline="-primer-presentation"`).
pub fn presentation_source_id(
    plan: &Plan,
    root_component: ComponentId,
    root_state: &ComponentView,
    nested: &[Nested],
) -> Option<u64> {
    presentation_source_in(plan, root_component, root_state, nested, None, 0)
}

fn presentation_source_in(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    nested: &[Nested],
    parent: Option<u32>,
    depth: u32,
) -> Option<u64> {
    if depth > 16 {
        return None;
    }
    let t = plan.tables();
    if let Some(base) = state.made_with {
        for &element in plan.instance_content(component) {
            if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Instance { holder, .. }) if holder == ObjectId(0))
                && t.element_objects_of(element).and_then(|objs| objs.first()).is_some_and(|o| o.kind == LAYOUT_COMPONENT_TYPE_KEY)
                && let Some(id) = plan.instance_place(element).and_then(|before| base.checked_add(before))
            {
                return Some(id);
            }
        }
    }
    if let Some(regions) = t.regions_of(component) {
        for ((region, made_id), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
            if region.object != ObjectId(0) {
                continue;
            }
            if let Some(&arm_base) = made_id.as_ref()
                && let Some(arm_id) = showing.and_then(|arm| region.arms.nth(arm))
            {
                for &element in plan.arm_content(arm_id) {
                    if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_)))
                        && t.element_objects_of(element).and_then(|objs| objs.first()).is_some_and(|o| o.kind == LAYOUT_COMPONENT_TYPE_KEY)
                        && let Some((_, before)) = plan.element_place(element)
                        && let Some(id) = arm_base.checked_add(before)
                    {
                        return Some(id);
                    }
                }
            }
        }
        // Fallback: route whose top-level root is a placed `use` component.
        for (idx, node) in nested.iter().enumerate() {
            if node.parent != parent {
                continue;
            }
            let Some(region_row) = t.regions.get(node.step.region.index()) else {
                continue;
            };
            if region_row.object != ObjectId(0) {
                continue;
            }
            let arm_pos = match node.step.key {
                Key::Arm(a) => a,
                Key::Row(_) => 0,
            };
            let Some(arm_id) = t.arm_at(node.step.region, arm_pos) else {
                continue;
            };
            if !placed(t, arm_id) {
                continue;
            }
            let Some(child_comp) = t.arms.get(arm_id.index()).and_then(|a| match a.shows {
                primer_plan::Shows::Component { component: c, .. } => Some(c),
                _ => None,
            }) else {
                continue;
            };
            if let Ok(idx_u32) = u32::try_from(idx)
                && let Some(id) = presentation_source_in(plan, child_comp, &node.state, nested, Some(idx_u32), depth.saturating_add(1))
            {
                return Some(id);
            }
        }
    }
    None
}

/// Resolve one [`FollowRef`] of `state` to an [`ObjectRef`] if its object is
/// currently live (`None` when it sits in a created arm that is not showing).
pub(crate) fn resolve_follow_ref(
    plan: &Plan,
    state: &ComponentView,
    presentation_source: Option<u64>,
    reference: FollowRef,
) -> Option<ObjectRef> {
    match reference {
        FollowRef::File(object) => Some(ObjectRef::File(object)),
        FollowRef::Made { element, position } => {
            let base = element_id(plan, state, element)?;
            Some(ObjectRef::Id(base.checked_add(u64::from(position))?))
        }
        FollowRef::Presentation => presentation_source.map(ObjectRef::Id),
    }
}

/// Whether the inline created arm `arm` is currently showing and made in `state`.
pub(crate) fn arm_made_showing(plan: &Plan, state: &ComponentView, arm: ArmId) -> bool {
    let t = plan.tables();
    let Some(region) = t.arms.get(arm.index()).map(|row| row.region) else {
        return false;
    };
    let Some(row) = t.regions.get(region.index()) else {
        return false;
    };
    let Some(k) = region_index(t, row.component, region) else {
        return false;
    };
    let Some(position) = arm.0.checked_sub(row.arms.start) else {
        return false;
    };
    state.showing.get(k).copied().flatten() == Some(position) && state.made.get(k).copied().flatten().is_some()
}

/// Create the definition parts (`Create` + `SetId`) for every active
/// command-route follow of `owner` that does not yet have one. Run for every
/// live node in the tree before [`reconcile_follows`] so every `Create` id is
/// allocated before any `PlayFollow` motion id in the same batch.
pub(crate) fn ensure_follow_defs(
    plan: &Plan,
    tree: &mut Tree,
    owner: Option<u32>,
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let component = tree.component(owner).ok_or_else(Fault::mismatch)?;
    let first_follow = t.follows.partition_point(|row| row.component < component);
    let follows = t.follows_of(component);
    if follows.is_empty() {
        return Ok(Vec::new());
    }
    let ab_owner = tree.artboard_owner(t, owner);
    let (at, path_cost) = {
        let (path, cost) = tree.engine_path(owner);
        (path.to_vec(), cost)
    };
    let mut writes = Vec::new();
    for (idx, follow) in follows.iter().enumerate() {
        budget.spend(1, 0).map_err(view_fault)?;
        let follow_id = FollowId(u32::try_from(first_follow.saturating_add(idx)).map_err(|_| Fault::mismatch())?);
        let active = {
            let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
            match follow.arm {
                None => true,
                Some(arm) => arm_made_showing(plan, state, arm),
            }
        };
        if !active {
            continue;
        }
        let already_cached = {
            let ab_state = tree.state(ab_owner).ok_or_else(Fault::mismatch)?;
            budget
                .spend(u32::try_from(ab_state.follow_defs.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
                .map_err(view_fault)?;
            ab_state.follow_defs.binary_search_by_key(&follow_id, |(id, _)| *id).is_ok()
        };
        if already_cached {
            continue;
        }
        let parts = t.follow_parts_of(follow_id).ok_or_else(Fault::mismatch)?;
        let part_count = u64::try_from(parts.len()).map_err(|_| Fault::mismatch())?;
        let base = tree.next_id;
        let next = base.checked_add(part_count).ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
        tree.next_id = next;
        let mut creates = Vec::with_capacity(parts.len());
        let mut sets = Vec::new();
        for (pos, part) in (0u32..).zip(parts) {
            budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
            let id = base.saturating_add(u64::from(pos));
            creates.push(Write::Create {
                at: at.clone(),
                id,
                kind: part.kind,
                parent: None,
                after: None,
            });
            let part_id = FollowPartId(follow.parts.start.saturating_add(pos));
            let constants = t.follow_constants_of(part_id).ok_or_else(Fault::mismatch)?;
            for constant in constants {
                let value = command_value(t, &constant.value, Some((base, &[])))?;
                let bytes = command_value_bytes(&value);
                budget
                    .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                    .map_err(view_fault)?;
                sets.push(Write::SetId {
                    at: at.clone(),
                    id,
                    property: constant.property,
                    value,
                });
            }
        }
        writes.append(&mut creates);
        writes.append(&mut sets);
        let anim_id = base.checked_add(u64::from(follow.animation)).ok_or_else(Fault::mismatch)?;
        let ab_state = tree.state_mut(ab_owner).ok_or_else(Fault::mismatch)?;
        let pos = ab_state.follow_defs.binary_search_by_key(&follow_id, |(id, _)| *id).unwrap_or_else(|p| p);
        ab_state.follow_defs.insert(pos, (follow_id, anim_id));
    }
    Ok(writes)
}

/// Reconcile every command-route follow motion of `owner` once every live
/// node's elements and follow definitions are created: ends motions whose arm
/// closed, starts `PlayFollow` for newly active follows, and emits
/// `BindSource` when a live follow's source appears or moves to a new id.
pub(crate) fn reconcile_follows(
    plan: &Plan,
    tree: &mut Tree,
    owner: Option<u32>,
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let component = tree.component(owner).ok_or_else(Fault::mismatch)?;
    let first_follow = t.follows.partition_point(|row| row.component < component);
    let follows = t.follows_of(component);
    if follows.is_empty() {
        return Ok(Vec::new());
    }
    let ab_owner = tree.artboard_owner(t, owner);
    let (at, path_cost) = {
        let (path, cost) = tree.engine_path(owner);
        (path.to_vec(), cost)
    };
    let presentation_source = tree
        .component(None)
        .zip(tree.state(None))
        .and_then(|(root_comp, root_state)| presentation_source_id(plan, root_comp, root_state, &tree.nested));
    let mut writes = Vec::new();
    for (idx, follow) in follows.iter().enumerate() {
        budget.spend(1, 0).map_err(view_fault)?;
        let follow_id = FollowId(u32::try_from(first_follow.saturating_add(idx)).map_err(|_| Fault::mismatch())?);
        let (active, current_source, was_motion) = {
            let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
            let active = match follow.arm {
                None => true,
                Some(arm) => arm_made_showing(plan, state, arm),
            };
            let current_source = resolve_follow_ref(plan, state, presentation_source, follow.source);
            let was_motion = state.follow_motions.get(idx).copied().flatten();
            (active, current_source, was_motion)
        };
        let existing_def = if active && was_motion.is_none() {
            let ab_state = tree.state(ab_owner).ok_or_else(Fault::mismatch)?;
            budget
                .spend(u32::try_from(ab_state.follow_defs.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
                .map_err(view_fault)?;
            ab_state
                .follow_defs
                .binary_search_by_key(&follow_id, |(id, _)| *id)
                .ok()
                .map(|p| ab_state.follow_defs[p].1)
        } else {
            None
        };
        if !active {
            if let Some((motion, _)) = was_motion {
                budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
                writes.push(Write::End { at: at.clone(), motion });
                if let Some(slot) = tree.state_mut(owner).and_then(|s| s.follow_motions.get_mut(idx)) {
                    *slot = None;
                }
            }
            continue;
        }
        match was_motion {
            None => {
                let def_id = existing_def.ok_or_else(Fault::mismatch)?;
                let target_rows = t.follow_targets_of(follow_id).ok_or_else(Fault::mismatch)?;
                let targets = {
                    let state = tree.state(owner).ok_or_else(Fault::mismatch)?;
                    let mut out = Vec::with_capacity(target_rows.len());
                    for row in target_rows {
                        let resolved = resolve_follow_ref(plan, state, presentation_source, row.target).ok_or_else(Fault::mismatch)?;
                        out.push(resolved);
                    }
                    out
                };
                let motion = tree.next_id;
                tree.next_id = motion.checked_add(1).ok_or_else(|| view_fault(trip(0, TripKind::IdsRanOut)))?;
                budget
                    .spend(path_cost.saturating_add(u32::try_from(targets.len()).unwrap_or(u32::MAX)).saturating_add(1), 0)
                    .map_err(view_fault)?;
                writes.push(Write::PlayFollow {
                    at: at.clone(),
                    motion,
                    definition: def_id,
                    targets,
                    source: current_source,
                });
                if let Some(slot) = tree.state_mut(owner).and_then(|s| s.follow_motions.get_mut(idx)) {
                    *slot = Some((motion, current_source));
                }
            }
            Some((motion, last_source)) => {
                if current_source != last_source {
                    if current_source.is_some() {
                        budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
                        writes.push(Write::BindSource {
                            at: at.clone(),
                            motion,
                            source: current_source,
                        });
                    }
                    if let Some(slot) = tree.state_mut(owner).and_then(|s| s.follow_motions.get_mut(idx)) {
                        *slot = Some((motion, current_source));
                    }
                }
            }
        }
    }
    Ok(writes)
}

/// Move a carried placed component's already-made top-level root elements
/// (including descendants of rootless wrappers like `Wrap -> Leaf`, top-level
/// inline created arms, `Children` fills, and placed `For` rows) into its new
/// placing site (`parent_ref` after `anchor_before`), write the new site's
/// `site_constants` plus any component constants that `from_arm` had
/// overridden and the new placing arm does not override, and align the sleep
/// state of moved roots (when leaving a sleeping row) and carried surface
/// motions with `target_asleep`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn relocate(
    plan: &Plan,
    tree: &Tree,
    node: u32,
    parent_ref: ObjectRef,
    anchor_before: Option<ObjectRef>,
    batch_first_new_id: u64,
    from_arm: ArmId,
    from_asleep: bool,
    carried_motions: &[u64],
    target_asleep: bool,
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let owner = Some(node);
    let placing_arm = tree.placed_arm(t, owner).ok_or_else(Fault::mismatch)?;
    let (at, path_cost) = tree.engine_path(owner);
    let at_owned = at.to_vec();
    let mut writes = Vec::new();
    // Move every already-live top-level root (`id < batch_first_new_id`) in
    // exact final child order, including descendants of rootless wrappers.
    let roots = live_top_roots(plan, tree, node, budget)?;
    let mut moved_roots: Vec<u64> = Vec::new();
    let mut final_anchor = anchor_before;
    for id in roots {
        if id < batch_first_new_id {
            budget.spend(path_cost.saturating_add(1), 0).map_err(view_fault)?;
            writes.push(Write::MoveId {
                at: at_owned.clone(),
                id,
                parent: parent_ref,
                after: final_anchor,
            });
            moved_roots.push(id);
        }
        final_anchor = Some(ObjectRef::Id(id));
    }
    // Apply the destination site's `site_constants` (resolving through any
    // single-use wrapper chain to the single-root leaf).
    let leaf_node = tree.resolve_wrapped_child(plan, node, budget)?;
    if let Some(leaf_node) = leaf_node {
        let leaf_owner = Some(leaf_node);
        let leaf_component = tree.component(leaf_owner).ok_or_else(Fault::mismatch)?;
        let leaf_state = tree.state(leaf_owner).ok_or_else(Fault::mismatch)?;
        let component_roots = plan.instance_roots(leaf_component);
        let outer_arms = tree.placed_arm_chain(plan, owner, budget)?;
        let full_arms = tree.placed_arm_chain(plan, leaf_owner, budget)?;
        let inner_len = full_arms.len().saturating_sub(outer_arms.len());
        let inner_arms = full_arms.get(..inner_len).unwrap_or(&[]);
        for (idx, &arm) in outer_arms.iter().enumerate() {
            let above = outer_arms.get(idx.saturating_add(1)..).unwrap_or(&[]);
            let site = t.site_constants_of(arm).ok_or_else(Fault::mismatch)?;
            budget
                .spend(u32::try_from(site.len()).unwrap_or(u32::MAX), 0)
                .map_err(view_fault)?;
            for sc in site {
                if super::view::any_site_overrides(plan, above, sc.root, sc.position, sc.property, budget).map_err(view_fault)? {
                    continue;
                }
                let root_el = *component_roots.get(sc.root as usize).ok_or_else(Fault::mismatch)?;
                let Some(first) = element_id(plan, leaf_state, root_el) else {
                    continue;
                };
                let id = first.checked_add(u64::from(sc.position)).ok_or_else(Fault::mismatch)?;
                let value = command_value(t, &sc.value, None)?;
                let bytes = command_value_bytes(&value);
                budget
                    .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                    .map_err(view_fault)?;
                writes.push(Write::SetId {
                    at: at_owned.clone(),
                    id,
                    property: sc.property,
                    value,
                });
            }
        }
        // Restore any inner wrapper `site_constants` or leaf root constants
        // overridden at `from_arm` that are no longer overridden at destination.
        if from_arm != placing_arm {
            for (idx, &inner_arm) in inner_arms.iter().enumerate() {
                let above_inner = full_arms.get(idx.saturating_add(1)..).unwrap_or(&[]);
                let site = t.site_constants_of(inner_arm).ok_or_else(Fault::mismatch)?;
                budget
                    .spend(u32::try_from(site.len()).unwrap_or(u32::MAX), 0)
                    .map_err(view_fault)?;
                for sc in site {
                    budget.spend(plan.site_override_steps().max(1), 0).map_err(view_fault)?;
                    if plan.site_overrides(from_arm, sc.root, sc.position, sc.property)
                        && !super::view::any_site_overrides(plan, above_inner, sc.root, sc.position, sc.property, budget).map_err(view_fault)?
                    {
                        let root_el = *component_roots.get(sc.root as usize).ok_or_else(Fault::mismatch)?;
                        let Some(first) = element_id(plan, leaf_state, root_el) else {
                            continue;
                        };
                        let id = first.checked_add(u64::from(sc.position)).ok_or_else(Fault::mismatch)?;
                        let value = command_value(t, &sc.value, None)?;
                        let bytes = command_value_bytes(&value);
                        budget
                            .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                            .map_err(view_fault)?;
                        writes.push(Write::SetId {
                            at: at_owned.clone(),
                            id,
                            property: sc.property,
                            value,
                        });
                    }
                }
            }
            budget
                .spend(u32::try_from(component_roots.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
                .map_err(view_fault)?;
            for (root_idx, &root_el) in component_roots.iter().enumerate() {
                let root_idx = u32::try_from(root_idx).map_err(|_| Fault::mismatch())?;
                let Some(first) = element_id(plan, leaf_state, root_el) else {
                    continue;
                };
                let row = t.elements.get(root_el.index()).ok_or_else(Fault::mismatch)?;
                let objs = t.element_objects_of(root_el).ok_or_else(Fault::mismatch)?;
                for (position, _) in (0u32..).zip(objs) {
                    let row_number = row.objects.start.saturating_add(position);
                    for constant in t.constants_of(row_number).ok_or_else(Fault::mismatch)? {
                        budget.spend(plan.site_override_steps().max(1), 0).map_err(view_fault)?;
                        if plan.site_overrides(from_arm, root_idx, position, constant.property)
                            && !super::view::any_site_overrides(plan, &full_arms, root_idx, position, constant.property, budget).map_err(view_fault)?
                        {
                            let value = command_value(t, &constant.value, Some((first, &[])))?;
                            let bytes = command_value_bytes(&value);
                            let id = first.checked_add(u64::from(position)).ok_or_else(Fault::mismatch)?;
                            budget
                                .spend(path_cost.saturating_add(1).saturating_add(u32::try_from(bytes).unwrap_or(u32::MAX)), 0)
                                .map_err(view_fault)?;
                            writes.push(Write::SetId {
                                at: at_owned.clone(),
                                id,
                                property: constant.property,
                                value,
                            });
                        }
                    }
                }
            }
        }
    }
    // Clear any root-level sleeping flag on roots carried out of a sleeping
    // row (e.g. a top-level U4 root) unless the destination keeps them directly
    // at `ObjectId(0)` on a sleeping row. Also align carried surface motions
    // with `target_asleep`.
    let wake_moved_roots = from_asleep && !(target_asleep && parent_ref == ObjectRef::File(ObjectId(0)));
    let mut pending_motions: Vec<u64> = carried_motions.to_vec();
    if wake_moved_roots && !moved_roots.is_empty() {
        for id in moved_roots {
            let attached_motions = if !target_asleep {
                core::mem::take(&mut pending_motions)
            } else {
                Vec::new()
            };
            budget
                .spend(
                    path_cost
                        .saturating_add(u32::try_from(attached_motions.len()).unwrap_or(u32::MAX))
                        .saturating_add(1),
                    0,
                )
                .map_err(view_fault)?;
            writes.push(Write::Sleep {
                at: at_owned.clone(),
                root: ObjectRef::Id(id),
                asleep: false,
                motions: attached_motions,
            });
        }
    }
    if let Some((&first_motion, rest_motions)) = pending_motions.split_first() {
        budget
            .spend(
                path_cost
                    .saturating_add(u32::try_from(pending_motions.len()).unwrap_or(u32::MAX))
                    .saturating_add(1),
                0,
            )
            .map_err(view_fault)?;
        writes.push(Write::Sleep {
            at: at_owned,
            root: ObjectRef::Id(first_motion),
            asleep: target_asleep,
            motions: rest_motions.to_vec(),
        });
    }
    Ok(writes)
}

/// Whether `step` enters a placed child living in the same surface artboard as
/// its parent (`RegionKind::Children` slot fill, placed `Use`/`If`/`Match` arm,
/// or placed `RegionKind::For` row).
pub(crate) fn step_placed_in_surface(t: &Tables, step: &crate::event::Step) -> bool {
    t.regions.get(step.region.index()).is_some_and(|region| {
        region.kind == RegionKind::Children
            || match step.key {
                crate::event::Key::Arm(arm) => t.arm_at(step.region, arm).is_some_and(|arm_id| placed(t, arm_id)),
                crate::event::Key::Row(_) => t.arm_at(step.region, 0).is_some_and(|arm_id| placed(t, arm_id)),
            }
    })
}

/// Append every top-level (`ObjectId(0)`) command-built layout root owned
/// directly by `(component, state)` — its `ElementAt::Instance` roots at
/// `ObjectId(0)` and all `ElementAt::Arm` roots of its showing `ObjectId(0)`
/// inline created arms — into `roots`.
fn push_own_surface_roots(
    plan: &Plan,
    component: ComponentId,
    state: &ComponentView,
    roots: &mut Vec<u64>,
    budget: &mut Budget,
) -> Result<(), Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let elements = plan.instance_content(component);
    let regions = t.regions_of(component).ok_or_else(Fault::mismatch)?;
    if let Some(base) = state.made_with {
        budget
            .spend(u32::try_from(elements.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
            .map_err(view_fault)?;
        for element in elements {
            let Some(row) = t.elements.get(element.index()) else {
                return Err(Fault::mismatch());
            };
            if !matches!(row.at, ElementAt::Instance { holder, .. } if holder == ObjectId(0)) {
                continue;
            }
            let id = plan
                .instance_place(*element)
                .and_then(|before| base.checked_add(before))
                .ok_or_else(Fault::mismatch)?;
            roots.push(id);
        }
    }
    budget
        .spend(u32::try_from(regions.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
        .map_err(view_fault)?;
    for ((region, made_id), showing) in regions.iter().zip(&state.made).zip(&state.showing) {
        if region.object != ObjectId(0) {
            continue;
        }
        let Some(arm_base) = made_id else {
            continue;
        };
        if let Some(arm_id) = showing.and_then(|arm| region.arms.nth(arm)) {
            let arm_els = plan.arm_content(arm_id);
            budget
                .spend(u32::try_from(arm_els.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
                .map_err(view_fault)?;
            let mut pushed = false;
            for element in arm_els {
                if matches!(t.elements.get(element.index()).map(|row| row.at), Some(ElementAt::Arm(_))) {
                    let id = plan
                        .element_place(*element)
                        .and_then(|(_, before)| arm_base.checked_add(before))
                        .ok_or_else(Fault::mismatch)?;
                    roots.push(id);
                    pushed = true;
                }
            }
            if !pushed {
                roots.push(*arm_base);
            }
        } else {
            roots.push(*arm_base);
        }
    }
    Ok(())
}

/// Emit one [`Write::Sleep`] per top-level command-built root of `component`
/// (including own `ElementAt::Instance` roots, own `ObjectId(0)` inline
/// created-arm roots, AND top-level `ObjectId(0)` placed child roots such as
/// rootless U4 wrappers `Page -> Leaf`, `if late -> Leaf`, `For` rows, and
/// `Children` fills), putting a covered stack row's command-built subtree and
/// its live surface motions to sleep, or waking them when revealed.
pub(crate) fn sleep_roots(
    plan: &Plan,
    component: ComponentId,
    state: &mut ComponentView,
    nested: &mut [crate::view::Nested],
    asleep: bool,
    now: Moment,
    budget: &mut Budget,
) -> Result<Vec<Write>, Fault> {
    let t = plan.tables();
    let view_fault = |trip: Trip| Fault::check(Body::View, trip);
    let mut roots: Vec<u64> = Vec::new();
    push_own_surface_roots(plan, component, state, &mut roots, budget)?;
    let root_motions = state
        .follow_motions
        .len()
        .saturating_add(state.live_motions.len())
        .saturating_add(usize::from(state.carry_easing.is_some()));
    budget
        .spend(u32::try_from(root_motions).unwrap_or(u32::MAX).saturating_add(1), 0)
        .map_err(view_fault)?;
    if let Some(ce) = state.carry_easing.as_deref_mut()
        && ce.motion != 0
    {
        if asleep {
            ce.pause(now);
        } else {
            ce.resume(now);
        }
    }
    let mut motions: Vec<u64> = state
        .follow_motions
        .iter()
        .flatten()
        .map(|(id, _)| *id)
        .chain(state.live_motions.iter().flatten().map(|lm| lm.motion))
        .chain(state.carry_easing.iter().filter(|ce| ce.motion != 0).map(|ce| ce.motion))
        .collect();
    budget
        .spend(u32::try_from(nested.len()).unwrap_or(u32::MAX).saturating_add(1), 0)
        .map_err(view_fault)?;
    let mut in_surface = vec![false; nested.len()];
    let mut at_surface_root = vec![false; nested.len()];
    let mut slots: Vec<Option<(ComponentId, Option<u32>)>> = vec![None; nested.len()];
    for (i, node) in nested.iter_mut().enumerate() {
        let Some(region) = t.regions.get(node.step.region.index()) else {
            continue;
        };
        let parent_slot = node.parent.and_then(|p| slots.get(p as usize).copied().flatten());
        let (node_comp, next_slot) = if region.kind == RegionKind::Children {
            let Some((slot_comp, caller)) = parent_slot else {
                continue;
            };
            let caller_slot = caller.and_then(|c| slots.get(c as usize).copied().flatten());
            (slot_comp, caller_slot)
        } else {
            let arm = match node.step.key {
                Key::Arm(arm) => region.arms.nth(arm),
                Key::Row(_) => region.arms.nth(0),
            };
            let Some(arm_id) = arm else {
                continue;
            };
            let Some(primer_plan::Shows::Component { component: comp, .. }) = t.arms.get(arm_id.index()).map(|row| row.shows) else {
                continue;
            };
            let next_slot = t
                .arms
                .get(arm_id.index())
                .and_then(|row| row.slot)
                .map(|fill| (fill.component, node.parent));
            (comp, next_slot)
        };
        slots[i] = next_slot;
        let parent_on_surface = node.parent.is_none_or(|p| in_surface.get(p as usize).copied().unwrap_or(false));
        if parent_on_surface && step_placed_in_surface(t, &node.step) {
            in_surface[i] = true;
            let child_motions = node
                .state
                .follow_motions
                .len()
                .saturating_add(node.state.live_motions.len())
                .saturating_add(usize::from(node.state.carry_easing.is_some()));
            budget
                .spend(u32::try_from(child_motions).unwrap_or(u32::MAX), 0)
                .map_err(view_fault)?;
            for (id, _) in node.state.follow_motions.iter().flatten() {
                motions.push(*id);
            }
            for lm in node.state.live_motions.iter().flatten() {
                motions.push(lm.motion);
            }
            if let Some(ce) = node.state.carry_easing.as_deref_mut()
                && ce.motion != 0
            {
                if asleep {
                    ce.pause(now);
                } else {
                    ce.resume(now);
                }
                motions.push(ce.motion);
            }
            let parent_at_root = node.parent.is_none_or(|p| at_surface_root.get(p as usize).copied().unwrap_or(false));
            if parent_at_root && region.object == ObjectId(0) {
                at_surface_root[i] = true;
                push_own_surface_roots(plan, node_comp, &node.state, &mut roots, budget)?;
            }
        }
    }
    if roots.is_empty() {
        let Some((&first_motion, rest_motions)) = motions.split_first() else {
            return Ok(Vec::new());
        };
        budget.spend(1, 0).map_err(view_fault)?;
        return Ok(vec![Write::Sleep {
            at: Vec::new(),
            root: ObjectRef::Id(first_motion),
            asleep,
            motions: rest_motions.to_vec(),
        }]);
    }
    let mut writes = Vec::with_capacity(roots.len());
    for id in roots {
        budget.spend(1, 0).map_err(view_fault)?;
        writes.push(Write::Sleep {
            at: Vec::new(),
            root: ObjectRef::Id(id),
            asleep,
            motions: core::mem::take(&mut motions),
        });
    }
    Ok(writes)
}
/// Whether the content of region `region` was made inside content that is
/// dropped with an arm not showing now: dropping that content drops this
/// with it, so nothing more is written for it.
pub(crate) fn inside_hidden(plan: &Plan, component: ComponentId, showing: &[Option<u32>], region: RegionId) -> bool {
    let t = plan.tables();
    let Some(start) = t.components.get(component.index()).map(|row| row.regions.start) else {
        return false;
    };
    let mut held = plan.region_under(region);
    // Each step goes to a region before the last, so at most one per region.
    let mut steps = t.regions_of(component).map_or(0, <[RegionRow]>::len);
    while let Some(at) = held {
        let Some(steps_left) = steps.checked_sub(1) else { return false };
        steps = steps_left;
        let outer = RegionId(start.saturating_add(at.region));
        let shows = showing.get(at.region as usize).copied().flatten() == Some(at.arm);
        if !shows && t.arm_at(outer, at.arm).is_some_and(|arm| created_object(t, arm)) {
            return true;
        }
        held = plan.region_under(outer);
    }
    false
}
