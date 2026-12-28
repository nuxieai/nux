//! The loader's checks of a component's view rows: its regions with their
//! arms and what an arm gives the props of a component it instances (a
//! value, or an action of the region's component with the values it hands
//! ahead, rows of `handed`), its animator and script inputs, and its
//! `engine_events` rows with their arguments. Every reference is in range and every range is owned in both
//! directions, as in `load_flow.rs`, whose component loop checked the
//! components' ranges. Then the nesting: an arm that instances a component
//! is one step of the view's tree, so the components and their arms must
//! form no cycle (`Recursive`), nest at most `MAX_VIEW_DEPTH` deep and hold
//! at most `MAX_INSTANCES` instances when every `for` is empty (`TooDeep`,
//! `TooLarge`). A `for` over data is bounded when it runs, by `MAX_ROWS`.
//! Each loop charges the loader's one work meter.
//!
//! Then `object_arms` ([`object_arms`]): which arm each object sits
//! beneath, checked and worked out once for each binding, input and
//! region, so the machine asks it of a row in constant time. An object an
//! element makes sits beneath the arm the element's place leads to
//! (`load_element.rs` checks the elements first).
//!
//! The one-writer check against animations needs the scene pool, which is
//! not in this crate: [`check_animated`] takes it as a question, asked by
//! whoever holds the pool.

use crate::flow::{ArmPropFill, ArmRoute, ElementAt, PropType, RegionKind, Shows};
use crate::ids::{ArmId, BindingId, ComponentId, EngineEventId, ObjectId, RowId};
use crate::limits::{MAX_ARGUMENTS, MAX_ARMS, PlanLimits};
use crate::load::{LoadResult, Malformed, Meter, Plan, Problem, Table, inside, malformed};
use crate::load_element::Made;
use crate::load_flow::check_does;
use crate::tables::{Tables, TypeKind};

