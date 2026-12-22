//! The loader's checks of created content: the arms' routes and the
//! regions' seats, `elements` with their `element_objects` and
//! `constants`, and `binding_targets`. Each pairing rule is checked here
//! once:
//!
//! - a route and its region: the created route only on an arm of an `if`,
//!   a `match` or a `use` (never a `hidden` or a `for`); a region has a seat
//!   exactly when one of its arms is created;
//! - a created arm and its content: an arm showing an object has exactly one
//!   element whose `at` is the arm, and shows that element's first object;
//!   an arm showing a component has no element at the arm, and the shown
//!   component is wholly made (names no object of the file other than
//!   `ObjectId(0)`, every `ElementAt::Instance` root has holder `ObjectId(0)`,
//!   and every arm in it is on the created route);
//! - an element at an arm only at a created arm that shows an object;
//! - a made object and the plan: an object the plan names is named by one
//!   element object at most, which `object_arms` does not hold, and an
//!   instance's holder is not made;
//! - a seat and its holder: the sibling is an object of the holder's
//!   component and not the holder, and no two seats of one holder share an
//!   order; a sibling an element makes is the holder's child, made whenever
//!   the seat's content is and before it;
//! - a binding and its targets: a binding whose object is made has at least
//!   one, each on an object of an element of the binding's component.
//!
//! [`Made`] keeps which element makes each object the plan names, so
//! `object_arms` works out the arm a made object sits beneath from the
//! element that makes it ([`crate::load_view::object_arms`]). Each loop
//! charges the loader's one work meter.

use crate::flow::{ArmRoute, ElementAt, EngineValue, FollowRef, MotionTarget, RegionKind, Seat, Shows, When};
use crate::ids::{ArmId, BindingId, ComponentId, ElementId, ExitAnimationId, MotionId, ObjectId, RegionId, RowId};
use crate::load::{Malformed, Meter, Problem, Table, malformed};
use crate::property::ValueKind;
use crate::tables::{Tables, search_steps};

/// The sides a length's part reads: top, right, bottom, left.
const SIDES: u8 = 4;

/// Each object the plan names that an element makes: its component, its
/// object, the element and the object's position among the element's
/// objects, in that order with no object twice.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Made {
    named: Vec<(ComponentId, ObjectId, ElementId, u32)>,
}

impl Made {
    /// The element that makes `object` of `component`, when one does.
    pub(crate) fn element_of(&self, component: ComponentId, object: ObjectId) -> Option<ElementId> {
        self.made_as(component, object).map(|(element, _)| element)
    }

    /// The element that makes `object` of `component`, and the object's
    /// position among its objects, when one does.
    pub(crate) fn made_as(&self, component: ComponentId, object: ObjectId) -> Option<(ElementId, u32)> {
        self.named
            .binary_search_by(|(c, o, ..)| (*c, *o).cmp(&(component, object)))
            .ok()
            .and_then(|at| self.named.get(at))
            .map(|(_, _, element, position)| (*element, *position))
    }

    /// The bits of the lookup's table: what one lookup is charged.
    pub(crate) fn steps(&self) -> usize {
        search_steps(self.named.len())
    }
}

pub(crate) fn check_elements(t: &Tables, meter: &mut Meter) -> Result<(Made, Vec<bool>), Malformed> {
    check_routes(t, meter)?;
    let made = check_element_rows(t, meter)?;
    check_roots(t, meter)?;
    check_faces(t, meter)?;
    let has_site = mark_site_bindings(t, meter)?;
    let has_targets = mark_binding_targets(t, meter)?;
    let placed = check_placed(t, &made, &has_site, &has_targets, meter)?;
    check_seats(t, &made, meter)?;
    check_binding_targets(t, &made, &has_site, meter)?;
    Ok((made, placed))
}

/// Each face table owns a non-empty, contiguous slice of `face_slots` tiling
/// the whole table; every slot has finite ordered weights and a valid
/// string-pool asset name; and within each face table all upright slots come
/// before all italic slots, with strictly ascending non-overlapping weight
/// ranges per slant ([`crate::property::look::nearest`]).
fn check_faces(t: &Tables, meter: &mut Meter) -> Result<(), Malformed> {
    let mut expected: u32 = 0;
    for (row, face) in t.faces.iter().enumerate() {
        meter.charge(1, Table::Faces, row)?;
        if face.slots.len == 0 {
            return Err(malformed(Table::Faces, row, "slots", Problem::WrongCount));
        }
        if !face.slots.within(t.face_slots.len()) {
            return Err(malformed(Table::Faces, row, "slots", Problem::OutOfRange));
        }
        if face.slots.start != expected {
            return Err(malformed(Table::Faces, row, "slots", Problem::OutOfOrder));
        }
        expected = face.slots.end().unwrap_or(u32::MAX);
    }
    if expected as usize != t.face_slots.len() {
        return Err(malformed(Table::FaceSlots, expected as usize, "slots", Problem::NotOwned));
    }
    for face in &t.faces {
        let start = face.slots.start as usize;
        let end = face.slots.end().unwrap_or(u32::MAX) as usize;
        let Some(slots) = t.face_slots.get(start..end) else {
            return Err(malformed(Table::FaceSlots, start, "slots", Problem::OutOfRange));
        };
        let mut prev: Option<(bool, f64)> = None;
        for (offset, slot) in slots.iter().enumerate() {
            let row = start.saturating_add(offset);
            meter.charge(1, Table::FaceSlots, row)?;
            if !slot.weights.0.is_finite() || !slot.weights.1.is_finite() {
                return Err(malformed(Table::FaceSlots, row, "weights", Problem::NotFinite));
            }
            if slot.weights.0 > slot.weights.1 {
                return Err(malformed(Table::FaceSlots, row, "weights", Problem::OutOfOrder));
            }
            if t.string(slot.asset).is_none() {
                return Err(malformed(Table::FaceSlots, row, "asset", Problem::OutOfRange));
            }
            if let Some((prev_italic, prev_max)) = prev {
                if prev_italic && !slot.italic {
                    return Err(malformed(Table::FaceSlots, row, "italic", Problem::OutOfOrder));
                }
                if prev_italic == slot.italic && prev_max >= slot.weights.0 {
                    return Err(malformed(Table::FaceSlots, row, "weights", Problem::OutOfOrder));
                }
            }
            prev = Some((slot.italic, slot.weights.1));
        }
    }
    Ok(())
}

/// Per binding, whether `site_targets` has at least one row for it.
/// Full `site_targets` validation runs in [`check_site`] once instance roots
/// are worked out.
fn mark_site_bindings(t: &Tables, meter: &mut Meter) -> Result<Vec<bool>, Malformed> {
    meter.charge(t.site_targets.len().saturating_add(1), Table::SiteTargets, 0)?;
    let mut has = vec![false; t.bindings.len()];
    for target in &t.site_targets {
        if let Some(mark) = has.get_mut(target.binding.index()) {
            *mark = true;
        }
    }
    Ok(has)
}

/// Per binding, whether `binding_targets` has at least one row for it.
/// Full `binding_targets` validation runs in [`check_binding_targets`].
fn mark_binding_targets(t: &Tables, meter: &mut Meter) -> Result<Vec<bool>, Malformed> {
    meter.charge(t.binding_targets.len().saturating_add(1), Table::BindingTargets, 0)?;
    let mut has = vec![false; t.bindings.len()];
    for target in &t.binding_targets {
        if let Some(mark) = has.get_mut(target.binding.index()) {
            *mark = true;
        }
    }
    Ok(has)
}

/// Each created arm's content and each instance's, worked out once as the
/// plan loads, so a step finds the elements of either, the ids they take
/// and an element's place among them without walking the elements.
///
/// An arm's content is its root element, then each element under one of
/// its content, in row order: the order its objects take ids in. An
/// instance's content is each element of its component made with the
/// instance (`ElementAt::Instance`), and each under one of them, in row
/// order.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Content {
    /// Per element: the arm whose content it is, and the ids the elements
    /// before it in that content take. `None` for content an instance
    /// makes.
    pub(crate) places: Vec<Option<(ArmId, u64)>>,
    /// Per arm: where its content starts in `order`, how many elements it
    /// has, how many ids they take, and the id offset of its last root
    /// (`ElementAt::Arm`). Empty for an arm with none.
    pub(crate) arms: Vec<(u32, u32, u64, u64)>,
    /// Each arm's content, arm after arm.
    pub(crate) order: Vec<ElementId>,
    /// Per element: the ids the elements before it in its instance's
    /// content take. `None` for an arm's content.
    pub(crate) instance_places: Vec<Option<u64>>,
    /// Per component: where its instance's content starts in
    /// `instance_order`, how many elements it has, and how many ids they
    /// take.
    pub(crate) instances: Vec<(u32, u32, u64)>,
    /// Each instance's content, component after component: the elements
    /// are in component order, so each one's is one run.
    pub(crate) instance_order: Vec<ElementId>,
    /// Per component: where its top-level root elements (`ElementAt::Instance`
    /// and top-level `ElementAt::Arm` under `ObjectId(0)`) start in
    /// `root_elements`, and how many it has.
    pub(crate) instance_roots: Vec<(u32, u32)>,
    /// Every top-level root element (`ElementAt::Instance` and top-level
    /// `ElementAt::Arm` under `ObjectId(0)`), component after component in
    /// element row order.
    pub(crate) root_elements: Vec<ElementId>,
    /// Per element: its root index (`0..roots.len()`) when it is a top-level
    /// root element, `None` otherwise.
    pub(crate) root_index: Vec<Option<u32>>,
}

/// Each created arm's content and each instance's ([`Content`]). Run
/// after the elements are checked: an element is under an earlier one of
/// its component only. Charged one unit per arm, per component and per
/// element.
pub(crate) fn content(t: &Tables, meter: &mut Meter) -> Result<Content, Malformed> {
    meter.charge(t.arms.len(), Table::Arms, 0)?;
    meter.charge(t.components.len(), Table::Components, 0)?;
    // Per arm: its elements, the ids they take, and the last root's offset.
    let mut sizes: Vec<(u32, u64, u64)> = vec![(0, 0, 0); t.arms.len()];
    let mut places: Vec<Option<(ArmId, u64)>> = Vec::with_capacity(t.elements.len());
    let mut instances: Vec<(u32, u32, u64)> = vec![(0, 0, 0); t.components.len()];
    let mut instance_places: Vec<Option<u64>> = Vec::with_capacity(t.elements.len());
    let mut instance_order: Vec<ElementId> = Vec::new();
    let mut instance_roots: Vec<(u32, u32)> = vec![(0, 0); t.components.len()];
    let mut root_elements: Vec<ElementId> = Vec::new();
    let mut root_index: Vec<Option<u32>> = Vec::with_capacity(t.elements.len());
    for (row, element) in t.elements.iter().enumerate() {
        meter.charge(1, Table::Elements, row)?;
        let (arm, is_arm_root) = match element.at {
            ElementAt::Arm(arm) => (Some(arm), true),
            ElementAt::Under { element: above, .. } => (places.get(above.index()).copied().flatten().map(|(arm, _)| arm), false),
            ElementAt::Instance { .. } => (None, false),
        };
        let place = match arm {
            Some(arm) => {
                let Some((count, ids, last_root)) = sizes.get_mut(arm.index()) else {
                    return Err(malformed(Table::Elements, row, "at", Problem::OutOfRange));
                };
                let before = *ids;
                *count = count.saturating_add(1);
                *ids = before.saturating_add(u64::from(element.objects.len));
                if is_arm_root {
                    *last_root = before;
                }
                Some((arm, before))
            }
            None => None,
        };
        places.push(place);
        let is_root = match element.at {
            ElementAt::Instance { .. } => true,
            ElementAt::Arm(arm) => t
                .arms
                .get(arm.index())
                .and_then(|one| t.regions.get(one.region.index()))
                .is_some_and(|region| region.object == ObjectId(0)),
            ElementAt::Under { .. } => false,
        };
        let instance = match element.at {
            ElementAt::Instance { .. } => true,
            ElementAt::Under { element: above, .. } => instance_places.get(above.index()).copied().flatten().is_some(),
            ElementAt::Arm(_) => false,
        };
        let element_id = ElementId(u32::try_from(row).unwrap_or(u32::MAX));
        let instance_place = if instance {
            let Some((start, count, ids)) = instances.get_mut(element.component.index()) else {
                return Err(malformed(Table::Elements, row, "component", Problem::OutOfRange));
            };
            if *count == 0 {
                *start = u32::try_from(instance_order.len()).unwrap_or(u32::MAX);
            }
            let before = *ids;
            *count = count.saturating_add(1);
            *ids = before.saturating_add(u64::from(element.objects.len));
            instance_order.push(element_id);
            Some(before)
        } else {
            None
        };
        instance_places.push(instance_place);
        let r_idx = if is_root {
            let Some((start, count)) = instance_roots.get_mut(element.component.index()) else {
                return Err(malformed(Table::Elements, row, "component", Problem::OutOfRange));
            };
            if *count == 0 {
                *start = u32::try_from(root_elements.len()).unwrap_or(u32::MAX);
            }
            let idx = *count;
            *count = count.saturating_add(1);
            root_elements.push(element_id);
            Some(idx)
        } else {
            None
        };
        root_index.push(r_idx);
    }
    let mut arms = Vec::with_capacity(sizes.len());
    let mut start: u32 = 0;
    for (count, ids, last_root) in &sizes {
        arms.push((start, *count, *ids, *last_root));
        start = start.saturating_add(*count);
    }
    let mut next: Vec<u32> = arms.iter().map(|(start, ..)| *start).collect();
    let mut order = vec![ElementId(0); start as usize];
    for (row, place) in places.iter().enumerate() {
        let Some((arm, _)) = place else { continue };
        let (Some(at), Ok(element)) = (next.get_mut(arm.index()), u32::try_from(row)) else { continue };
        if let Some(slot) = order.get_mut(*at as usize) {
            *slot = ElementId(element);
        }
        *at = at.saturating_add(1);
    }
    Ok(Content {
        places,
        arms,
        order,
        instance_places,
        instances,
        instance_order,
        instance_roots,
        root_elements,
        root_index,
    })
}

/// The routes of each region's arms and its seat.
fn check_routes(t: &Tables, meter: &mut Meter) -> Result<(), Malformed> {
    for (row, region) in t.regions.iter().enumerate() {
        meter.charge(region.arms.len as usize, Table::Regions, row)?;
        let mut created = false;
        for arm in region.arms.iter() {
            // The view's checks found every arm in range and owned.
            let Some(one) = t.arms.get(arm.index()) else { continue };
            if one.route != ArmRoute::Created {
                continue;
            }
            created = true;
            if !matches!(region.kind, RegionKind::If | RegionKind::Hidden | RegionKind::Match | RegionKind::Use | RegionKind::For) {
                return Err(malformed(Table::Arms, arm.index(), "route", Problem::WrongKind));
            }
        }
        let seated = created || region.kind == RegionKind::Children;
        if region.seat.is_some() != seated {
            return Err(malformed(Table::Regions, row, "seat", Problem::WrongKind));
        }
        if let Some(seat) = region.seat {
            check_seat(t, region.component, region.object, seat, Table::Regions, row)?;
        }
    }
    Ok(())
}

/// A seat's sibling is an object of the holder's component, not the
/// holder.
fn check_seat(t: &Tables, component: ComponentId, holder: ObjectId, seat: Seat, table: Table, row: usize) -> Result<(), Malformed> {
    let Some(after) = seat.after else { return Ok(()) };
    let objects = t.components.get(component.index()).map_or(0, |c| c.objects);
    if after.0 >= objects {
        return Err(malformed(table, row, "after", Problem::OutOfRange));
    }
    if after == holder {
        return Err(malformed(table, row, "after", Problem::WrongKind));
    }
    Ok(())
}

/// The elements, their objects and their constants, and which element
/// makes each object the plan names.
fn check_element_rows(t: &Tables, meter: &mut Meter) -> Result<Made, Malformed> {
    let mut last: Option<ComponentId> = None;
    // Each element's objects, then each object's constants, follow the
    // previous one's: the ranges tile their tables.
    let mut next_object: u32 = 0;
    let mut next_constant: u32 = 0;
    let mut named: Vec<(ComponentId, ObjectId, ElementId, u32)> = Vec::new();
    for (row, element) in t.elements.iter().enumerate() {
        meter.charge(1, Table::Elements, row)?;
        let Some(component) = t.components.get(element.component.index()) else {
            return Err(malformed(Table::Elements, row, "component", Problem::OutOfRange));
        };
        if last.is_some_and(|last| last > element.component) {
            return Err(malformed(Table::Elements, row, "component", Problem::OutOfOrder));
        }
        last = Some(element.component);
        match element.at {
            ElementAt::Arm(arm) => {
                let Some(one) = t.arms.get(arm.index()) else {
                    return Err(malformed(Table::Elements, row, "at", Problem::OutOfRange));
                };
                if t.regions.get(one.region.index()).is_none_or(|region| region.component != element.component) {
                    return Err(malformed(Table::Elements, row, "at", Problem::NotOwned));
                }
                if !one.is_created_object() {
                    return Err(malformed(Table::Elements, row, "at", Problem::WrongKind));
                }
            }
            ElementAt::Instance { holder, seat } => {
                if holder.0 >= component.objects {
                    return Err(malformed(Table::Elements, row, "holder", Problem::OutOfRange));
                }
                check_seat(t, element.component, holder, seat, Table::Elements, row)?;
            }
            ElementAt::Under { element: above, position } => {
                if above.index() >= row {
                    return Err(malformed(Table::Elements, row, "at", Problem::ParentNotEarlier));
                }
                let Some(parent) = t.elements.get(above.index()) else {
                    return Err(malformed(Table::Elements, row, "at", Problem::OutOfRange));
                };
                if parent.component != element.component {
                    return Err(malformed(Table::Elements, row, "at", Problem::NotOwned));
                }
                if position >= parent.objects.len {
                    return Err(malformed(Table::Elements, row, "position", Problem::OutOfRange));
                }
                if position > 0
                    && parent
                        .objects
                        .start
                        .checked_add(position)
                        .and_then(|at| t.element_objects.get(at as usize))
                        .is_some_and(|one| one.parent.is_none())
                {
                    return Err(malformed(Table::Elements, row, "position", Problem::WrongKind));
                }
            }
        }
        if element.objects.start != next_object {
            return Err(malformed(Table::Elements, row, "objects", Problem::NotOwned));
        }
        if !element.objects.within(t.element_objects.len()) {
            return Err(malformed(Table::Elements, row, "objects", Problem::OutOfRange));
        }
        if element.objects.len == 0 {
            return Err(malformed(Table::Elements, row, "objects", Problem::WrongCount));
        }
        next_object = element.objects.end().unwrap_or(u32::MAX);
        let id = ElementId(u32::try_from(row).unwrap_or(u32::MAX));
        for (position, at) in element.objects.iter().enumerate() {
            meter.charge(1, Table::ElementObjects, at.index())?;
            let object_row = at.index();
            let Some(object) = t.element_objects.get(object_row) else {
                return Err(malformed(Table::ElementObjects, object_row, "parent", Problem::OutOfRange));
            };
            match (position, object.parent) {
                (0, None) => {}
                (0, Some(_)) => return Err(malformed(Table::ElementObjects, object_row, "parent", Problem::WrongKind)),
                (_, None) => {
                    // A parentless definition part (such as a transition
                    // interpolator) at `position > 0` is never a named
                    // element object.
                    if object.object.is_some() {
                        return Err(malformed(Table::ElementObjects, object_row, "parent", Problem::WrongKind));
                    }
                }
                (_, Some(parent)) => {
                    if parent as usize >= position {
                        return Err(malformed(Table::ElementObjects, object_row, "parent", Problem::ParentNotEarlier));
                    }
                    if parent > 0
                        && element
                            .objects
                            .start
                            .checked_add(parent)
                            .and_then(|at| t.element_objects.get(at as usize))
                            .is_some_and(|one| one.parent.is_none())
                    {
                        return Err(malformed(Table::ElementObjects, object_row, "parent", Problem::WrongKind));
                    }
                }
            }
            if let Some(name) = object.object {
                if name.0 >= component.objects {
                    return Err(malformed(Table::ElementObjects, object_row, "object", Problem::OutOfRange));
                }
                named.push((element.component, name, id, u32::try_from(position).unwrap_or(u32::MAX)));
            }
            if object.constants.start != next_constant {
                return Err(malformed(Table::ElementObjects, object_row, "constants", Problem::NotOwned));
            }
            if !object.constants.within(t.constants.len()) {
                return Err(malformed(Table::ElementObjects, object_row, "constants", Problem::OutOfRange));
            }
            next_constant = object.constants.end().unwrap_or(u32::MAX);
            for constant in object.constants.iter() {
                meter.charge(1, Table::Constants, constant.index())?;
                let Some(one) = t.constants.get(constant.index()) else { continue };
                let fits = match &one.value {
                    EngineValue::Number(number) if !number.is_finite() => {
                        return Err(malformed(Table::Constants, constant.index(), "value", Problem::NotFinite));
                    }
                    EngineValue::Number(_) | EngineValue::Unsigned(_) | EngineValue::Bool(_) | EngineValue::Color(_) | EngineValue::Bytes(_) => true,
                    EngineValue::Text(text) | EngineValue::Asset(text) => text.index() < t.strings.len(),
                    EngineValue::Object(position) => *position < element.objects.len,
                };
                if !fits {
                    return Err(malformed(Table::Constants, constant.index(), "value", Problem::OutOfRange));
                }
            }
        }
    }
    // Every object and constant is some element's.
    if next_object as usize != t.element_objects.len() {
        return Err(malformed(Table::ElementObjects, next_object as usize, "element", Problem::NotOwned));
    }
    if next_constant as usize != t.constants.len() {
        return Err(malformed(Table::Constants, next_constant as usize, "object", Problem::NotOwned));
    }
    // An object the plan names is made once.
    meter.charge(named.len(), Table::ElementObjects, 0)?;
    crate::compact_sort::sort_unstable(&mut named);
    if let Some(pair) = named.windows(2).find(|pair| matches!(pair, [one, two] if one.0 == two.0 && one.1 == two.1)) {
        let element = pair.iter().map(|(_, _, element, _)| *element).max().unwrap_or(ElementId(0));
        return Err(malformed(Table::Elements, element.index(), "objects", Problem::Duplicate));
    }
    Ok(Made { named })
}