pub(crate) fn check_view(t: &Tables, meter: &mut Meter, limits: PlanLimits) -> LoadResult<()> {
    let strings = t.strings.len();
    let component_of = |table: Table, row: usize, component: ComponentId, meter: &mut Meter| match t
        .components
        .get(component.index())
    {
        Some(c) => Ok(c),
        None => meter.fail(table, row, "component", Problem::OutOfRange),
    };

    for (row, region) in t.regions.iter().enumerate() {
        meter.charge(1, Table::Regions, row)?;
        let component = component_of(Table::Regions, row, region.component, meter)?;
        if !inside(row, component.regions.start, component.regions.len) {
            return meter.fail(Table::Regions, row, "component", Problem::NotOwned);
        }
        meter.need(region.object.0 < component.objects, Table::Regions, row, "object")?;
        // A key and an item type exactly for a `for`, a subject for every
        // kind but a use; reset exactly as the kind says. The loader types
        // no code, so the item type is checked only to exist: that the
        // subject is a list of it, and that the key and the arm read it as
        // parameter 0, is the compiler's, and the machine checks each item
        // against it.
        if region.key.is_some() != (region.kind == RegionKind::For) {
            return meter.fail(Table::Regions, row, "key", Problem::WrongKind);
        }
        if region.item.is_some() != (region.kind == RegionKind::For) {
            return meter.fail(Table::Regions, row, "item", Problem::WrongKind);
        }
        if let Some(item) = region.item {
            meter.need(item.index() < t.types.len(), Table::Regions, row, "item")?;
        }
        let subject_ok = match region.kind {
            RegionKind::Use => region.subject.is_none(),
            RegionKind::Children => true,
            RegionKind::If | RegionKind::Hidden | RegionKind::Match | RegionKind::For => region.subject.is_some(),
        };
        if !subject_ok {
            return meter.fail(Table::Regions, row, "subject", Problem::WrongKind);
        }
        if region.reset != region.kind.resets() {
            return meter.fail(Table::Regions, row, "reset", Problem::WrongKind);
        }
        meter.need(region.arms.within(t.arms.len()), Table::Regions, row, "arms")?;
        let arms = region.arms.len;
        let counted = match region.kind {
            RegionKind::If | RegionKind::Hidden => (1..=2).contains(&arms),
            RegionKind::Match => (1..=MAX_ARMS).contains(&arms),
            RegionKind::For | RegionKind::Use => arms == 1,
            RegionKind::Children => arms == 0,
        };
        if !counted {
            let problem = if arms > MAX_ARMS { Problem::TooLarge } else { Problem::WrongCount };
            return meter.fail(Table::Regions, row, "arms", problem);
        }
        for arm in region.arms.iter() {
            meter.charge(1, Table::Regions, row)?;
            let Some(arm) = t.arms.get(arm.index()) else {
                return meter.fail(Table::Regions, row, "arms", Problem::OutOfRange);
            };
            if arm.region.index() != row {
                return meter.fail(Table::Regions, row, "arms", Problem::NotOwned);
            }
            // A `for` row and a use are always a component instance.
            if matches!(region.kind, RegionKind::For | RegionKind::Use) && matches!(arm.shows, Shows::Object(_)) {
                return meter.fail(Table::Regions, row, "arms", Problem::WrongKind);
            }
        }
    }
    for (row, arm) in t.arms.iter().enumerate() {
        meter.charge(1, Table::Arms, row)?;
        let Some(region) = t.regions.get(arm.region.index()) else {
            return meter.fail(Table::Arms, row, "region", Problem::OutOfRange);
        };
        if !inside(row, region.arms.start, region.arms.len) {
            return meter.fail(Table::Arms, row, "region", Problem::NotOwned);
        }
        match arm.shows {
            Shows::Object(object) => {
                let objects = t.components.get(region.component.index()).map_or(0, |c| c.objects);
                meter.need(object.0 < objects, Table::Arms, row, "object")?;
                if arm.slot.is_some() {
                    return meter.fail(Table::Arms, row, "slot", Problem::WrongKind);
                }
            }
            Shows::Component { component, props } => {
                let shown = component_of(Table::Arms, row, component, meter)?;
                meter.need(props.within(t.arm_props.len()), Table::Arms, row, "props")?;
                if props.len != shown.props.len {
                    return meter.fail(Table::Arms, row, "props", Problem::WrongCount);
                }
                meter.charge(props.len as usize, Table::Arms, row)?;
                if !props.iter().all(|p| t.arm_props.get(p.index()).is_some_and(|r| r.arm.index() == row)) {
                    return meter.fail(Table::Arms, row, "props", Problem::NotOwned);
                }
                if let Some(slot) = arm.slot {
                    let fill_comp = component_of(Table::Arms, row, slot.component, meter)?;
                    meter.need(slot.props.within(t.arm_props.len()), Table::Arms, row, "slot")?;
                    if slot.props.len != fill_comp.props.len {
                        return meter.fail(Table::Arms, row, "slot", Problem::WrongCount);
                    }
                    // The arm's own props and its slot fill's props may not overlap.
                    if props.len > 0 && slot.props.len > 0 {
                        let p_end = props.end().unwrap_or(u32::MAX);
                        let s_end = slot.props.end().unwrap_or(u32::MAX);
                        if props.start < s_end && slot.props.start < p_end {
                            return meter.fail(Table::Arms, row, "slot", Problem::NotOwned);
                        }
                    }
                    meter.charge(slot.props.len as usize, Table::Arms, row)?;
                    if !slot.props.iter().all(|p| t.arm_props.get(p.index()).is_some_and(|r| r.arm.index() == row)) {
                        return meter.fail(Table::Arms, row, "slot", Problem::NotOwned);
                    }
                }
            }
        }
    }
    for (row, fill) in t.arm_props.iter().enumerate() {
        meter.charge(1, Table::ArmProps, row)?;
        let Some(arm) = t.arms.get(fill.arm.index()) else {
            return meter.fail(Table::ArmProps, row, "arm", Problem::OutOfRange);
        };
        let Shows::Component { component, props } = arm.shows else {
            return meter.fail(Table::ArmProps, row, "arm", Problem::NotOwned);
        };
        let (target_component, position) = if inside(row, props.start, props.len) {
            (component, row.saturating_sub(props.start as usize))
        } else if let Some(slot) = arm.slot
            && inside(row, slot.props.start, slot.props.len)
        {
            (slot.component, row.saturating_sub(slot.props.start as usize))
        } else {
            return meter.fail(Table::ArmProps, row, "arm", Problem::NotOwned);
        };
        // The prop it fills: the one at the same position of the arm's
        // component or its slot fill component. The arms' loop checked the counts match.
        let Some(prop) = t.props_of(target_component).and_then(|props| props.get(position)) else {
            return meter.fail(Table::ArmProps, row, "arm", Problem::OutOfRange);
        };
        // The instance above: the region's component. The arms' loop found
        // the region.
        let above = t.regions.get(arm.region.index()).map_or(ComponentId(u32::MAX), |region| region.component);
        match (fill.fill, prop.ty) {
            (ArmPropFill::Value(_), PropType::Value(_)) => {}
            (ArmPropFill::Action { does, values }, PropType::Action(shape)) => {
                // An action of the instance above, as a handler of it names
                // one.
                check_does(t, above, does, Table::ArmProps, row, meter)?;
                meter.need(values.within(t.handed.len()), Table::ArmProps, row, "values")?;
                if values.len > MAX_ARGUMENTS {
                    return meter.fail(Table::ArmProps, row, "values", Problem::TooLarge);
                }
                for value in values.iter() {
                    meter.charge(1, Table::ArmProps, row)?;
                    if !t.handed.get(value.index()).is_some_and(|h| h.fill.index() == row) {
                        return meter.fail(Table::ArmProps, row, "values", Problem::NotOwned);
                    }
                }
                // What it does takes the values handed ahead, then the
                // prop's arguments, each of its parameter's type.
                let (Some(params), Some(given)) = (t.does_params(above, does), t.fields_of(shape)) else {
                    return meter.fail(Table::ArmProps, row, "does", Problem::OutOfRange);
                };
                if params.len() != (values.len as usize).saturating_add(given.len()) {
                    return meter.fail(Table::ArmProps, row, "values", Problem::WrongCount);
                }
                meter.charge(given.len(), Table::ArmProps, row)?;
                let rest = params.get(values.len as usize..).unwrap_or(&[]);
                for (param, field) in rest.iter().zip(given) {
                    if !t.same_values(param.ty, field.ty, meter, Table::ArmProps, row)? {
                        return meter.fail(Table::ArmProps, row, "does", Problem::WrongKind);
                    }
                }
            }
            _ => return meter.fail(Table::ArmProps, row, "fill", Problem::WrongKind),
        }
    }
    for (row, handed) in t.handed.iter().enumerate() {
        meter.charge(1, Table::Handed, row)?;
        let owned = t.arm_props.get(handed.fill.index()).is_some_and(|fill| match fill.fill {
            ArmPropFill::Action { values, .. } => inside(row, values.start, values.len),
            ArmPropFill::Value(_) => false,
        });
        if !owned {
            return meter.fail(Table::Handed, row, "fill", Problem::NotOwned);
        }
    }
    for (row, input) in t.inputs.iter().enumerate() {
        meter.charge(1, Table::Inputs, row)?;
        let component = component_of(Table::Inputs, row, input.component, meter)?;
        if !inside(row, component.inputs.start, component.inputs.len) {
            return meter.fail(Table::Inputs, row, "component", Problem::NotOwned);
        }
        meter.need(input.object.0 < component.objects, Table::Inputs, row, "object")?;
        meter.need(input.input.index() < strings, Table::Inputs, row, "input")?;
        meter.need(input.ty.index() < t.types.len(), Table::Inputs, row, "type")?;
    }
    for (row, event) in t.engine_events.iter().enumerate() {
        meter.charge(1, Table::EngineEvents, row)?;
        let component = component_of(Table::EngineEvents, row, event.component, meter)?;
        if !inside(row, component.engine_events.start, component.engine_events.len) {
            return meter.fail(Table::EngineEvents, row, "component", Problem::NotOwned);
        }
        meter.need(event.object.0 < component.objects, Table::EngineEvents, row, "object")?;
        meter.need(event.event.index() < strings, Table::EngineEvents, row, "event")?;
        meter.need(event.values.index() < t.types.len(), Table::EngineEvents, row, "values")?;
        if !matches!(t.type_kind(event.values), Some(TypeKind::Shape { .. })) {
            return meter.fail(Table::EngineEvents, row, "values", Problem::WrongKind);
        }
        check_does(t, event.component, event.does, Table::EngineEvents, row, meter)?;
        meter.need(event.arguments.within(t.event_arguments.len()), Table::EngineEvents, row, "arguments")?;
        if event.arguments.len > MAX_ARGUMENTS {
            return meter.fail(Table::EngineEvents, row, "arguments", Problem::TooLarge);
        }
        for argument in event.arguments.iter() {
            meter.charge(1, Table::EngineEvents, row)?;
            let owned = t.event_arguments.get(argument.index()).is_some_and(|a| a.event.index() == row);
            if !owned {
                return meter.fail(Table::EngineEvents, row, "arguments", Problem::NotOwned);
            }
        }
        let params = t
            .engine_event_params(EngineEventId(u32::try_from(row).unwrap_or(u32::MAX)))
            .map_or(0, <[_]>::len);
        if event.arguments.len as usize != params {
            return meter.fail(Table::EngineEvents, row, "arguments", Problem::WrongCount);
        }
    }
    for (row, argument) in t.event_arguments.iter().enumerate() {
        meter.charge(1, Table::EventArguments, row)?;
        let owned = t
            .engine_events
            .get(argument.event.index())
            .is_some_and(|event| inside(row, event.arguments.start, event.arguments.len));
        if !owned {
            return meter.fail(Table::EventArguments, row, "event", Problem::NotOwned);
        }
    }
    check_islands(t, meter)?;
    check_anchors(t, meter)?;
    check_overlays(t, meter)?;
    check_nesting(t, meter, limits)
}

/// The control kinds an island row's `control_kind` numbers.
const ISLAND_CONTROL_KINDS: u8 = 5;

/// The appearances an island row's `appearance` numbers (0 platform, 1 custom).
const ISLAND_APPEARANCES: u8 = 2;

/// The input kinds an `input` island's `input_kind` numbers.
const ISLAND_INPUT_KINDS: u8 = 7;

/// The autocomplete hints an `input` island's `autocomplete` numbers (`0` unspecified, `1..=11` authored).
const ISLAND_INPUT_AUTOCOMPLETES: u8 = 12;

/// The return-key hints an `input` island's `return_key` numbers.
const ISLAND_INPUT_RETURN_KEYS: u8 = 7;

/// Each island names a component, an object of it, a valid control kind and
/// appearance, and for `input` one of the seven input kinds, a `maxlength`
/// of at least one, valid `autocomplete` and `return_key` hints, and optional
/// `autofocus` (0/false for other controls); no two name the same object
/// of one component. Charged one unit per row, and the rows again for the pairs.
fn check_islands(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    for (row, island) in t.islands.iter().enumerate() {
        meter.charge(1, Table::Islands, row)?;
        let Some(component) = t.components.get(island.component.index()) else {
            return meter.fail(Table::Islands, row, "component", Problem::OutOfRange);
        };
        meter.need(island.object.0 < component.objects, Table::Islands, row, "object")?;
        meter.need(island.control_kind < ISLAND_CONTROL_KINDS, Table::Islands, row, "control_kind")?;
        meter.need(island.appearance < ISLAND_APPEARANCES, Table::Islands, row, "appearance")?;
        if island.control_kind == crate::IslandRow::CONTROL_INPUT {
            meter.need(island.input_kind < ISLAND_INPUT_KINDS, Table::Islands, row, "input_kind")?;
            meter.need(island.maxlength != 0, Table::Islands, row, "maxlength")?;
            meter.need(island.autocomplete < ISLAND_INPUT_AUTOCOMPLETES, Table::Islands, row, "autocomplete")?;
            meter.need(island.return_key < ISLAND_INPUT_RETURN_KEYS, Table::Islands, row, "return_key")?;
        } else {
            meter.need(island.input_kind == 0, Table::Islands, row, "input_kind")?;
            meter.need(island.maxlength == 0, Table::Islands, row, "maxlength")?;
            meter.need(!island.autofocus, Table::Islands, row, "autofocus")?;
            meter.need(island.autocomplete == 0, Table::Islands, row, "autocomplete")?;
            meter.need(island.return_key == 0, Table::Islands, row, "return_key")?;
        }
    }
    // One row for an object: a host places one field over a box.
    meter.charge(t.islands.len(), Table::Islands, 0)?;
    let mut pairs: Vec<(u32, u32, usize)> = t.islands.iter().enumerate().map(|(row, island)| (island.component.0, island.object.0, row)).collect();
    crate::compact_sort::sort_unstable(&mut pairs);
    if let Some(pair) = pairs.windows(2).find(|pair| matches!(pair, [one, two] if one.0 == two.0 && one.1 == two.1)) {
        let row = pair.iter().map(|(_, _, row)| *row).max().unwrap_or(0);
        return meter.fail(Table::Islands, row, "object", Problem::Duplicate);
    }
    Ok(())
}