/// Each created arm has one element at it, and shows its first object.
fn check_roots(t: &Tables, meter: &mut Meter) -> Result<(), Malformed> {
    let mut roots: Vec<Option<usize>> = vec![None; t.arms.len()];
    meter.charge(t.arms.len(), Table::Arms, 0)?;
    for (row, element) in t.elements.iter().enumerate() {
        let ElementAt::Arm(arm) = element.at else { continue };
        let Some(root) = roots.get_mut(arm.index()) else { continue };
        if root.is_some() {
            return Err(malformed(Table::Elements, row, "at", Problem::Duplicate));
        }
        *root = Some(row);
    }
    for (row, arm) in t.arms.iter().enumerate() {
        if !arm.is_created_object() {
            continue;
        }
        let Some(root) = roots.get(row).copied().flatten() else {
            return Err(malformed(Table::Arms, row, "route", Problem::WrongCount));
        };
        let first = t
            .elements
            .get(root)
            .and_then(|element| t.element_objects.get(element.objects.start as usize))
            .and_then(|object| object.object);
        if !matches!(arm.shows, Shows::Object(shown) if Some(shown) == first) {
            return Err(malformed(Table::Arms, row, "shows", Problem::WrongKind));
        }
    }
    Ok(())
}

/// Every component shown by a created arm (`ArmRoute::Created` with
/// `Shows::Component`) is wholly made: it names no object of the scene file
/// other than `ObjectId(0)` (the top of its view), `ObjectId(0)` is not
/// made by an element, every `ElementAt::Instance` root has holder
/// `ObjectId(0)` and no file sibling, every arm of every region in it is on
/// the created route, every binding targets a made object, and it holds no
/// file-route input.
fn check_placed(t: &Tables, made: &Made, has_site: &[bool], has_targets: &[bool], meter: &mut Meter) -> Result<Vec<bool>, Malformed> {
    meter.charge(t.arms.len().saturating_add(t.components.len()), Table::Arms, 0)?;
    let mut placed = vec![false; t.components.len()];
    let mut any = false;
    for arm in &t.arms {
        if arm.route == ArmRoute::Created
            && let Shows::Component { component, .. } = arm.shows
            && let Some(mark) = placed.get_mut(component.index())
        {
            *mark = true;
            any = true;
        }
        if let Some(slot) = arm.slot
            && let Some(mark) = placed.get_mut(slot.component.index())
        {
            *mark = true;
            any = true;
        }
    }
    if !any {
        return Ok(placed);
    }
    let is_placed = |component: ComponentId| placed.get(component.index()).copied().unwrap_or(false);
    let steps = made.steps().saturating_add(1);
    for (row, component) in t.components.iter().enumerate() {
        meter.charge(1, Table::Components, row)?;
        if placed.get(row).copied().unwrap_or(false) && component.root != ObjectId(0) {
            return Err(malformed(Table::Components, row, "root", Problem::WrongKind));
        }
    }
    for (row, element) in t.elements.iter().enumerate() {
        if !is_placed(element.component) {
            continue;
        }
        meter.charge(steps, Table::Elements, row)?;
        for object_id in element.objects.iter() {
            meter.charge(1, Table::ElementObjects, object_id.index())?;
            if t.element_objects.get(object_id.index()).is_some_and(|obj| obj.object == Some(ObjectId(0))) {
                return Err(malformed(Table::ElementObjects, object_id.index(), "object", Problem::WrongKind));
            }
        }
        if let ElementAt::Instance { holder, seat } = element.at {
            if holder != ObjectId(0) {
                return Err(malformed(Table::Elements, row, "holder", Problem::WrongKind));
            }
            if seat.after.is_some_and(|after| made.element_of(element.component, after).is_none()) {
                return Err(malformed(Table::Elements, row, "seat", Problem::WrongKind));
            }
        }
    }
    for (row, region) in t.regions.iter().enumerate() {
        if !is_placed(region.component) {
            continue;
        }
        meter.charge(steps.saturating_mul(2).saturating_add(region.arms.len as usize), Table::Regions, row)?;
        if region.object != ObjectId(0) && made.element_of(region.component, region.object).is_none() {
            return Err(malformed(Table::Regions, row, "object", Problem::WrongKind));
        }
        if region.seat.and_then(|seat| seat.after).is_some_and(|after| made.element_of(region.component, after).is_none()) {
            return Err(malformed(Table::Regions, row, "seat", Problem::WrongKind));
        }
        for arm in region.arms.iter() {
            if t.arms.get(arm.index()).is_some_and(|one| one.route != ArmRoute::Created) {
                return Err(malformed(Table::Arms, arm.index(), "route", Problem::WrongKind));
            }
        }
    }
    for (row, binding) in t.bindings.iter().enumerate() {
        if !is_placed(binding.component) {
            continue;
        }
        meter.charge(steps, Table::Bindings, row)?;
        let site = has_site.get(row).copied().unwrap_or(false);
        let root_made = binding.object == ObjectId(0) && has_targets.get(row).copied().unwrap_or(false);
        let root_system_bar = binding.object == ObjectId(0)
            && t.string(binding.key).is_some_and(crate::property::words::is_system_bar_key);
        if made.element_of(binding.component, binding.object).is_none() && !site && !root_made && !root_system_bar {
            return Err(malformed(Table::Bindings, row, "object", Problem::WrongKind));
        }
    }
    let mut motion_input_flags = vec![false; t.inputs.len()];
    for mi in &t.motion_inputs {
        meter.charge(1, Table::MotionInputs, 0)?;
        if let Some(slot) = motion_input_flags.get_mut(mi.input.index()) {
            *slot = true;
        }
    }
    for (row, input) in t.inputs.iter().enumerate() {
        meter.charge(1, Table::Inputs, row)?;
        if is_placed(input.component) && !motion_input_flags.get(row).copied().unwrap_or(false) {
            return Err(malformed(Table::Inputs, row, "object", Problem::WrongKind));
        }
    }
    for (row, handler) in t.handlers.iter().enumerate() {
        if !is_placed(handler.component) {
            continue;
        }
        meter.charge(steps, Table::Handlers, row)?;
        if handler.object != ObjectId(0) && made.element_of(handler.component, handler.object).is_none() {
            return Err(malformed(Table::Handlers, row, "object", Problem::WrongKind));
        }
    }
    for (row, event) in t.engine_events.iter().enumerate() {
        if !is_placed(event.component) {
            continue;
        }
        meter.charge(steps, Table::EngineEvents, row)?;
        if event.object != ObjectId(0) && made.element_of(event.component, event.object).is_none() {
            return Err(malformed(Table::EngineEvents, row, "object", Problem::WrongKind));
        }
    }
    for (row, island) in t.islands.iter().enumerate() {
        if !is_placed(island.component) {
            continue;
        }
        meter.charge(steps, Table::Islands, row)?;
        if island.object != ObjectId(0) && made.element_of(island.component, island.object).is_none() {
            return Err(malformed(Table::Islands, row, "object", Problem::WrongKind));
        }
    }
    for (row, control) in t.swipe_controls.iter().enumerate() {
        if !is_placed(control.component) {
            continue;
        }
        meter.charge(steps, Table::SwipeControls, row)?;
        if control.object != ObjectId(0) && made.element_of(control.component, control.object).is_none() {
            return Err(malformed(Table::SwipeControls, row, "object", Problem::WrongKind));
        }
    }
    Ok(placed)
}