/// Each anchor names a component, an object of it, and a valid `--name` dashed
/// string; within one component, no two anchors share an object or a name.
fn check_anchors(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    for (row, anchor) in t.anchors.iter().enumerate() {
        meter.charge(1, Table::Anchors, row)?;
        let Some(component) = t.components.get(anchor.component.index()) else {
            return meter.fail(Table::Anchors, row, "component", Problem::OutOfRange);
        };
        meter.need(anchor.object.0 < component.objects, Table::Anchors, row, "object")?;
        let Some(name) = t.string(anchor.name) else {
            return meter.fail(Table::Anchors, row, "name", Problem::OutOfRange);
        };
        if !crate::flow::is_valid_anchor_name(name) {
            return meter.fail(Table::Anchors, row, "name", Problem::WrongKind);
        }
    }
    if t.anchors.is_empty() {
        return Ok(());
    }
    meter.charge(t.anchors.len().saturating_mul(2), Table::Anchors, 0)?;
    let mut by_obj: Vec<(u32, u32, usize)> = t
        .anchors
        .iter()
        .enumerate()
        .map(|(row, anchor)| (anchor.component.0, anchor.object.0, row))
        .collect();
    crate::compact_sort::sort_unstable(&mut by_obj);
    if let Some(pair) = by_obj.windows(2).find(|pair| matches!(pair, [one, two] if one.0 == two.0 && one.1 == two.1)) {
        let row = pair.iter().map(|(_, _, row)| *row).max().unwrap_or(0);
        return meter.fail(Table::Anchors, row, "object", Problem::Duplicate);
    }
    let mut by_name: Vec<(u32, &str, usize)> = t
        .anchors
        .iter()
        .enumerate()
        .filter_map(|(row, anchor)| Some((anchor.component.0, t.string(anchor.name)?, row)))
        .collect();
    crate::compact_sort::sort_unstable(&mut by_name);
    if let Some(pair) = by_name.windows(2).find(|pair| matches!(pair, [one, two] if one.0 == two.0 && one.1 == two.1)) {
        let row = pair.iter().map(|(_, _, row)| *row).max().unwrap_or(0);
        return meter.fail(Table::Anchors, row, "name", Problem::Duplicate);
    }
    Ok(())
}