/// No two seats of one holder share an order; an instance's holder is an
/// object the scene file holds; and the content made with an instance in
/// one holder is listed in the order of its seats. A sibling an element
/// makes is checked with the content ([`check_made_seats`]).
fn check_seats(t: &Tables, made: &Made, meter: &mut Meter) -> Result<(), Malformed> {
    // Each seat: its holder, its order, and where it is said (0 a region,
    // 1 an element) with the row, so the later one is named.
    let mut seats: Vec<(ComponentId, ObjectId, u32, u8, usize)> = Vec::new();
    for (row, region) in t.regions.iter().enumerate() {
        if let Some(seat) = region.seat {
            meter.charge(1, Table::Regions, row)?;
            seats.push((region.component, region.object, seat.order, 0, row));
        }
    }
    // Each instance's root: its holder, its row and its order.
    let mut roots: Vec<(ComponentId, ObjectId, usize, u32)> = Vec::new();
    for (row, element) in t.elements.iter().enumerate() {
        if let ElementAt::Instance { holder, seat } = element.at {
            meter.charge(made.steps(), Table::Elements, row)?;
            if made.element_of(element.component, holder).is_some() {
                return Err(malformed(Table::Elements, row, "holder", Problem::WrongKind));
            }
            seats.push((element.component, holder, seat.order, 1, row));
            roots.push((element.component, holder, row, seat.order));
        }
    }
    meter.charge(roots.len().saturating_mul(search_steps(roots.len())), Table::Elements, 0)?;
    crate::compact_sort::sort_unstable(&mut roots);
    let backward = roots.windows(2).find_map(|pair| match pair {
        [one, two] if (one.0, one.1) == (two.0, two.1) && one.3 > two.3 => Some(two.2),
        _ => None,
    });
    if let Some(row) = backward {
        return Err(malformed(Table::Elements, row, "seat", Problem::OutOfOrder));
    }
    meter.charge(seats.len().saturating_mul(search_steps(seats.len())), Table::Regions, 0)?;
    crate::compact_sort::sort_unstable(&mut seats);
    let twice = seats.windows(2).find_map(|pair| match pair {
        [one, two] if (one.0, one.1, one.2) == (two.0, two.1, two.2) => Some(*two),
        _ => None,
    });
    match twice {
        Some((_, _, _, 0, row)) => Err(malformed(Table::Regions, row, "seat", Problem::Duplicate)),
        Some((_, _, _, _, row)) => Err(malformed(Table::Elements, row, "seat", Problem::Duplicate)),
        None => Ok(()),
    }
}

/// Whose content an element is: its instance's, or an arm's.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Whose {
    Instance,
    Arm(ArmId),
}

fn whose(content: &Content, element: ElementId) -> Option<Whose> {
    if content.instance_places.get(element.index()).copied().flatten().is_some() {
        return Some(Whose::Instance);
    }
    content.places.get(element.index()).copied().flatten().map(|(arm, _)| Whose::Arm(arm))
}

/// The plan's object that the object at `position` of `element` is made
/// in: its parent among the element's objects, or the element's place.
/// `None` when the plan names no such object.
fn made_in(t: &Tables, element: ElementId, position: u32) -> Option<ObjectId> {
    let row = t.elements.get(element.index())?;
    if position > 0 {
        let parent = t.element_objects.get(row.objects.start.checked_add(position)? as usize)?.parent?;
        return t.element_objects.get(row.objects.start.checked_add(parent)? as usize)?.object;
    }
    match row.at {
        ElementAt::Arm(arm) => Some(t.regions.get(t.arms.get(arm.index())?.region.index())?.object),
        ElementAt::Instance { holder, .. } => Some(holder),
        ElementAt::Under { element: above, position } => {
            let above = t.elements.get(above.index())?;
            t.element_objects.get(above.objects.start.checked_add(position)? as usize)?.object
        }
    }
}

/// A seat whose sibling an element makes: the sibling is a child of the
/// seat's holder, and is made whenever the seat's content is and before it.
/// For a region, the sibling is made with its holder's content (with the
/// instance when the scene file holds the holder) and not by one of the
/// region's own arms. For a root made with the instance, it is the first
/// object of a root listed before it. Run once the content is worked out
/// ([`content`]); charged per seat.
pub(crate) fn check_made_seats(t: &Tables, made: &Made, content: &Content, meter: &mut Meter) -> Result<(), Malformed> {
    for (row, region) in t.regions.iter().enumerate() {
        let Some(after) = region.seat.and_then(|seat| seat.after) else { continue };
        meter.charge(made.steps().saturating_mul(2).saturating_add(1), Table::Regions, row)?;
        let Some((element, position)) = made.made_as(region.component, after) else { continue };
        let holder = match made.element_of(region.component, region.object) {
            None => Some(Whose::Instance),
            Some(holder) => whose(content, holder),
        };
        let own = |arm: ArmId| t.arms.get(arm.index()).is_some_and(|one| one.region.index() == row);
        let at = whose(content, element);
        let fits = made_in(t, element, position) == Some(region.object) && at.is_some() && at == holder && !matches!(at, Some(Whose::Arm(arm)) if own(arm));
        if !fits {
            return Err(malformed(Table::Regions, row, "seat", Problem::WrongKind));
        }
    }
    for (row, one) in t.elements.iter().enumerate() {
        let ElementAt::Instance { holder, seat: Seat { after: Some(after), .. } } = one.at else { continue };
        meter.charge(made.steps().saturating_add(1), Table::Elements, row)?;
        let Some((element, position)) = made.made_as(one.component, after) else { continue };
        if element.index() == row || whose(content, element) != Some(Whose::Instance) || made_in(t, element, position) != Some(holder) {
            return Err(malformed(Table::Elements, row, "seat", Problem::WrongKind));
        }
        if element.index() > row {
            return Err(malformed(Table::Elements, row, "seat", Problem::OutOfOrder));
        }
    }
    Ok(())
}

/// Each binding target names a binding and an element of one component,
/// an object of that element and a kind a made object can take; the rows
/// are in order of binding. A binding whose object is made has at least
/// one target. A target need not be on the element that makes the
/// binding's object: a text with no `color` follows the `color` of an
/// element above it, and a text with no size the view's first such text,
/// wherever each is made, and the binding writes every one of them.
fn check_binding_targets(t: &Tables, made: &Made, has_site: &[bool], meter: &mut Meter) -> Result<(), Malformed> {
    let mut last: Option<BindingId> = None;
    for (row, target) in t.binding_targets.iter().enumerate() {
        meter.charge(made.steps(), Table::BindingTargets, row)?;
        let Some(binding) = t.bindings.get(target.binding.index()) else {
            return Err(malformed(Table::BindingTargets, row, "binding", Problem::OutOfRange));
        };
        if last.is_some_and(|last| last > target.binding) {
            return Err(malformed(Table::BindingTargets, row, "binding", Problem::OutOfOrder));
        }
        last = Some(target.binding);
        let Some(element) = t.elements.get(target.element.index()) else {
            return Err(malformed(Table::BindingTargets, row, "element", Problem::OutOfRange));
        };
        if element.component != binding.component {
            return Err(malformed(Table::BindingTargets, row, "element", Problem::NotOwned));
        }
        if target.position >= element.objects.len {
            return Err(malformed(Table::BindingTargets, row, "position", Problem::OutOfRange));
        }
        check_target_kind(t, target.kind, Table::BindingTargets, row)?;
    }
    // A binding whose object is made writes through its targets alone.
    let mut targets = t.binding_targets.iter().map(|target| target.binding).peekable();
    for (row, binding) in t.bindings.iter().enumerate() {
        meter.charge(made.steps(), Table::Bindings, row)?;
        let id = BindingId(u32::try_from(row).unwrap_or(u32::MAX));
        let mut count = 0usize;
        while targets.next_if(|binding| *binding == id).is_some() {
            count = count.saturating_add(1);
        }
        let site = has_site.get(row).copied().unwrap_or(false);
        let host_state = t.string(binding.key).is_some_and(crate::property::words::is_host_state_key);
        if count == 0 && !site && !host_state && made.element_of(binding.component, binding.object).is_some() {
            return Err(malformed(Table::Bindings, row, "object", Problem::WrongCount));
        }
    }
    Ok(())
}

/// A target's `ValueKind`: a face table must be in `t.faces`, and any
/// measure side below `SIDES`.
fn check_target_kind(t: &Tables, kind: ValueKind, table: Table, row: usize) -> Result<(), Malformed> {
    match kind {
        ValueKind::Face(face) if usize::try_from(face).map_or(true, |face| face >= t.faces.len()) => {
            Err(malformed(table, row, "kind", Problem::OutOfRange))
        }
        ValueKind::Points(measure) | ValueKind::Percent(measure) if measure.side >= SIDES => {
            Err(malformed(table, row, "kind", Problem::OutOfRange))
        }
        _ => Ok(()),
    }
}

/// Sorted, distinct `(arm, root, position, property)` tuples given by a
/// placed arm across `site_constants` and `site_targets`, worked out once as
/// the plan loads so the machine can skip the shown component's own writes
/// for those properties in O(log n).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SiteOverrides {
    entries: Vec<(ArmId, u32, u32, u16)>,
}

impl SiteOverrides {
    pub(crate) fn contains(&self, arm: ArmId, root: u32, position: u32, property: u16) -> bool {
        self.entries.binary_search(&(arm, root, position, property)).is_ok()
    }

    pub(crate) fn steps(&self) -> u32 {
        u32::try_from(search_steps(self.entries.len())).unwrap_or(u32::MAX)
    }
}