/// Each overlay names a component, distinct overlay and anchor objects of it,
/// an anchor name matching an `AnchorRow` of that component/anchor object, a
/// finite offset, and an optional 0-arg `dismiss` handler on the overlay object.
fn check_overlays(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    if t.overlays.is_empty() {
        return Ok(());
    }
    // Pre-index valid anchors by `(component, object)` for O(log N) lookup.
    let mut anchor_index: Vec<(u32, u32, &str)> = t
        .anchors
        .iter()
        .filter_map(|a| Some((a.component.0, a.object.0, t.string(a.name)?)))
        .collect();
    crate::compact_sort::sort_unstable(&mut anchor_index);
    let lookup_steps = anchor_index.len().checked_ilog2().map_or(1, |b| (b as usize).saturating_add(1));

    for (row, overlay) in t.overlays.iter().enumerate() {
        meter.charge(lookup_steps.saturating_add(1), Table::Overlays, row)?;
        let Some(component) = t.components.get(overlay.component.index()) else {
            return meter.fail(Table::Overlays, row, "component", Problem::OutOfRange);
        };
        meter.need(overlay.object.0 < component.objects, Table::Overlays, row, "object")?;
        meter.need(overlay.anchor.0 < component.objects, Table::Overlays, row, "anchor")?;
        if overlay.object == overlay.anchor {
            return meter.fail(Table::Overlays, row, "anchor", Problem::WrongKind);
        }
        let Some(anchor_name) = t.string(overlay.anchor_name) else {
            return meter.fail(Table::Overlays, row, "anchor_name", Problem::OutOfRange);
        };
        if !crate::flow::is_valid_anchor_name(anchor_name) {
            return meter.fail(Table::Overlays, row, "anchor_name", Problem::WrongKind);
        }
        let matched_anchor = anchor_index
            .binary_search_by(|(c, o, _)| (c, o).cmp(&(&overlay.component.0, &overlay.anchor.0)))
            .ok()
            .and_then(|idx| anchor_index.get(idx))
            .is_some_and(|(_, _, name)| *name == anchor_name);
        if !matched_anchor {
            return meter.fail(Table::Overlays, row, "anchor", Problem::NotOwned);
        }
        if !overlay.offset.is_finite() {
            return meter.fail(Table::Overlays, row, "offset", Problem::NotFinite);
        }
        if let Some(handler_id) = overlay.dismiss {
            let Some(handler) = t.handlers.get(handler_id.index()) else {
                return meter.fail(Table::Overlays, row, "dismiss", Problem::OutOfRange);
            };
            if handler.component != overlay.component || handler.object != overlay.object {
                return meter.fail(Table::Overlays, row, "dismiss", Problem::NotOwned);
            }
            let empty_payload = matches!(
                t.type_kind(handler.values),
                Some(crate::TypeKind::Shape { fields, .. }) if fields.len == 0
            );
            if t.string(handler.event) != Some(crate::flow::DISMISS_EVENT) || !empty_payload {
                return meter.fail(Table::Overlays, row, "dismiss", Problem::WrongKind);
            }
        }
    }
    meter.charge(t.overlays.len(), Table::Overlays, 0)?;
    let mut pairs: Vec<(u32, u32, usize)> = t
        .overlays
        .iter()
        .enumerate()
        .map(|(row, overlay)| (overlay.component.0, overlay.object.0, row))
        .collect();
    crate::compact_sort::sort_unstable(&mut pairs);
    if let Some(pair) = pairs.windows(2).find(|pair| matches!(pair, [one, two] if one.0 == two.0 && one.1 == two.1)) {
        let row = pair.iter().map(|(_, _, row)| *row).max().unwrap_or(0);
        return meter.fail(Table::Overlays, row, "object", Problem::Duplicate);
    }
    Ok(())
}