/// Sorted, distinct `(component, object)` pairs that anchor dedicated use-site
/// bindings (`site_targets` on non-made objects): never a file-held object and
/// never a `Fire` target.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SiteObjects {
    entries: Vec<(ComponentId, ObjectId)>,
}

impl SiteObjects {
    pub(crate) fn contains(&self, component: ComponentId, object: ObjectId) -> bool {
        self.entries.binary_search(&(component, object)).is_ok()
    }

    pub(crate) fn steps(&self) -> usize {
        if self.entries.is_empty() { 0 } else { search_steps(self.entries.len()).saturating_add(1) }
    }
}

/// Check `ArmRow::site`, `site_constants`, and `site_targets`:
/// - every `ArmRow::site` range is in bounds, empty on non-placed arms, and
///   non-empty ranges tile `site_constants` in arm order with nothing left
///   unowned;
/// - every `site_constants` row names a valid root and object position of its
///   owning arm's shown component, with a finite number, valid string/asset
///   id, and never `EngineValue::Object`;
/// - every `site_targets` row is in order of binding, names an in-range
///   `When::Changes` binding and a placed arm of that binding's component, a
///   valid root and object position of the arm's shown component, and a valid
///   `ValueKind`;
/// - a non-made binding with `site_targets` is a dedicated use-site binding:
///   its object is not `ObjectId(0)`, the binding has no `binding_targets`,
///   and its object is not named as a file-held object anywhere else in the
///   plan;
/// - no `(root, position, property)` is given twice for one arm across
///   `site_constants` and `site_targets`.
pub(crate) fn check_site(
    t: &Tables,
    made: &Made,
    content: &Content,
    meter: &mut Meter,
    limits: crate::limits::PlanLimits,
) -> Result<(SiteOverrides, SiteObjects, Vec<Option<(RegionId, ComponentId)>>), Malformed> {
    let roots_of = |component: ComponentId| -> &[ElementId] {
        let Some((start, len)) = content.instance_roots.get(component.index()) else {
            return &[];
        };
        let end = start.saturating_add(*len) as usize;
        content.root_elements.get(*start as usize..end).unwrap_or(&[])
    };

    // Precompute rootless single-use wrapper steps: a component with 0 root
    // elements and exactly 1 region — a placed `RegionKind::Use` on
    // `ObjectId(0)` with 1 arm showing a component — forwards site constants
    // and site targets transparently through to its wrapped single-root leaf.
    let mut single_use_wrappers: Vec<Option<(RegionId, ComponentId)>> = Vec::with_capacity(t.components.len());
    for (comp_idx, comp_row) in t.components.iter().enumerate() {
        meter.charge(1, Table::Components, comp_idx)?;
        let cid = ComponentId(u32::try_from(comp_idx).unwrap_or(u32::MAX));
        let step = if roots_of(cid).is_empty()
            && comp_row.regions.len == 1
            && let Some(region) = t.regions.get(comp_row.regions.start as usize)
            && region.kind == RegionKind::Use
            && region.object == ObjectId(0)
            && region.arms.len == 1
            && let Some(arm) = t.arms.get(region.arms.start as usize)
            && arm.is_placed()
            && let Shows::Component { component: child, .. } = arm.shows
        {
            Some((RegionId(comp_row.regions.start), child))
        } else {
            None
        };
        single_use_wrappers.push(step);
    }

    // Resolve `shown` to the component whose roots `site_constants` /
    // `site_targets` address: `shown` directly when it owns roots, or the
    // single-root leaf reached through a single-use wrapper chain.
    let resolve_site_roots = |shown: ComponentId, table: Table, row: usize, meter: &mut Meter| -> Result<&[ElementId], Malformed> {
        let direct = roots_of(shown);
        if !direct.is_empty() {
            return Ok(direct);
        }
        let mut cur = shown;
        for _ in 0..limits.max_view_depth {
            meter.charge(1, table, row)?;
            let Some((_, next)) = single_use_wrappers.get(cur.index()).copied().flatten() else {
                return Ok(&[]);
            };
            cur = next;
            let roots = roots_of(cur);
            if !roots.is_empty() {
                return Ok(if roots.len() == 1 { roots } else { &[] });
            }
        }
        Ok(&[])
    };

    // `(arm, root, position, property, table_tag (0 = site_constants, 1 = site_targets), row)`
    let mut seen: Vec<(ArmId, u32, u32, u16, u8, usize)> = Vec::with_capacity(t.site_constants.len().saturating_add(t.site_targets.len()));
    let mut next_site: u32 = 0;
    for (row, arm) in t.arms.iter().enumerate() {
        meter.charge(1, Table::Arms, row)?;
        if !arm.site.within(t.site_constants.len()) {
            return Err(malformed(Table::Arms, row, "site", Problem::OutOfRange));
        }
        if !arm.is_placed() {
            if arm.site.len != 0 {
                return Err(malformed(Table::Arms, row, "site", Problem::WrongKind));
            }
            continue;
        }
        if arm.site.len == 0 {
            continue;
        }
        if arm.site.start != next_site {
            return Err(malformed(Table::Arms, row, "site", Problem::NotOwned));
        }
        next_site = arm.site.end().unwrap_or(u32::MAX);
        let Shows::Component { component: shown, .. } = arm.shows else {
            return Err(malformed(Table::Arms, row, "site", Problem::WrongKind));
        };
        let roots = resolve_site_roots(shown, Table::Arms, row, meter)?;
        let arm_id = ArmId(u32::try_from(row).unwrap_or(u32::MAX));
        for sc_id in arm.site.iter() {
            let sc_row = sc_id.index();
            meter.charge(1, Table::SiteConstants, sc_row)?;
            let Some(sc) = t.site_constants.get(sc_row) else {
                return Err(malformed(Table::SiteConstants, sc_row, "arm", Problem::OutOfRange));
            };
            let Some(&root_el) = roots.get(sc.root as usize) else {
                return Err(malformed(Table::SiteConstants, sc_row, "root", Problem::OutOfRange));
            };
            let objects_len = t.elements.get(root_el.index()).map_or(0, |el| el.objects.len);
            if sc.position >= objects_len {
                return Err(malformed(Table::SiteConstants, sc_row, "position", Problem::OutOfRange));
            }
            match &sc.value {
                EngineValue::Number(number) if !number.is_finite() => {
                    return Err(malformed(Table::SiteConstants, sc_row, "value", Problem::NotFinite));
                }
                EngineValue::Object(_) => {
                    return Err(malformed(Table::SiteConstants, sc_row, "value", Problem::WrongKind));
                }
                EngineValue::Text(text) | EngineValue::Asset(text) if text.index() >= t.strings.len() => {
                    return Err(malformed(Table::SiteConstants, sc_row, "value", Problem::OutOfRange));
                }
                EngineValue::Number(_)
                | EngineValue::Unsigned(_)
                | EngineValue::Bool(_)
                | EngineValue::Color(_)
                | EngineValue::Text(_)
                | EngineValue::Asset(_)
                | EngineValue::Bytes(_) => {}
            }
            seen.push((arm_id, sc.root, sc.position, sc.property, 0, sc_row));
        }
    }
    if next_site as usize != t.site_constants.len() {
        return Err(malformed(Table::SiteConstants, next_site as usize, "arm", Problem::NotOwned));
    }

    let made_steps = made.steps().saturating_add(1);
    let bt_steps = search_steps(t.binding_targets.len()).saturating_add(1);
    let mut has_site = if t.site_targets.is_empty() { Vec::new() } else { vec![false; t.bindings.len()] };
    // Non-made `(component, object, first_site_target_row)` anchors of `site_targets`.
    let mut site_objects: Vec<(ComponentId, ObjectId, usize)> = Vec::new();
    let mut last_binding: Option<BindingId> = None;
    for (row, target) in t.site_targets.iter().enumerate() {
        meter.charge(made_steps.saturating_add(bt_steps), Table::SiteTargets, row)?;
        let Some(binding) = t.bindings.get(target.binding.index()) else {
            return Err(malformed(Table::SiteTargets, row, "binding", Problem::OutOfRange));
        };
        if binding.when == When::EveryFrame {
            return Err(malformed(Table::SiteTargets, row, "binding", Problem::WrongKind));
        }
        if last_binding.is_some_and(|last| last > target.binding) {
            return Err(malformed(Table::SiteTargets, row, "binding", Problem::OutOfOrder));
        }
        last_binding = Some(target.binding);
        if let Some(mark) = has_site.get_mut(target.binding.index()) {
            *mark = true;
        }
        if made.element_of(binding.component, binding.object).is_none() {
            if binding.object == ObjectId(0) || !t.binding_targets_of(target.binding).is_empty() {
                return Err(malformed(Table::SiteTargets, row, "binding", Problem::WrongKind));
            }
            site_objects.push((binding.component, binding.object, row));
        }
        let Some(arm) = t.arms.get(target.arm.index()) else {
            return Err(malformed(Table::SiteTargets, row, "arm", Problem::OutOfRange));
        };
        if t.regions.get(arm.region.index()).is_none_or(|region| region.component != binding.component) {
            return Err(malformed(Table::SiteTargets, row, "arm", Problem::NotOwned));
        }
        if !arm.is_placed() {
            return Err(malformed(Table::SiteTargets, row, "arm", Problem::WrongKind));
        }
        let Shows::Component { component: shown, .. } = arm.shows else {
            return Err(malformed(Table::SiteTargets, row, "arm", Problem::WrongKind));
        };
        let roots = resolve_site_roots(shown, Table::SiteTargets, row, meter)?;
        let Some(&root_el) = roots.get(target.root as usize) else {
            return Err(malformed(Table::SiteTargets, row, "root", Problem::OutOfRange));
        };
        let objects_len = t.elements.get(root_el.index()).map_or(0, |el| el.objects.len);
        if target.position >= objects_len {
            return Err(malformed(Table::SiteTargets, row, "position", Problem::OutOfRange));
        }
        check_target_kind(t, target.kind, Table::SiteTargets, row)?;
        seen.push((target.arm, target.root, target.position, target.property, 1, row));
    }

    if !site_objects.is_empty() {
        meter.charge(site_objects.len().saturating_mul(search_steps(site_objects.len())), Table::SiteTargets, 0)?;
        crate::compact_sort::sort_unstable(&mut site_objects);
        site_objects.dedup_by(|later, earlier| earlier.0 == later.0 && earlier.1 == later.1);
        let lookup = search_steps(site_objects.len()).saturating_add(1);
        let reject_if_site = |component: ComponentId, object: ObjectId, meter: &mut Meter| -> Result<(), Malformed> {
            meter.charge(lookup, Table::SiteTargets, 0)?;
            if let Ok(at) = site_objects.binary_search_by_key(&(component, object), |&(c, o, _)| (c, o))
                && let Some(&(_, _, first_row)) = site_objects.get(at)
            {
                return Err(malformed(Table::SiteTargets, first_row, "binding", Problem::WrongKind));
            }
            Ok(())
        };
        for (b_row, binding) in t.bindings.iter().enumerate() {
            if !has_site.get(b_row).copied().unwrap_or(false) {
                reject_if_site(binding.component, binding.object, meter)?;
            }
        }
        for region in &t.regions {
            reject_if_site(region.component, region.object, meter)?;
            if let Some(after) = region.seat.and_then(|seat| seat.after) {
                reject_if_site(region.component, after, meter)?;
            }
        }
        for element in &t.elements {
            if let ElementAt::Instance { holder, seat } = element.at {
                reject_if_site(element.component, holder, meter)?;
                if let Some(after) = seat.after {
                    reject_if_site(element.component, after, meter)?;
                }
            }
        }
        for arm in &t.arms {
            if let Shows::Object(object) = arm.shows
                && let Some(region) = t.regions.get(arm.region.index())
            {
                reject_if_site(region.component, object, meter)?;
            }
        }
        for handler in &t.handlers {
            reject_if_site(handler.component, handler.object, meter)?;
        }
        for input in &t.inputs {
            reject_if_site(input.component, input.object, meter)?;
        }
        for event in &t.engine_events {
            reject_if_site(event.component, event.object, meter)?;
        }
        for island in &t.islands {
            reject_if_site(island.component, island.object, meter)?;
        }
        for control in &t.swipe_controls {
            reject_if_site(control.component, control.object, meter)?;
        }
    }

    meter.charge(seen.len().saturating_mul(search_steps(seen.len())), Table::SiteTargets, 0)?;
    crate::compact_sort::sort_unstable(&mut seen);
    if let Some(dup) = seen.windows(2).find_map(|pair| match pair {
        [a, b] if (a.0, a.1, a.2, a.3) == (b.0, b.1, b.2, b.3) => Some((b.4, b.5)),
        _ => None,
    }) {
        let table = if dup.0 == 0 { Table::SiteConstants } else { Table::SiteTargets };
        return Err(malformed(table, dup.1, "property", Problem::Duplicate));
    }
    let entries = seen.into_iter().map(|(arm, root, position, property, ..)| (arm, root, position, property)).collect();
    let site_entries = site_objects.into_iter().map(|(component, object, _)| (component, object)).collect();
    Ok((SiteOverrides { entries }, SiteObjects { entries: site_entries }, single_use_wrappers))
}

/// Check `exit_animations`, `exit_objects`, `exit_constants`, and
/// `exit_targets`, and build the O(1) element-to-exit lookup table:
/// - `exit_animations` rows are strictly ascending by `element`, each naming
///   a root element (`ElementAt::Arm` or `ElementAt::Instance`);
/// - `objects`, `constants`, and `targets` ranges tile their tables with
///   nothing left unowned, and each exit animation has at least one object,
///   at least one target, and `definition < objects.len`;
/// - each constant's value is finite and in range (`EngineValue::Object`
///   within `objects.len`);
/// - each target names an object of `element` or of an element made under it
///   (`ElementAt::Under` chain).
pub(crate) fn check_exit_animations(t: &Tables, meter: &mut Meter) -> Result<Vec<Option<ExitAnimationId>>, Malformed> {
    let mut by_element: Vec<Option<ExitAnimationId>> = vec![None; t.elements.len()];
    if t.exit_animations.is_empty() && t.exit_objects.is_empty() && t.exit_constants.is_empty() && t.exit_targets.is_empty() {
        return Ok(by_element);
    }
    // Precompute the root element of every element (since `ElementAt::Under`
    // always names an earlier row of `t.elements`, one linear pass suffices).
    let mut root_of: Vec<ElementId> = Vec::with_capacity(t.elements.len());
    for (row, element) in t.elements.iter().enumerate() {
        meter.charge(1, Table::Elements, row)?;
        let id = ElementId(u32::try_from(row).unwrap_or(u32::MAX));
        let root = match element.at {
            ElementAt::Arm(_) | ElementAt::Instance { .. } => id,
            ElementAt::Under { element: above, .. } => root_of.get(above.index()).copied().unwrap_or(id),
        };
        root_of.push(root);
    }
    let mut last: Option<ElementId> = None;
    let mut next_object: u32 = 0;
    let mut next_constant: u32 = 0;
    let mut next_target: u32 = 0;
    for (row, exit) in t.exit_animations.iter().enumerate() {
        meter.charge(1, Table::ExitAnimations, row)?;
        let Some(element) = t.elements.get(exit.element.index()) else {
            return Err(malformed(Table::ExitAnimations, row, "element", Problem::OutOfRange));
        };
        if !matches!(element.at, ElementAt::Arm(_) | ElementAt::Instance { .. }) {
            return Err(malformed(Table::ExitAnimations, row, "element", Problem::WrongKind));
        }
        if let Some(prev) = last {
            if exit.element == prev {
                return Err(malformed(Table::ExitAnimations, row, "element", Problem::Duplicate));
            }
            if exit.element < prev {
                return Err(malformed(Table::ExitAnimations, row, "element", Problem::OutOfOrder));
            }
        }
        last = Some(exit.element);
        if exit.objects.start != next_object {
            return Err(malformed(Table::ExitAnimations, row, "objects", Problem::NotOwned));
        }
        if !exit.objects.within(t.exit_objects.len()) {
            return Err(malformed(Table::ExitAnimations, row, "objects", Problem::OutOfRange));
        }
        if exit.objects.len == 0 {
            return Err(malformed(Table::ExitAnimations, row, "objects", Problem::WrongCount));
        }
        if exit.definition >= exit.objects.len {
            return Err(malformed(Table::ExitAnimations, row, "definition", Problem::OutOfRange));
        }
        next_object = exit.objects.end().unwrap_or(u32::MAX);
        for obj_id in exit.objects.iter() {
            let obj_row = obj_id.index();
            meter.charge(1, Table::ExitObjects, obj_row)?;
            let Some(obj) = t.exit_objects.get(obj_row) else {
                return Err(malformed(Table::ExitObjects, obj_row, "constants", Problem::OutOfRange));
            };
            if obj.constants.start != next_constant {
                return Err(malformed(Table::ExitObjects, obj_row, "constants", Problem::NotOwned));
            }
            if !obj.constants.within(t.exit_constants.len()) {
                return Err(malformed(Table::ExitObjects, obj_row, "constants", Problem::OutOfRange));
            }
            next_constant = obj.constants.end().unwrap_or(u32::MAX);
            for constant in obj.constants.iter() {
                let const_row = constant.index();
                meter.charge(1, Table::ExitConstants, const_row)?;
                let Some(one) = t.exit_constants.get(const_row) else { continue };
                let fits = match &one.value {
                    EngineValue::Number(number) if !number.is_finite() => {
                        return Err(malformed(Table::ExitConstants, const_row, "value", Problem::NotFinite));
                    }
                    EngineValue::Number(_)
                    | EngineValue::Unsigned(_)
                    | EngineValue::Bool(_)
                    | EngineValue::Color(_)
                    | EngineValue::Bytes(_) => true,
                    EngineValue::Text(text) | EngineValue::Asset(text) => text.index() < t.strings.len(),
                    EngineValue::Object(position) => *position < exit.objects.len,
                };
                if !fits {
                    return Err(malformed(Table::ExitConstants, const_row, "value", Problem::OutOfRange));
                }
            }
        }
        if exit.targets.start != next_target {
            return Err(malformed(Table::ExitAnimations, row, "targets", Problem::NotOwned));
        }
        if !exit.targets.within(t.exit_targets.len()) {
            return Err(malformed(Table::ExitAnimations, row, "targets", Problem::OutOfRange));
        }
        if exit.targets.len == 0 {
            return Err(malformed(Table::ExitAnimations, row, "targets", Problem::WrongCount));
        }
        next_target = exit.targets.end().unwrap_or(u32::MAX);
        for target_id in exit.targets.iter() {
            let target_row = target_id.index();
            meter.charge(1, Table::ExitTargets, target_row)?;
            let Some(target) = t.exit_targets.get(target_row) else {
                return Err(malformed(Table::ExitTargets, target_row, "element", Problem::OutOfRange));
            };
            let Some(target_el) = t.elements.get(target.element.index()) else {
                return Err(malformed(Table::ExitTargets, target_row, "element", Problem::OutOfRange));
            };
            if root_of.get(target.element.index()).copied() != Some(exit.element) {
                return Err(malformed(Table::ExitTargets, target_row, "element", Problem::NotOwned));
            }
            if target.position >= target_el.objects.len {
                return Err(malformed(Table::ExitTargets, target_row, "position", Problem::OutOfRange));
            }
        }
        if let Some(slot) = by_element.get_mut(exit.element.index()) {
            *slot = Some(ExitAnimationId(u32::try_from(row).unwrap_or(u32::MAX)));
        }
    }
    if next_object as usize != t.exit_objects.len() {
        return Err(malformed(Table::ExitObjects, next_object as usize, "exit", Problem::NotOwned));
    }
    if next_constant as usize != t.exit_constants.len() {
        return Err(malformed(Table::ExitConstants, next_constant as usize, "object", Problem::NotOwned));
    }
    if next_target as usize != t.exit_targets.len() {
        return Err(malformed(Table::ExitTargets, next_target as usize, "exit", Problem::NotOwned));
    }
    Ok(by_element)
}