/// How deep each component's view nests and how many instances its fixed
/// part holds, in one walk over the components and their arms, without
/// recursion: a component is finished once every component its arms
/// instance is. A component met again while it is being walked instances
/// itself (`Recursive`). The depth of a component is one more than the
/// deepest component its arms instance; the instances of its fixed part are,
/// for each region, none for a `for`, the most of any one arm for a region
/// that resets (only one arm's instances exist at once) and for a use (it
/// has one), and the sum of its arms for the hidden form (a hidden arm
/// keeps its own), where an arm that
/// instances a component holds one plus that component's. All of it is
/// charged, two units per arm.
fn check_nesting(t: &Tables, meter: &mut Meter, limits: PlanLimits) -> LoadResult<()> {
    #[derive(Clone, Copy, PartialEq)]
    enum Seen {
        No,
        Walking,
        Done,
    }
    let count = t.components.len();
    meter.charge(count.saturating_mul(5), Table::Components, 0)?;
    let mut seen = vec![Seen::No; count];
    let mut depth = vec![0u32; count];
    let mut fixed = vec![0u32; count];
    let mut slot_copies = vec![0u32; count];
    let mut slot_depth: Vec<Option<u32>> = vec![None; count];
    // The components each component's arms instance (and any passed slot
    // fill component), with the arm, in order.
    meter.charge(t.arms.len().saturating_mul(2), Table::Arms, 0)?;
    let mut edges: Vec<Vec<(usize, usize)>> = vec![Vec::new(); count];
    for (row, arm) in t.arms.iter().enumerate() {
        let (Shows::Component { component: child, .. }, Some(region)) = (arm.shows, t.regions.get(arm.region.index()))
        else {
            continue;
        };
        if let Some(list) = edges.get_mut(region.component.index()) {
            list.push((child.index(), row));
            if let Some(slot) = arm.slot {
                list.push((slot.component.index(), row));
            }
        }
    }
    for root in 0..count {
        if seen.get(root) != Some(&Seen::No) {
            continue;
        }
        // Each entry is a component being walked and how many of its arms
        // have been looked at.
        let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
        if let Some(mark) = seen.get_mut(root) {
            *mark = Seen::Walking;
        }
        while let Some(&(component, next)) = stack.last() {
            meter.charge(1, Table::Components, component)?;
            let edge = edges.get(component).and_then(|list| list.get(next)).copied();
            if let Some(top) = stack.last_mut() {
                top.1 = next.saturating_add(1);
            }
            match edge {
                Some((child, arm)) => match seen.get(child) {
                    Some(Seen::No) => {
                        if let Some(mark) = seen.get_mut(child) {
                            *mark = Seen::Walking;
                        }
                        stack.push((child, 0));
                    }
                    Some(Seen::Walking) => {
                        return meter.fail(Table::Arms, arm, "component", Problem::Recursive);
                    }
                    Some(Seen::Done) | None => {}
                },
                None => {
                    // Every component its arms instance is finished.
                    let (deepest, held, sc, sd) = finished(t, component, &depth, &fixed, &slot_copies, &slot_depth, meter)?;
                    if deepest > limits.max_view_depth {
                        return meter.fail(Table::Components, component, "regions", Problem::TooDeep);
                    }
                    if held > limits.max_instances {
                        return meter.fail(Table::Components, component, "regions", Problem::TooLarge);
                    }
                    if let (Some(d), Some(f), Some(c), Some(sd_slot), Some(mark)) = (
                        depth.get_mut(component),
                        fixed.get_mut(component),
                        slot_copies.get_mut(component),
                        slot_depth.get_mut(component),
                        seen.get_mut(component),
                    ) {
                        *d = deepest;
                        *f = held;
                        *c = sc;
                        *sd_slot = sd;
                        *mark = Seen::Done;
                    }
                    stack.pop();
                }
            }
        }
    }
    Ok(())
}

/// The depth, fixed instances, fixed slot-copy multiplier, and maximum depth
/// to a `RegionKind::Children` of a component whose arms' components are all
/// finished.
fn finished(
    t: &Tables,
    component: usize,
    depth: &[u32],
    fixed: &[u32],
    slot_copies: &[u32],
    slot_depth: &[Option<u32>],
    meter: &mut Meter,
) -> LoadResult<(u32, u32, u32, Option<u32>)> {
    let mut deepest: u32 = 0;
    let mut held: u32 = 0;
    let mut my_slot_copies: u32 = 0;
    let mut my_slot_depth: Option<u32> = None;
    let regions = t.components.get(component).map(|c| c.regions);
    for region in regions.into_iter().flat_map(|regions| regions.iter()) {
        let Some(region) = t.regions.get(region.index()) else {
            continue;
        };
        if region.kind == RegionKind::Children {
            meter.charge(1, Table::Regions, region.component.index())?;
            my_slot_copies = my_slot_copies.saturating_add(1);
            my_slot_depth = Some(my_slot_depth.map_or(0, |d| d.max(0)));
            continue;
        }
        let mut most: u32 = 0;
        let mut all: u32 = 0;
        let mut most_sc: u32 = 0;
        let mut all_sc: u32 = 0;
        for arm in region.arms.iter() {
            meter.charge(1, Table::Regions, region.component.index())?;
            let Some(arm_row) = t.arms.get(arm.index()) else {
                continue;
            };
            let Shows::Component { component: child, .. } = arm_row.shows else {
                continue;
            };
            let child_depth = depth.get(child.index()).copied().unwrap_or(u32::MAX);
            let child_fixed = fixed.get(child.index()).copied().unwrap_or(u32::MAX);
            let mut arm_depth = child_depth.saturating_add(1);
            let mut one = child_fixed.saturating_add(1);
            let mut arm_sc: u32 = 0;
            if let Some(slot) = arm_row.slot {
                let s = slot.component.index();
                let s_depth = depth.get(s).copied().unwrap_or(u32::MAX);
                let s_fixed = fixed.get(s).copied().unwrap_or(u32::MAX);
                let c_sc = slot_copies.get(child.index()).copied().unwrap_or(0);
                let c_sd = slot_depth.get(child.index()).copied().flatten();
                if let Some(cd) = c_sd {
                    arm_depth = arm_depth.max(1u32.saturating_add(cd).saturating_add(1).saturating_add(s_depth));
                    one = one.saturating_add(c_sc.saturating_mul(s_fixed.saturating_add(1)));
                    if let Some(sd) = slot_depth.get(s).copied().flatten() {
                        let forwarded = 1u32.saturating_add(cd).saturating_add(1).saturating_add(sd);
                        my_slot_depth = Some(my_slot_depth.map_or(forwarded, |d| d.max(forwarded)));
                        let s_sc = slot_copies.get(s).copied().unwrap_or(0);
                        arm_sc = c_sc.saturating_mul(s_sc);
                    }
                }
            }
            deepest = deepest.max(arm_depth);
            most = most.max(one);
            all = all.saturating_add(one);
            most_sc = most_sc.max(arm_sc);
            all_sc = all_sc.saturating_add(arm_sc);
        }
        let (add, add_sc) = match region.kind {
            RegionKind::For => (0, 0),
            RegionKind::Hidden => (all, all_sc),
            RegionKind::If | RegionKind::Match | RegionKind::Use => (most, most_sc),
            RegionKind::Children => (0, 0),
        };
        held = held.saturating_add(add);
        my_slot_copies = my_slot_copies.saturating_add(add_sc);
    }
    Ok((deepest, held, my_slot_copies, my_slot_depth))
}

/// Where a row of a component's view sits: beneath the arm at `arm` among
/// the arms of the region at `region` among the component's regions, an
/// `if`, its hidden form or a `match`. While that arm is not showing, the
/// machine works out nothing of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ArmAt {
    pub region: u32,
    pub arm: u32,
}

/// The arm each binding, input and region sits beneath, if any, by row:
/// what `object_arms` says of its object (a region's, the object that
/// holds it).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Under {
    pub(crate) bindings: Vec<Option<ArmAt>>,
    /// Whether each binding's object is one an element makes.
    pub(crate) made: Vec<bool>,
    pub(crate) inputs: Vec<Option<ArmAt>>,
    pub(crate) regions: Vec<Option<ArmAt>>,
}

/// The rows of `object_arms`, checked, and the arm each binding, input and
/// region sits beneath. Each row names a component, an object below its
/// count and an arm in range (`OutOfRange`) of a region of that component
/// (`NotOwned`) that is an `if`, its hidden form or a `match` (`WrongKind`:
/// a `for`'s row and a use are instances, not arms an object sits
/// beneath); the rows are in order of component then object
/// (`OutOfOrder`), one at most per object (`Duplicate`). Each arm that
/// shows an object has that object's row naming it (`WrongKind`, on the
/// arm). A region whose holder sits beneath an arm comes after that arm's
/// region among its component's regions, so the machine has worked out
/// which arm shows before it reaches the region, and no region holds
/// itself; and a use's holder sits beneath none (`WrongKind`, on the
/// region).
///
/// Created content has no rows here: a row naming an object an element
/// makes, or an arm on the created route, is refused (`WrongKind`). An
/// element at an arm sits beneath that arm, one made with an instance
/// beneath the arm its holder sits beneath, and one under another
/// element beneath that element's arm; each of its named objects sits
/// beneath the element's arm. That is the one answer to which arm an
/// object sits beneath ([`Made`] says which element makes an object).
///
/// Run after the view's ranges and the elements are checked; charged one
/// unit per row and the bits of the tables' lengths per lookup.
pub(crate) fn object_arms(t: &Tables, made: &Made, meter: &mut Meter) -> LoadResult<Under> {
    let rows = &t.object_arms;
    let mut last: Option<(u32, u32)> = None;
    for (row, one) in rows.iter().enumerate() {
        meter.charge(1, Table::ObjectArms, row)?;
        let Some(component) = t.components.get(one.component.index()) else {
            return meter.fail(Table::ObjectArms, row, "component", Problem::OutOfRange);
        };
        if one.object.0 >= component.objects {
            return meter.fail(Table::ObjectArms, row, "object", Problem::OutOfRange);
        }
        let Some(region) = t.arms.get(one.arm.index()).and_then(|arm| t.regions.get(arm.region.index())) else {
            return meter.fail(Table::ObjectArms, row, "arm", Problem::OutOfRange);
        };
        if region.component != one.component {
            return meter.fail(Table::ObjectArms, row, "arm", Problem::NotOwned);
        }
        if !matches!(region.kind, RegionKind::If | RegionKind::Hidden | RegionKind::Match) {
            return meter.fail(Table::ObjectArms, row, "arm", Problem::WrongKind);
        }
        if t.arms.get(one.arm.index()).is_some_and(|arm| arm.route == ArmRoute::Created) {
            return meter.fail(Table::ObjectArms, row, "arm", Problem::WrongKind);
        }
        meter.charge(made.steps(), Table::ObjectArms, row)?;
        if made.element_of(one.component, one.object).is_some() {
            return meter.fail(Table::ObjectArms, row, "object", Problem::WrongKind);
        }
        let here = (one.component.0, one.object.0);
        match last {
            Some(before) if before == here => return meter.fail(Table::ObjectArms, row, "object", Problem::Duplicate),
            Some(before) if before > here => return meter.fail(Table::ObjectArms, row, "object", Problem::OutOfOrder),
            _ => {}
        }
        last = Some(here);
    }
    // A lookup is a binary search of the sorted rows.
    let file_log = usize::try_from(usize::BITS.saturating_sub(rows.len().leading_zeros())).unwrap_or(usize::MAX).saturating_add(1);
    let in_file = |component: ComponentId, object: ObjectId| -> Option<ArmId> {
        rows.binary_search_by(|one| (one.component, one.object).cmp(&(component, object)))
            .ok()
            .and_then(|at| rows.get(at))
            .map(|one| one.arm)
    };
    // The arm each element sits beneath, in order: an element is under an
    // earlier one only, which the elements' checks made sure of.
    let mut element_arms: Vec<Option<ArmId>> = Vec::with_capacity(t.elements.len());
    for (row, element) in t.elements.iter().enumerate() {
        meter.charge(file_log, Table::Elements, row)?;
        let arm = match element.at {
            ElementAt::Arm(arm) => Some(arm),
            ElementAt::Instance { holder, .. } => in_file(element.component, holder),
            ElementAt::Under { element: above, .. } => element_arms.get(above.index()).copied().flatten(),
        };
        element_arms.push(arm);
    }
    let log = file_log.saturating_add(made.steps());
    let arm_of = |component: ComponentId, object: ObjectId| -> Option<ArmId> {
        match made.element_of(component, object) {
            Some(element) => element_arms.get(element.index()).copied().flatten(),
            None => in_file(component, object),
        }
    };
    // Where an arm is: its region's position among its component's
    // regions, and its own among the region's arms. The rows above name
    // only arms whose region exists.
    let at = |arm: ArmId| -> Option<ArmAt> {
        let row = t.arms.get(arm.index())?;
        let region = t.regions.get(row.region.index())?;
        let first = t.components.get(region.component.index())?.regions.start;
        Some(ArmAt {
            region: row.region.0.checked_sub(first)?,
            arm: arm.0.checked_sub(region.arms.start)?,
        })
    };
    for (row, arm) in t.arms.iter().enumerate() {
        let Shows::Object(object) = arm.shows else { continue };
        meter.charge(log, Table::Arms, row)?;
        let component = t.regions.get(arm.region.index()).map_or(ComponentId(u32::MAX), |region| region.component);
        // A file arm shows an object the scene file holds, so its own row
        // names it; a made object beneath the arm (made with an instance in
        // a holder there) has no row and is not the file's to show.
        let shown_beneath = match arm.route {
            ArmRoute::File => in_file(component, object),
            ArmRoute::Created => arm_of(component, object),
        };
        if shown_beneath.map(|arm| arm.index()) != Some(row) {
            return meter.fail(Table::Arms, row, "shows", Problem::WrongKind);
        }
    }
    let mut under = Under {
        bindings: Vec::with_capacity(t.bindings.len()),
        made: Vec::with_capacity(t.bindings.len()),
        inputs: Vec::with_capacity(t.inputs.len()),
        regions: Vec::with_capacity(t.regions.len()),
    };
    let bt_log = usize::try_from(usize::BITS.saturating_sub(t.binding_targets.len().leading_zeros())).unwrap_or(usize::MAX).saturating_add(1);
    for (row, binding) in t.bindings.iter().enumerate() {
        meter.charge(log.saturating_add(bt_log), Table::Bindings, row)?;
        under.bindings.push(arm_of(binding.component, binding.object).and_then(at));
        let id = BindingId(u32::try_from(row).unwrap_or(u32::MAX));
        let root_made = binding.object == ObjectId(0) && !t.binding_targets_of(id).is_empty();
        under.made.push(made.element_of(binding.component, binding.object).is_some() || root_made);
    }
    for (row, input) in t.inputs.iter().enumerate() {
        meter.charge(log, Table::Inputs, row)?;
        under.inputs.push(arm_of(input.component, input.object).and_then(at));
    }
    for (row, region) in t.regions.iter().enumerate() {
        meter.charge(log, Table::Regions, row)?;
        let held = arm_of(region.component, region.object).and_then(at);
        if let Some(held) = held {
            let position = t.components.get(region.component.index()).and_then(|c| u32::try_from(row).ok()?.checked_sub(c.regions.start));
            if region.kind == RegionKind::Use || position.is_none_or(|position| held.region >= position) {
                return meter.fail(Table::Regions, row, "object", Problem::WrongKind);
            }
        }
        under.regions.push(held);
    }
    Ok(under)
}

/// The one-writer check against the scene pool: a property a binding writes
/// may not also be keyed by an animation. The scene pool is not in this
/// crate, so whoever holds it answers `keyed(component, object, key)`, and
/// this asks it once per binding of a loaded plan, in row order, refusing
/// the first binding it answers yes for (`Animated`, field `key`).
pub fn check_animated(plan: &Plan, mut keyed: impl FnMut(ComponentId, ObjectId, &str) -> bool) -> Result<(), Malformed> {
    let t = plan.tables();
    for (row, binding) in t.bindings.iter().enumerate() {
        let key = t.string(binding.key).unwrap_or_default();
        if keyed(binding.component, binding.object, key) {
            return Err(malformed(Table::Bindings, row, "key", Problem::Animated));
        }
    }
    Ok(())
}