/// Check `follows`, `follow_parts`, `follow_constants`, and `follow_targets`:
/// - `follows` rows are in ascending order of in-range `component`;
/// - `arm`, when present, is an in-range inline created object arm of `component`;
/// - `parts` is non-empty, tiles `follow_parts` in order, and `animation < parts.len`;
/// - each part's `constants` tiles `follow_constants` in order, with finite numbers,
///   in-range strings/assets, and `EngineValue::Object(pos)` naming an earlier part
///   of the same follow (`pos < part_index`);
/// - `targets` is non-empty, tiles `follow_targets` in order;
/// - every `FollowRef` names either a non-made, non-site file object of `component`
///   (refused on wholly-made/placed components) or an in-range `(element, position)`
///   owned by `component`; each target's lifetime matches `follow.arm`.
pub(crate) fn check_follows(
    t: &Tables,
    made: &Made,
    content: &Content,
    placed: &[bool],
    site_objects: &SiteObjects,
    meter: &mut Meter,
) -> Result<(), Malformed> {
    let mut last_component: Option<ComponentId> = None;
    let mut next_part: u32 = 0;
    let mut next_constant: u32 = 0;
    let mut next_target: u32 = 0;
    let check_ref = |r: FollowRef,
                     component: ComponentId,
                     is_placed: bool,
                     table: Table,
                     row: usize,
                     field: &'static str,
                     meter: &mut Meter|
     -> Result<(), Malformed> {
        meter.charge(made.steps().saturating_add(site_objects.steps()).saturating_add(1), table, row)?;
        match r {
            FollowRef::File(object) => {
                if is_placed {
                    return Err(malformed(table, row, field, Problem::WrongKind));
                }
                let Some(comp) = t.components.get(component.index()) else {
                    return Err(malformed(table, row, field, Problem::OutOfRange));
                };
                if object.0 >= comp.objects {
                    return Err(malformed(table, row, field, Problem::OutOfRange));
                }
                if made.made_as(component, object).is_some() || site_objects.contains(component, object) {
                    return Err(malformed(table, row, field, Problem::WrongKind));
                }
                Ok(())
            }
            FollowRef::Made { element, position } => {
                let Some(el) = t.elements.get(element.index()) else {
                    return Err(malformed(table, row, field, Problem::OutOfRange));
                };
                if el.component != component {
                    return Err(malformed(table, row, field, Problem::NotOwned));
                }
                if position >= el.objects.len {
                    return Err(malformed(table, row, field, Problem::OutOfRange));
                }
                Ok(())
            }
            FollowRef::Presentation => {
                if table == Table::Follows {
                    Ok(())
                } else {
                    Err(malformed(table, row, field, Problem::WrongKind))
                }
            }
        }
    };
    for (row, follow) in t.follows.iter().enumerate() {
        meter.charge(1, Table::Follows, row)?;
        if follow.component.index() >= t.components.len() {
            return Err(malformed(Table::Follows, row, "component", Problem::OutOfRange));
        }
        if last_component.is_some_and(|prev| prev > follow.component) {
            return Err(malformed(Table::Follows, row, "component", Problem::OutOfOrder));
        }
        last_component = Some(follow.component);
        if let Some(arm_id) = follow.arm {
            let Some(arm) = t.arms.get(arm_id.index()) else {
                return Err(malformed(Table::Follows, row, "arm", Problem::OutOfRange));
            };
            let Some(region) = t.regions.get(arm.region.index()) else {
                return Err(malformed(Table::Follows, row, "arm", Problem::OutOfRange));
            };
            if region.component != follow.component {
                return Err(malformed(Table::Follows, row, "arm", Problem::NotOwned));
            }
            if !arm.is_created_object() {
                return Err(malformed(Table::Follows, row, "arm", Problem::WrongKind));
            }
        }
        if follow.parts.len == 0 {
            return Err(malformed(Table::Follows, row, "parts", Problem::WrongCount));
        }
        let Some(parts_end) = follow.parts.end() else {
            return Err(malformed(Table::Follows, row, "parts", Problem::OutOfRange));
        };
        if follow.parts.start != next_part || (parts_end as usize) > t.follow_parts.len() {
            return Err(malformed(Table::Follows, row, "parts", Problem::OutOfRange));
        }
        next_part = parts_end;
        if follow.animation >= follow.parts.len {
            return Err(malformed(Table::Follows, row, "animation", Problem::OutOfRange));
        }
        for part_offset in 0..follow.parts.len {
            let part_row = follow.parts.start.saturating_add(part_offset) as usize;
            meter.charge(1, Table::FollowParts, part_row)?;
            let Some(part) = t.follow_parts.get(part_row) else {
                return Err(malformed(Table::FollowParts, part_row, "kind", Problem::OutOfRange));
            };
            let Some(const_end) = part.constants.end() else {
                return Err(malformed(Table::FollowParts, part_row, "constants", Problem::OutOfRange));
            };
            if part.constants.start != next_constant || (const_end as usize) > t.follow_constants.len() {
                return Err(malformed(Table::FollowParts, part_row, "constants", Problem::OutOfRange));
            }
            next_constant = const_end;
            for c_row in part.constants.start as usize..const_end as usize {
                meter.charge(1, Table::FollowConstants, c_row)?;
                let Some(constant) = t.follow_constants.get(c_row) else {
                    return Err(malformed(Table::FollowConstants, c_row, "value", Problem::OutOfRange));
                };
                match &constant.value {
                    EngineValue::Number(n) if !n.is_finite() => {
                        return Err(malformed(Table::FollowConstants, c_row, "value", Problem::NotFinite));
                    }
                    EngineValue::Text(s) | EngineValue::Asset(s) if s.index() >= t.strings.len() => {
                        return Err(malformed(Table::FollowConstants, c_row, "value", Problem::OutOfRange));
                    }
                    EngineValue::Object(pos) if *pos >= part_offset => {
                        return Err(malformed(Table::FollowConstants, c_row, "value", Problem::OutOfRange));
                    }
                    _ => {}
                }
            }
        }
        if follow.targets.len == 0 {
            return Err(malformed(Table::Follows, row, "targets", Problem::WrongCount));
        }
        let Some(targets_end) = follow.targets.end() else {
            return Err(malformed(Table::Follows, row, "targets", Problem::OutOfRange));
        };
        if follow.targets.start != next_target || (targets_end as usize) > t.follow_targets.len() {
            return Err(malformed(Table::Follows, row, "targets", Problem::OutOfRange));
        }
        next_target = targets_end;
        let is_placed = placed.get(follow.component.index()).copied().unwrap_or(false);
        check_ref(follow.source, follow.component, is_placed, Table::Follows, row, "source", meter)?;
        for t_row in follow.targets.start as usize..targets_end as usize {
            let Some(target) = t.follow_targets.get(t_row) else {
                return Err(malformed(Table::FollowTargets, t_row, "target", Problem::OutOfRange));
            };
            check_ref(target.target, follow.component, is_placed, Table::FollowTargets, t_row, "target", meter)?;
            if let FollowRef::Made { element, .. } = target.target {
                let target_arm = content.places.get(element.index()).copied().flatten().map(|(arm, _)| arm);
                if target_arm != follow.arm {
                    return Err(malformed(Table::FollowTargets, t_row, "target", Problem::WrongKind));
                }
            } else if follow.arm.is_some() {
                return Err(malformed(Table::FollowTargets, t_row, "target", Problem::WrongKind));
            }
        }
    }
    if (next_part as usize) != t.follow_parts.len() {
        return Err(malformed(Table::FollowParts, next_part as usize, "kind", Problem::NotOwned));
    }
    if (next_constant as usize) != t.follow_constants.len() {
        return Err(malformed(Table::FollowConstants, next_constant as usize, "property", Problem::NotOwned));
    }
    if (next_target as usize) != t.follow_targets.len() {
        return Err(malformed(Table::FollowTargets, next_target as usize, "target", Problem::NotOwned));
    }
    Ok(())
}

/// Check `motions`, `motion_parts`, `motion_constants`, `motion_targets`, and
/// `motion_inputs`, and return the per-`InputId` lookup to `(MotionId, part)`:
/// - `motions` rows are in ascending order of in-range `component`;
/// - `arm`, when present, is an in-range inline created object arm of `component`;
/// - `parts` is non-empty, tiles `motion_parts` in order, and `definition < parts.len`;
/// - each part's `constants` tiles `motion_constants` in order, with finite numbers,
///   in-range strings/assets, and `EngineValue::Object(pos)` naming an earlier part
///   of the same motion (`pos < part_offset`);
/// - `targets` tiles `motion_targets` in order; each target names a non-made,
///   non-site file object of `component` (refused on placed components), an
///   in-range `(element, position)` owned by `component`, or an in-range
///   `Part(pos)` (`pos < parts.len`);
/// - `inputs` tiles `motion_inputs` in order (allowed only when `arm.is_none()`);
///   each `input` is an in-range `InputId` owned by `component`, wired to at
///   most one motion, with `part < parts.len`.
pub(crate) fn check_motions(
    t: &Tables,
    made: &Made,
    placed: &[bool],
    site_objects: &SiteObjects,
    meter: &mut Meter,
) -> Result<Vec<Option<(MotionId, u32)>>, Malformed> {
    let mut last_component: Option<ComponentId> = None;
    let mut next_part: u32 = 0;
    let mut next_constant: u32 = 0;
    let mut next_target: u32 = 0;
    let mut next_input: u32 = 0;
    let mut next_trigger: u32 = 0;
    let mut by_input: Vec<Option<(MotionId, u32)>> = vec![None; t.inputs.len()];
    let mut seen_triggers: crate::compact_map::EncodedSet<(u32, u32, u32)> =
        crate::compact_map::EncodedSet::new();
    for (row, motion) in t.motions.iter().enumerate() {
        meter.charge(1, Table::Motions, row)?;
        if motion.component.index() >= t.components.len() {
            return Err(malformed(Table::Motions, row, "component", Problem::OutOfRange));
        }
        if last_component.is_some_and(|prev| prev > motion.component) {
            return Err(malformed(Table::Motions, row, "component", Problem::OutOfOrder));
        }
        last_component = Some(motion.component);
        if let Some(arm_id) = motion.arm {
            let Some(arm) = t.arms.get(arm_id.index()) else {
                return Err(malformed(Table::Motions, row, "arm", Problem::OutOfRange));
            };
            let Some(region) = t.regions.get(arm.region.index()) else {
                return Err(malformed(Table::Motions, row, "arm", Problem::OutOfRange));
            };
            if region.component != motion.component {
                return Err(malformed(Table::Motions, row, "arm", Problem::NotOwned));
            }
            if !arm.is_created_object() {
                return Err(malformed(Table::Motions, row, "arm", Problem::WrongKind));
            }
        }
        if motion.parts.len == 0 {
            return Err(malformed(Table::Motions, row, "parts", Problem::WrongCount));
        }
        let Some(parts_end) = motion.parts.end() else {
            return Err(malformed(Table::Motions, row, "parts", Problem::OutOfRange));
        };
        if motion.parts.start != next_part || (parts_end as usize) > t.motion_parts.len() {
            return Err(malformed(Table::Motions, row, "parts", Problem::OutOfRange));
        }
        next_part = parts_end;
        if motion.definition >= motion.parts.len {
            return Err(malformed(Table::Motions, row, "definition", Problem::OutOfRange));
        }
        for part_offset in 0..motion.parts.len {
            let part_row = motion.parts.start.saturating_add(part_offset) as usize;
            meter.charge(1, Table::MotionParts, part_row)?;
            let Some(part) = t.motion_parts.get(part_row) else {
                return Err(malformed(Table::MotionParts, part_row, "kind", Problem::OutOfRange));
            };
            let Some(const_end) = part.constants.end() else {
                return Err(malformed(Table::MotionParts, part_row, "constants", Problem::OutOfRange));
            };
            if part.constants.start != next_constant || (const_end as usize) > t.motion_constants.len() {
                return Err(malformed(Table::MotionParts, part_row, "constants", Problem::OutOfRange));
            }
            next_constant = const_end;
            for c_row in part.constants.start as usize..const_end as usize {
                meter.charge(1, Table::MotionConstants, c_row)?;
                let Some(constant) = t.motion_constants.get(c_row) else {
                    return Err(malformed(Table::MotionConstants, c_row, "value", Problem::OutOfRange));
                };
                match &constant.value {
                    EngineValue::Number(n) if !n.is_finite() => {
                        return Err(malformed(Table::MotionConstants, c_row, "value", Problem::NotFinite));
                    }
                    EngineValue::Text(s) | EngineValue::Asset(s) if s.index() >= t.strings.len() => {
                        return Err(malformed(Table::MotionConstants, c_row, "value", Problem::OutOfRange));
                    }
                    EngineValue::Object(pos) if *pos >= part_offset => {
                        return Err(malformed(Table::MotionConstants, c_row, "value", Problem::OutOfRange));
                    }
                    _ => {}
                }
            }
        }
        let Some(targets_end) = motion.targets.end() else {
            return Err(malformed(Table::Motions, row, "targets", Problem::OutOfRange));
        };
        if motion.targets.start != next_target || (targets_end as usize) > t.motion_targets.len() {
            return Err(malformed(Table::Motions, row, "targets", Problem::OutOfRange));
        }
        next_target = targets_end;
        let is_placed = placed.get(motion.component.index()).copied().unwrap_or(false);
        for t_row in motion.targets.start as usize..targets_end as usize {
            meter.charge(made.steps().saturating_add(site_objects.steps()).saturating_add(1), Table::MotionTargets, t_row)?;
            let Some(target) = t.motion_targets.get(t_row) else {
                return Err(malformed(Table::MotionTargets, t_row, "target", Problem::OutOfRange));
            };
            match target.target {
                MotionTarget::File(object) => {
                    if is_placed {
                        return Err(malformed(Table::MotionTargets, t_row, "target", Problem::WrongKind));
                    }
                    let Some(comp) = t.components.get(motion.component.index()) else {
                        return Err(malformed(Table::MotionTargets, t_row, "target", Problem::OutOfRange));
                    };
                    if object.0 >= comp.objects {
                        return Err(malformed(Table::MotionTargets, t_row, "target", Problem::OutOfRange));
                    }
                    if made.made_as(motion.component, object).is_some() || site_objects.contains(motion.component, object) {
                        return Err(malformed(Table::MotionTargets, t_row, "target", Problem::WrongKind));
                    }
                }
                MotionTarget::Made { element, position } => {
                    let Some(el) = t.elements.get(element.index()) else {
                        return Err(malformed(Table::MotionTargets, t_row, "target", Problem::OutOfRange));
                    };
                    if el.component != motion.component {
                        return Err(malformed(Table::MotionTargets, t_row, "target", Problem::NotOwned));
                    }
                    if position >= el.objects.len {
                        return Err(malformed(Table::MotionTargets, t_row, "target", Problem::OutOfRange));
                    }
                }
                MotionTarget::Part(pos) => {
                    if pos >= motion.parts.len {
                        return Err(malformed(Table::MotionTargets, t_row, "target", Problem::OutOfRange));
                    }
                }
            }
        }
        let Some(inputs_end) = motion.inputs.end() else {
            return Err(malformed(Table::Motions, row, "inputs", Problem::OutOfRange));
        };
        if motion.inputs.start != next_input || (inputs_end as usize) > t.motion_inputs.len() {
            return Err(malformed(Table::Motions, row, "inputs", Problem::OutOfRange));
        }
        if motion.inputs.len > 0 && motion.arm.is_some() {
            return Err(malformed(Table::Motions, row, "inputs", Problem::WrongKind));
        }
        next_input = inputs_end;
        let motion_id = MotionId(u32::try_from(row).unwrap_or(u32::MAX));
        for i_row in motion.inputs.start as usize..inputs_end as usize {
            meter.charge(1, Table::MotionInputs, i_row)?;
            let Some(mi) = t.motion_inputs.get(i_row) else {
                return Err(malformed(Table::MotionInputs, i_row, "input", Problem::OutOfRange));
            };
            let Some(input_row) = t.inputs.get(mi.input.index()) else {
                return Err(malformed(Table::MotionInputs, i_row, "input", Problem::OutOfRange));
            };
            if input_row.component != motion.component {
                return Err(malformed(Table::MotionInputs, i_row, "input", Problem::NotOwned));
            }
            if mi.part >= motion.parts.len {
                return Err(malformed(Table::MotionInputs, i_row, "part", Problem::OutOfRange));
            }
            if let Some(slot) = by_input.get_mut(mi.input.index()) {
                if slot.is_some() {
                    return Err(malformed(Table::MotionInputs, i_row, "input", Problem::Duplicate));
                }
                *slot = Some((motion_id, mi.part));
            }
        }
        let Some(triggers_end) = motion.triggers.end() else {
            return Err(malformed(Table::Motions, row, "triggers", Problem::OutOfRange));
        };
        if motion.triggers.start != next_trigger || (triggers_end as usize) > t.motion_triggers.len() {
            return Err(malformed(Table::Motions, row, "triggers", Problem::OutOfRange));
        }
        if motion.triggers.len > 0 && motion.arm.is_some() {
            return Err(malformed(Table::Motions, row, "triggers", Problem::WrongKind));
        }
        next_trigger = triggers_end;
        let comp_objects = t.components.get(motion.component.index()).map_or(0, |c| c.objects);
        for tr_row in motion.triggers.start as usize..triggers_end as usize {
            meter.charge(1, Table::MotionTriggers, tr_row)?;
            let Some(mt) = t.motion_triggers.get(tr_row) else {
                return Err(malformed(Table::MotionTriggers, tr_row, "trigger", Problem::OutOfRange));
            };
            if mt.object.0 >= comp_objects {
                return Err(malformed(Table::MotionTriggers, tr_row, "object", Problem::OutOfRange));
            }
            if mt.trigger.index() >= t.strings.len() {
                return Err(malformed(Table::MotionTriggers, tr_row, "trigger", Problem::OutOfRange));
            }
            if mt.part >= motion.parts.len {
                return Err(malformed(Table::MotionTriggers, tr_row, "part", Problem::OutOfRange));
            }
            if !seen_triggers.insert((motion.component.0, mt.object.0, mt.trigger.0)) {
                return Err(malformed(Table::MotionTriggers, tr_row, "trigger", Problem::Duplicate));
            }
        }
    }
    if (next_part as usize) != t.motion_parts.len() {
        return Err(malformed(Table::MotionParts, next_part as usize, "kind", Problem::NotOwned));
    }
    if (next_constant as usize) != t.motion_constants.len() {
        return Err(malformed(Table::MotionConstants, next_constant as usize, "property", Problem::NotOwned));
    }
    if (next_target as usize) != t.motion_targets.len() {
        return Err(malformed(Table::MotionTargets, next_target as usize, "target", Problem::NotOwned));
    }
    if (next_input as usize) != t.motion_inputs.len() {
        return Err(malformed(Table::MotionInputs, next_input as usize, "input", Problem::NotOwned));
    }
    if (next_trigger as usize) != t.motion_triggers.len() {
        return Err(malformed(Table::MotionTriggers, next_trigger as usize, "trigger", Problem::NotOwned));
    }
    Ok(by_input)
}
