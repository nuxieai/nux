//! The loader's checks of the router: its slot, its routes and the rows of
//! its stack (`check_router_rows`), the rows that hand its values from
//! outside the code (`check_router_handing`), and what code may do with a
//! router value, a place and an entry (`check_router_code`).
//!
//! A plan with a router keeps its stack as the value of one root slot. The
//! value is an ordinary record of an ordinary shape, so it is measured,
//! stored and saved with the record like any value; what makes it a router
//! is that only the router's functions ([`RouterOp`]) look inside it. A
//! value of the router slot's type, or of its entries' type, is the
//! router's own wherever a row declares it: a prop, a parameter, an own
//! slot, a derive. The loader follows, for every body of such a plan,
//! which values on the stack and in the locals are a router, a place or an
//! entry, and refuses code that would compare one, join one into text, put
//! a router or a place in a list or a record, or store one anywhere its
//! type is not wanted. A router may be handed on as a prop, an argument or
//! an own slot, and stored back in the router's slot, where the machine
//! settles it against the stack the record holds.

use crate::flow::{DISABLED_KEY, Detent, Fill, On, PropType, RegionKind, Swipe, SwipeDisabled, TAP_EVENT};
use crate::ids::{ActionId, ComponentId, ReadId, RowId, SlotId, TypeId};
use crate::instr::{Builtin, Instr, RouterOp};
use crate::limits::{MAX_DETENTS, MAX_PRESENTED, MAX_ROUTE_PARAMS, MAX_VALUE_DEPTH};
use crate::load::{LoadResult, Meter, Problem, Table, inside};
use crate::load_flow::check_fill;
use crate::tables::{FieldRow, Place, Tables, TypeKind};
use crate::value::Value;
use std::cell::Cell;

/// The router's rows. In a plan with no router, none of its tables holds a
/// row. In a plan with one: no `routes`; the slot exists, is in the record,
/// is not saved, has the router's shape and starts as the empty stack; the
/// root's component, if named, is not one a row shows; and each route's
/// name, path, parameters, component, presentation, detents, swipe and
/// props are in range, owned and within their limits; each parent is as [`check_parents`] says; and each control a
/// swipe presses is one of its component's, as [`check_swipe_controls`]
/// says. Charged one unit per row looked at.
pub(crate) fn check_router_rows(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    let Some(router) = t.router else {
        let held = [
            (Table::StackRoutes, t.stack_routes.len()),
            (Table::PathParams, t.path_params.len()),
            (Table::Detents, t.detents.len()),
            (Table::StackProps, t.stack_props.len()),
            (Table::SwipeControls, t.swipe_controls.len()),
            (Table::SwipeSides, t.swipe_sides.len()),
        ];
        meter.charge(held.len(), Table::Router, 0)?;
        if let Some((table, _)) = held.iter().find(|(_, len)| *len > 0) {
            return meter.fail(*table, 0, "router", Problem::NoRouter);
        }
        return Ok(());
    };
    meter.charge(1, Table::Router, 0)?;
    if !t.routes.is_empty() || !t.route_props.is_empty() {
        return meter.fail(Table::Router, 0, "routes", Problem::BothRouteForms);
    }
    let Some(slot) = t.slots.get(router.slot.index()) else {
        return meter.fail(Table::Router, 0, "slot", Problem::OutOfRange);
    };
    if !slot.in_record {
        return meter.fail(Table::Router, 0, "slot", Problem::RouterOutsideRecord);
    }
    if slot.saved {
        return meter.fail(Table::Router, 0, "slot", Problem::RouterSaved);
    }
    if !router_shape(t, slot.ty, meter)? {
        return meter.fail(Table::Router, 0, "slot", Problem::WrongKind);
    }
    check_address_rows(t, router, meter)?;
    if t.body(slot.start) != Some(&[Instr::Router(RouterOp::New), Instr::Return][..]) {
        return meter.fail(Table::Router, 0, "slot", Problem::RouterMisused);
    }
    let strings = t.strings.len();
    for (row, route) in t.stack_routes.iter().enumerate() {
        meter.charge(1, Table::StackRoutes, row)?;
        meter.need(route.name.index() < strings, Table::StackRoutes, row, "name")?;
        meter.need(route.path.index() < strings, Table::StackRoutes, row, "path")?;
        meter.need(route.component.index() < t.components.len(), Table::StackRoutes, row, "component")?;
        meter.need(route.params.within(t.path_params.len()), Table::StackRoutes, row, "params")?;
        if route.params.len > MAX_ROUTE_PARAMS {
            return meter.fail(Table::StackRoutes, row, "params", Problem::TooLarge);
        }
        meter.charge(route.params.len as usize, Table::StackRoutes, row)?;
        if !route.params.iter().all(|p| t.path_params.get(p.index()).is_some_and(|r| r.route.index() == row)) {
            return meter.fail(Table::StackRoutes, row, "params", Problem::NotOwned);
        }
        meter.need(route.detents.within(t.detents.len()), Table::StackRoutes, row, "detents")?;
        if route.detents.len > MAX_DETENTS {
            return meter.fail(Table::StackRoutes, row, "detents", Problem::TooLarge);
        }
        meter.charge(route.detents.len as usize, Table::StackRoutes, row)?;
        if !route.detents.iter().all(|d| t.detents.get(d.index()).is_some_and(|r| r.route.index() == row)) {
            return meter.fail(Table::StackRoutes, row, "detents", Problem::NotOwned);
        }
        if let Swipe::Control { id, .. } = route.swipe {
            meter.need(id.index() < strings, Table::StackRoutes, row, "swipe")?;
        }
        meter.need(route.props.within(t.stack_props.len()), Table::StackRoutes, row, "props")?;
        let props = t.components.get(route.component.index()).map_or(0, |c| c.props.len);
        if route.props.len != props {
            return meter.fail(Table::StackRoutes, row, "props", Problem::WrongCount);
        }
        meter.charge(route.props.len as usize, Table::StackRoutes, row)?;
        if !route.props.iter().all(|p| t.stack_props.get(p.index()).is_some_and(|r| r.route.index() == row)) {
            return meter.fail(Table::StackRoutes, row, "props", Problem::NotOwned);
        }
        if let Some(presentationend) = route.presentationend {
            meter.need(presentationend.index() < t.actions.len(), Table::StackRoutes, row, "presentationend")?;
            if t.params(presentationend).is_none_or(|params| !params.is_empty()) {
                return meter.fail(Table::StackRoutes, row, "presentationend", Problem::WrongCount);
            }
        }
        if let Some(timing) = route.timing {
            crate::load::check_presentation_timing(timing, Table::StackRoutes, row, "timing", meter)?;
        }
    }
    for (row, param) in t.path_params.iter().enumerate() {
        meter.charge(1, Table::PathParams, row)?;
        meter.need(param.name.index() < strings, Table::PathParams, row, "name")?;
        let Some(route) = t.stack_routes.get(param.route.index()) else {
            return meter.fail(Table::PathParams, row, "route", Problem::OutOfRange);
        };
        if !inside(row, route.params.start, route.params.len) {
            return meter.fail(Table::PathParams, row, "route", Problem::NotOwned);
        }
    }
    check_parents(t, meter)?;
    for (row, detent) in t.detents.iter().enumerate() {
        meter.charge(1, Table::Detents, row)?;
        let Some(route) = t.stack_routes.get(detent.route.index()) else {
            return meter.fail(Table::Detents, row, "route", Problem::OutOfRange);
        };
        if !inside(row, route.detents.start, route.detents.len) {
            return meter.fail(Table::Detents, row, "route", Problem::NotOwned);
        }
        match detent.detent {
            Detent::Points(n) | Detent::Percent(n) if !n.is_finite() => {
                return meter.fail(Table::Detents, row, "detent", Problem::NotFinite);
            }
            Detent::Points(n) if n <= 0.0 => {
                return meter.fail(Table::Detents, row, "detent", Problem::OutOfRange);
            }
            Detent::Percent(n) if n <= 0.0 || n > 100.0 => {
                return meter.fail(Table::Detents, row, "detent", Problem::OutOfRange);
            }
            _ => {}
        }
    }
    for (row, fill) in t.stack_props.iter().enumerate() {
        meter.charge(1, Table::StackProps, row)?;
        let Some(route) = t.stack_routes.get(fill.route.index()) else {
            return meter.fail(Table::StackProps, row, "route", Problem::OutOfRange);
        };
        if !inside(row, route.props.start, route.props.len) {
            return meter.fail(Table::StackProps, row, "route", Problem::NotOwned);
        }
        // The fill for the prop at this row's position among the route's
        // rows. The routes' loop checked the counts match.
        let position = row.saturating_sub(route.props.start as usize);
        let Some(prop) = t.props_of(route.component).and_then(|props| props.get(position)) else {
            return meter.fail(Table::StackProps, row, "route", Problem::OutOfRange);
        };
        check_fill(t, fill.fill, prop.ty, Table::StackProps, row, meter)?;
    }
    check_swipe_controls(t, meter)
}

/// The rows each stack route is nested under, read after the routes' and
/// parameters' own rows are checked. A row nested under none fills
/// nothing. A parent is an earlier row, so no chain loops; the row says,
/// for each of the parent's parameters, which of its own fills it, one
/// position each and each among its own, so `open` fills the parent's page
/// from the place's values; and a chain, the row and every row it is
/// nested under, is at most [`MAX_PRESENTED`] rows long, as many as the
/// stack may hold. No name is compared: that a nested row's path holds its
/// parent's names is the compiler's to say. Charged one unit per row, and
/// one per position read.
fn check_parents(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    let mut chains: Vec<u32> = Vec::with_capacity(t.stack_routes.len());
    for (row, route) in t.stack_routes.iter().enumerate() {
        meter.charge(1, Table::StackRoutes, row)?;
        let Some(parent) = route.parent else {
            if !route.fills.is_empty() {
                return meter.fail(Table::StackRoutes, row, "fills", Problem::FillsWithoutParent);
            }
            chains.push(1);
            continue;
        };
        // `chains` holds one length per earlier row, so a later parent, or
        // one past the table, has none.
        let (Some(above), Some(chain)) = (t.stack_routes.get(parent.index()), chains.get(parent.index()))
        else {
            return meter.fail(Table::StackRoutes, row, "parent", Problem::ParentNotEarlier);
        };
        if route.surface != above.surface {
            return meter.fail(Table::StackRoutes, row, "surface", Problem::SurfaceMismatch);
        }
        if route.fills.len() != above.params.len as usize {
            return meter.fail(Table::StackRoutes, row, "fills", Problem::ParentParamMissing);
        }
        for position in &route.fills {
            meter.charge(1, Table::StackRoutes, row)?;
            if u32::from(*position) >= route.params.len {
                return meter.fail(Table::StackRoutes, row, "fills", Problem::ParentParamMissing);
            }
        }
        let chain = chain.saturating_add(1);
        if chain > MAX_PRESENTED {
            return meter.fail(Table::StackRoutes, row, "parent", Problem::ChainTooLong);
        }
        chains.push(chain);
    }
    Ok(())
}

/// The controls a swipe presses, read after the components' own rows are
/// checked. Each names its component, an `id` in the string pool and an
/// object of the component; its handler is that object's handler of
/// [`TAP_EVENT`], of its component, taking no values; its sides are in
/// range and its own; and a `disabled=` worked out as the view runs is a
/// binding of that object under [`DISABLED_KEY`]. No two name the same
/// component and `id`. Each side names its control back, a region of the
/// control's component that shows one of its arms (an `if`, its hidden
/// form or a `match`, never a `for` or a use), and an arm of it. Charged
/// one unit per row looked at, and the rows again for the pairs.
fn check_swipe_controls(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    let strings = t.strings.len();
    for (row, control) in t.swipe_controls.iter().enumerate() {
        meter.charge(1, Table::SwipeControls, row)?;
        let Some(component) = t.components.get(control.component.index()) else {
            return meter.fail(Table::SwipeControls, row, "component", Problem::OutOfRange);
        };
        meter.need(control.id.index() < strings, Table::SwipeControls, row, "id")?;
        meter.need(control.object.0 < component.objects, Table::SwipeControls, row, "object")?;
        let Some(handler) = t.handlers.get(control.handler.index()) else {
            return meter.fail(Table::SwipeControls, row, "handler", Problem::OutOfRange);
        };
        let taps = handler.component == control.component
            && handler.object == control.object
            && t.string(handler.event) == Some(TAP_EVENT)
            && t.event_values(control.handler).is_some_and(<[_]>::is_empty);
        if !taps {
            return meter.fail(Table::SwipeControls, row, "handler", Problem::WrongKind);
        }
        meter.need(control.sides.within(t.swipe_sides.len()), Table::SwipeControls, row, "sides")?;
        meter.charge(control.sides.len as usize, Table::SwipeControls, row)?;
        if !control.sides.iter().all(|side| t.swipe_sides.get(side.index()).is_some_and(|r| r.control.index() == row)) {
            return meter.fail(Table::SwipeControls, row, "sides", Problem::NotOwned);
        }
        if let SwipeDisabled::Bound(binding) = control.disabled {
            let Some(bound) = t.bindings.get(binding.index()) else {
                return meter.fail(Table::SwipeControls, row, "disabled", Problem::OutOfRange);
            };
            if bound.component != control.component || bound.object != control.object {
                return meter.fail(Table::SwipeControls, row, "disabled", Problem::NotOwned);
            }
            if t.string(bound.key) != Some(DISABLED_KEY) {
                return meter.fail(Table::SwipeControls, row, "disabled", Problem::WrongKind);
            }
        }
    }
    // No two rows for one pair: the rule reads the one row a pair has.
    meter.charge(t.swipe_controls.len(), Table::SwipeControls, 0)?;
    let mut pairs: Vec<(u32, &str, usize)> = t
        .swipe_controls
        .iter()
        .enumerate()
        .map(|(row, control)| (control.component.0, t.string(control.id).unwrap_or_default(), row))
        .collect();
    crate::compact_sort::sort_unstable(&mut pairs);
    if let Some(pair) = pairs.windows(2).find(|pair| matches!(pair, [one, two] if one.0 == two.0 && one.1 == two.1)) {
        let row = pair.iter().map(|(_, _, row)| *row).max().unwrap_or(0);
        return meter.fail(Table::SwipeControls, row, "id", Problem::Duplicate);
    }
    for (row, side) in t.swipe_sides.iter().enumerate() {
        meter.charge(1, Table::SwipeSides, row)?;
        let Some(control) = t.swipe_controls.get(side.control.index()) else {
            return meter.fail(Table::SwipeSides, row, "control", Problem::OutOfRange);
        };
        if !inside(row, control.sides.start, control.sides.len) {
            return meter.fail(Table::SwipeSides, row, "control", Problem::NotOwned);
        }
        let Some(region) = t.regions.get(side.region.index()) else {
            return meter.fail(Table::SwipeSides, row, "region", Problem::OutOfRange);
        };
        if region.component != control.component {
            return meter.fail(Table::SwipeSides, row, "region", Problem::NotOwned);
        }
        if matches!(region.kind, RegionKind::For | RegionKind::Use | RegionKind::Children) {
            return meter.fail(Table::SwipeSides, row, "region", Problem::WrongKind);
        }
        if side.arm >= region.arms.len {
            return meter.fail(Table::SwipeSides, row, "arm", Problem::OutOfRange);
        }
    }
    Ok(())
}

/// The three fields of the router row a location and an address read.
/// `location`, when named, is a type row of a location's shape
/// ([`location_shape`]), the type the machine makes a location as.
/// `notfound`, when named, is a row of `stack_routes` whose path takes no
/// parameters, since an address that matched nothing has no values to give
/// it. `navigate`, when named, is an entry a client starts, whose trigger is
/// an event and whose action takes exactly one value, of the type
/// `location` names: the `on` line that hears the event an address raises.
/// Charged one unit for each, and the location's shape as
/// [`location_shape`] charges it.
fn check_address_rows(t: &Tables, router: crate::flow::Router, meter: &mut Meter) -> LoadResult<()> {
    meter.charge(3, Table::Router, 0)?;
    if let Some(ty) = router.location {
        if ty.index() >= t.types.len() {
            return meter.fail(Table::Router, 0, "location", Problem::OutOfRange);
        }
        if !location_shape(t, ty, meter)? {
            return meter.fail(Table::Router, 0, "location", Problem::WrongKind);
        }
    }
    if let Some(row) = router.notfound {
        let Some(route) = t.stack_routes.get(row.index()) else {
            return meter.fail(Table::Router, 0, "notfound", Problem::OutOfRange);
        };
        if route.params.len != 0 {
            return meter.fail(Table::Router, 0, "notfound", Problem::WrongKind);
        }
    }
    if let Some(entry) = router.navigate {
        let Some(row) = t.entries.get(entry.index()) else {
            return meter.fail(Table::Router, 0, "navigate", Problem::OutOfRange);
        };
        // The event an address raises is a client's.
        if !matches!(row.on, On::Event(_)) || row.starts != Place::Client {
            return meter.fail(Table::Router, 0, "navigate", Problem::WrongKind);
        }
        let Some(params) = t.params(row.action) else {
            return meter.fail(Table::Router, 0, "navigate", Problem::OutOfRange);
        };
        let [location] = params else {
            return meter.fail(Table::Router, 0, "navigate", Problem::WrongCount);
        };
        // The location's own type, the one the row names: a plan that names
        // none has no location for the line to take.
        if router.location != Some(location.ty) {
            return meter.fail(Table::Router, 0, "navigate", Problem::WrongKind);
        }
    }
    Ok(())
}

/// Whether `ty` is a location's shape: a record of a route (a number), the
/// parameter values (a list of texts) and the query as the address handed
/// it (a text).
fn location_shape(t: &Tables, ty: TypeId, meter: &mut Meter) -> LoadResult<bool> {
    meter.charge(5, Table::Router, 0)?;
    let Some(TypeKind::Shape { .. }) = t.type_kind(ty) else {
        return Ok(false);
    };
    let Some([route, params, query]) = t.fields_of(ty) else {
        return Ok(false);
    };
    let texts = match t.type_kind(params.ty) {
        Some(TypeKind::List(item)) => matches!(t.type_kind(*item), Some(TypeKind::Text)),
        _ => false,
    };
    Ok(matches!(t.type_kind(route.ty), Some(TypeKind::Number)) && texts && matches!(t.type_kind(query.ty), Some(TypeKind::Text)))
}

/// Whether `ty` is the router's shape: a record of the entries, a list of
/// records of an id (a number), a route (a number), the parameter values
/// (a list of texts) and the query (a text), and the next id (a number).
fn router_shape(t: &Tables, ty: TypeId, meter: &mut Meter) -> LoadResult<bool> {
    meter.charge(9, Table::Router, 0)?;
    let kinds = |ty| t.type_kind(ty);
    let fields = |ty| match kinds(ty) {
        Some(TypeKind::Shape { .. }) => t.fields_of(ty),
        _ => None,
    };
    let is = |ty, want: fn(&TypeKind) -> bool| kinds(ty).is_some_and(want);
    let number = |k: &TypeKind| matches!(k, TypeKind::Number);
    let Some([entries, next]) = fields(ty) else {
        return Ok(false);
    };
    let Some(TypeKind::List(entry)) = kinds(entries.ty) else {
        return Ok(false);
    };
    let Some([id, route, params, query]) = fields(*entry) else {
        return Ok(false);
    };
    let texts = match kinds(params.ty) {
        Some(TypeKind::List(item)) => is(*item, |k| matches!(k, TypeKind::Text)),
        _ => false,
    };
    let text = |k: &TypeKind| matches!(k, TypeKind::Text);
    Ok(is(next.ty, number) && is(id.ty, number) && is(route.ty, number) && texts && is(query.ty, text))
}

/// The router's types: the router slot's own, the type of one of its
/// entries, and, in a plan whose router row names one, the type of a
/// location, which `path` makes and the event an address raises carries. A
/// value of a type that holds any of them is tracked as the router's own
/// wherever code reads it from a row that declares it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RouterTypes {
    pub(crate) router: TypeId,
    pub(crate) entry: TypeId,
    pub(crate) place: Option<TypeId>,
}

/// The router's types, in a plan whose router slot has the router's shape
/// and whose router row's location type has a location's shape
/// (`check_router_rows` checked both first). The location type is the
/// row's, never found from what reads it.
pub(crate) fn router_types(t: &Tables) -> Option<RouterTypes> {
    let router = t.router?;
    let slot = t.slots.get(router.slot.index())?;
    let entries = t.fields_of(slot.ty)?.first()?;
    let Some(TypeKind::List(entry)) = t.type_kind(entries.ty) else {
        return None;
    };
    Some(RouterTypes {
        router: slot.ty,
        entry: *entry,
        place: router.location,
    })
}

/// Which types hold the router's own, read from the type rows once for a
/// plan with a router: the router's type, its entries' type, and an
/// optional, a list or a shape that holds one, however deep. A map is not
/// followed: what it holds is never the router's own.
pub(crate) struct Holds {
    pub(crate) types: RouterTypes,
    held: Vec<bool>,
}

impl Holds {
    fn held(&self, ty: TypeId) -> bool {
        self.held.get(ty.index()).copied().unwrap_or(false)
    }
}

/// [`Holds`] for a plan with a router, `None` for one without. Each type
/// is marked from the types it holds, back from the router's two types, so
/// a cycle of types ends and the work is the rows'. Charged one unit per
/// type and per field.
pub(crate) fn router_holds(t: &Tables, meter: &mut Meter) -> LoadResult<Option<Holds>> {
    let Some(types) = router_types(t) else {
        return Ok(None);
    };
    let count = t.types.len();
    meter.charge(
        count
            .saturating_add(t.fields.len())
            .saturating_add(t.variants.len())
            .saturating_add(t.variant_fields.len()),
        Table::Types,
        0,
    )?;
    // For each type, the types that hold it.
    let mut holders: Vec<Vec<u32>> = vec![Vec::new(); count];
    let mut add = |inner: TypeId, holder: usize| {
        if let (Some(list), Ok(holder)) = (holders.get_mut(inner.index()), u32::try_from(holder)) {
            list.push(holder);
        }
    };
    for (row, kind) in t.types.iter().enumerate() {
        match kind {
            TypeKind::Optional(inner) | TypeKind::List(inner) => add(*inner, row),
            TypeKind::Shape { .. } => {
                for field in t.fields_of(TypeId(u32::try_from(row).unwrap_or(u32::MAX))).unwrap_or_default() {
                    add(field.ty, row);
                }
            }
            TypeKind::TaggedEnum { variants } => {
                for vid in variants.iter() {
                    if let Some(v) = t.variants.get(vid.index()) {
                        for fid in v.fields.iter() {
                            if let Some(f) = t.variant_fields.get(fid.index()) {
                                add(f.ty, row);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut held = vec![false; count];
    let mut next: Vec<usize> = Vec::new();
    for ty in [Some(types.router), Some(types.entry), types.place].into_iter().flatten() {
        if let Some(mark) = held.get_mut(ty.index()) {
            if !*mark {
                *mark = true;
                next.push(ty.index());
            }
        }
    }
    while let Some(at) = next.pop() {
        for &holder in holders.get(at).map(Vec::as_slice).unwrap_or_default() {
            if let Some(mark) = held.get_mut(holder as usize) {
                if !*mark {
                    *mark = true;
                    next.push(holder as usize);
                }
            }
        }
    }
    Ok(Some(Holds { types, held }))
}

/// Which types can keep an entry or a router value outside the router's
/// slot: the entries' type, the router's own type, and an optional, a
/// list, a shape or a map that holds either, however deep. Each type is
/// marked from the types it holds, back from those two, so a cycle of
/// types ends and the work is the rows': one unit per type and per field,
/// the caller's to charge.
fn kept_types(t: &Tables, types: RouterTypes) -> Vec<bool> {
    let count = t.types.len();
    // For each type, the types that hold it.
    let mut holders: Vec<Vec<u32>> = vec![Vec::new(); count];
    let mut add = |inner: TypeId, holder: usize| {
        if let (Some(list), Ok(holder)) = (holders.get_mut(inner.index()), u32::try_from(holder)) {
            list.push(holder);
        }
    };
    for (row, kind) in t.types.iter().enumerate() {
        match kind {
            TypeKind::Optional(inner) | TypeKind::List(inner) => add(*inner, row),
            TypeKind::Map { value, .. } => add(*value, row),
            TypeKind::Shape { .. } => {
                for field in t.fields_of(TypeId(u32::try_from(row).unwrap_or(u32::MAX))).unwrap_or_default() {
                    add(field.ty, row);
                }
            }
            TypeKind::TaggedEnum { variants } => {
                for vid in variants.iter() {
                    if let Some(v) = t.variants.get(vid.index()) {
                        for fid in v.fields.iter() {
                            if let Some(f) = t.variant_fields.get(fid.index()) {
                                add(f.ty, row);
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
    let mut held = vec![false; count];
    let mut next: Vec<usize> = Vec::new();
    for ty in [types.entry, types.router] {
        if let Some(mark) = held.get_mut(ty.index()) {
            if !*mark {
                *mark = true;
                next.push(ty.index());
            }
        }
    }
    while let Some(at) = next.pop() {
        for &holder in holders.get(at).map(Vec::as_slice).unwrap_or_default() {
            if let Some(mark) = held.get_mut(holder as usize) {
                if !*mark {
                    *mark = true;
                    next.push(holder as usize);
                }
            }
        }
    }
    held
}

/// The root slots other than the router's whose type can keep an entry or
/// a router value ([`kept_types`]): the entries' type, the router's type,
/// or an optional, a list, a shape or a map that holds either, however
/// deep. Where the record is whole, an entry kept in one outside a router
/// value has an id the router has given out, and a router value in one is
/// a stack ([`Tables::largest_kept`]). Read from the type rows when the
/// plan loads, so nothing is stored in the plan; empty for a plan with no
/// router. In slot order. Charged one unit per type, per field and per
/// slot.
pub(crate) fn kept_slots(t: &Tables, meter: &mut Meter) -> LoadResult<Vec<SlotId>> {
    let Some(types) = router_types(t) else {
        return Ok(Vec::new());
    };
    meter.charge(
        t.types
            .len()
            .saturating_add(t.fields.len())
            .saturating_add(t.variants.len())
            .saturating_add(t.variant_fields.len())
            .saturating_add(t.slots.len()),
        Table::Types,
        0,
    )?;
    let held = kept_types(t, types);
    let router = t.router.map(|router| router.slot);
    Ok(t.slots
        .iter()
        .enumerate()
        .filter(|(_, slot)| held.get(slot.ty.index()).copied().unwrap_or(false))
        .map(|(row, _)| SlotId(u32::try_from(row).unwrap_or(u32::MAX)))
        .filter(|slot| Some(*slot) != router)
        .collect())
}

/// How deep a tag nests optionals, lists and records around the router's
/// own, so a walk of one stays bounded and a cycle of types ends. The
/// compiler writes no type nesting more than [`MAX_VALUE_DEPTH`] lists
/// (its own bound is held to this one), with an optional around each and
/// one around the whole (it never writes two in a row), so every type it
/// writes is carried. A shape a row declares is one level, however deep
/// its fields go: they are read one level at a time.
const MAX_TAG_DEPTH: usize = 2 * MAX_VALUE_DEPTH as usize + 2;

/// What a value is, when it is the router's own or holds one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Tag {
    /// A router, wherever it came from. Whether storing one can grow the
    /// stack is said of the action's body, not of a tag
    /// ([`stores_handed`]).
    Router,
    Place,
    Entry,
    /// An optional of what it holds, as `top` gives an entry.
    Some(Box<Tag>),
    /// A list of what it holds.
    List(Box<Tag>),
    /// A record the code made: the tag of each field that is not plain, by
    /// its position, in order. A field not listed is plain.
    Record(Vec<(u16, Tag)>),
    /// A value of a shape a row declares that holds the router's own: each
    /// field is what the shape's field's type says, read when it is read.
    Shape(TypeId),
    /// `none` or an empty list, or a value made only of them: it holds
    /// nothing of the router's own, so it stands wherever an entry, an
    /// optional, a list, a record or a plain value is wanted.
    Empty,
    /// The record of arguments a call of an action prop takes, which may
    /// hold the router's own.
    Pack,
    /// A local two paths left holding different values: it is not read.
    Mixed,
}

impl Tag {
    fn depth(&self) -> usize {
        match self {
            Tag::Some(inner) | Tag::List(inner) => inner.depth().saturating_add(1),
            Tag::Record(fields) => fields.iter().map(|(_, tag)| tag.depth()).max().unwrap_or(0).saturating_add(1),
            _ => 1,
        }
    }

    /// How many tags it is made of: the work a copy or a comparison of it
    /// takes.
    fn size(&self) -> usize {
        match self {
            Tag::Some(inner) | Tag::List(inner) => inner.size().saturating_add(1),
            Tag::Record(fields) => fields.iter().fold(1usize, |sum, (_, tag)| sum.saturating_add(tag.size())),
            _ => 1,
        }
    }

    /// Whether it holds nothing of the router's own: what is plain, with
    /// `none` and empty lists in it.
    fn bare(&self) -> bool {
        match self {
            Tag::Empty => true,
            Tag::Some(inner) | Tag::List(inner) => inner.bare(),
            Tag::Record(fields) => fields.iter().all(|(_, tag)| tag.bare()),
            _ => false,
        }
    }

    /// Whether it may be held in an optional, a list or a record: anything
    /// but a router, a place, an argument record or a mixed local.
    fn holdable(&self) -> bool {
        !matches!(self, Tag::Router | Tag::Place | Tag::Pack | Tag::Mixed)
    }

    /// An optional of `self`; `none` of nothing is still nothing.
    fn some(self) -> Option<Tag> {
        match self {
            Tag::Empty => Some(Tag::Empty),
            other if !other.holdable() => None,
            other => Some(Tag::Some(Box::new(other))),
        }
    }

    /// A list of `self`.
    fn list(self) -> Option<Tag> {
        match self {
            Tag::Empty => Some(Tag::Empty),
            other if !other.holdable() => None,
            other => Some(Tag::List(Box::new(other))),
        }
    }

    /// The tag of the field at `index` of a record so tagged. A record's
    /// fields are kept in order of position, each once, so it is found by
    /// halving.
    fn field_of(fields: &[(u16, Tag)], index: u16) -> Option<&Tag> {
        let at = fields.binary_search_by_key(&index, |(at, _)| *at).ok()?;
        fields.get(at).map(|(_, tag)| tag)
    }
}

/// Each position of two lists kept in order of position, each position
/// once, with what each list holds there, in order: one pass over both.
fn merged<'a, K: Ord + Copy>(x: &'a [(K, Tag)], y: &'a [(K, Tag)]) -> impl Iterator<Item = (K, Option<&'a Tag>, Option<&'a Tag>)> + 'a {
    let (mut i, mut j) = (0usize, 0usize);
    core::iter::from_fn(move || {
        let next = match (x.get(i), y.get(j)) {
            (None, None) => return None,
            (Some((p, a)), Some((q, b))) if p == q => {
                i = i.saturating_add(1);
                j = j.saturating_add(1);
                (*p, Some(a), Some(b))
            }
            (Some((p, a)), Some((q, _))) if p < q => {
                i = i.saturating_add(1);
                (*p, Some(a), None)
            }
            (Some((p, a)), None) => {
                i = i.saturating_add(1);
                (*p, Some(a), None)
            }
            (_, Some((q, b))) => {
                j = j.saturating_add(1);
                (*q, None, Some(b))
            }
        };
        Some(next)
    })
}

/// The tag of a value of type `ty`, as a row declares it: `None` for a type
/// that holds nothing of the router's own. A shape that holds the router's own is [`Tag::Shape`], its fields read
/// one level at a time.
pub(crate) fn tag_of(t: &Tables, holds: Option<&Holds>, ty: TypeId) -> Option<Tag> {
    let holds = holds?;
    let types = holds.types;
    let mut at = ty;
    let mut shape: Vec<bool> = Vec::new();
    let place = |at: TypeId| types.place == Some(at);
    loop {
        if at == types.router || at == types.entry || place(at) {
            break;
        }
        if !holds.held(at) {
            return None;
        }
        match t.type_kind(at) {
            Some(TypeKind::Optional(inner)) if shape.len() < MAX_TAG_DEPTH => {
                shape.push(true);
                at = *inner;
            }
            Some(TypeKind::List(inner)) if shape.len() < MAX_TAG_DEPTH => {
                shape.push(false);
                at = *inner;
            }
            Some(TypeKind::Shape { .. }) => break,
            _ => return None,
        }
    }
    let mut tag = if at == types.router {
        Tag::Router
    } else if at == types.entry {
        Tag::Entry
    } else if place(at) {
        Tag::Place
    } else {
        Tag::Shape(at)
    };
    for optional in shape.into_iter().rev() {
        tag = if optional { Tag::Some(Box::new(tag)) } else { Tag::List(Box::new(tag)) };
    }
    Some(tag)
}

/// The rows a body's tags are read against, and the work reading a shape's
/// fields took, which the walk charges ([`check_router_code`]).
struct Look<'t> {
    t: &'t Tables,
    holds: Option<&'t Holds>,
    work: Cell<usize>,
}

impl Look<'_> {
    fn typed(&self, ty: TypeId) -> Option<Tag> {
        self.work.set(self.work.get().saturating_add(1));
        tag_of(self.t, self.holds, ty)
    }

    /// The fields of a shape a row declares, each with its tag.
    fn fields(&self, shape: TypeId) -> Option<Vec<Option<Tag>>> {
        let fields = self.t.fields_of(shape)?;
        Some(fields.iter().map(|field| self.typed(field.ty)).collect())
    }

    /// The tag of the field at `index` of a shape a row declares.
    fn field(&self, shape: TypeId, index: u16) -> Option<Tag> {
        let field = self.t.fields_of(shape)?.get(usize::from(index))?;
        self.typed(field.ty)
    }

    /// Whether a value tagged `given` may stand where one tagged `want` is
    /// wanted: the same tag, a record made
    /// with each field as a declared shape's, or something that holds
    /// nothing of the router's own where anything but a router is wanted.
    fn fits(&self, given: Option<&Tag>, want: Option<&Tag>) -> bool {
        match (given, want) {
            (None, None) => true,
            (Some(g), None) => g.bare(),
            (None, Some(_)) => false,
            (Some(Tag::Empty), Some(w)) => w.holdable(),
            (Some(Tag::Some(g)), Some(Tag::Some(w))) | (Some(Tag::List(g)), Some(Tag::List(w))) => self.fits(Some(g), Some(w)),
            (Some(Tag::Record(given)), Some(Tag::Shape(shape))) => {
                let Some(declared) = self.fields(*shape) else {
                    return false;
                };
                given.iter().all(|(at, _)| usize::from(*at) < declared.len())
                    && declared.iter().enumerate().all(|(at, want)| {
                        let at = u16::try_from(at).unwrap_or(u16::MAX);
                        self.fits(Tag::field_of(given, at), want.as_ref())
                    })
            }
            (Some(g), Some(w)) => g == w && !matches!(g, Tag::Mixed | Tag::Pack),
        }
    }

    /// What two paths reaching one place leave at one position of the
    /// stack, or `Err` when they cannot be told apart from one value.
    fn join(&self, a: Option<&Tag>, b: Option<&Tag>) -> Result<Option<Tag>, ()> {
        match (a, b) {
            (None, None) => Ok(None),
            (None, Some(x)) | (Some(x), None) if x.bare() => Ok(None),
            (Some(Tag::Empty), Some(other)) | (Some(other), Some(Tag::Empty)) if other.holdable() => Ok(Some(other.clone())),
            (Some(Tag::Some(x)), Some(Tag::Some(y))) => Ok(self.join(Some(x), Some(y))?.map(|inner| Tag::Some(Box::new(inner)))),
            (Some(Tag::List(x)), Some(Tag::List(y))) => Ok(self.join(Some(x), Some(y))?.map(|inner| Tag::List(Box::new(inner)))),
            (Some(Tag::Record(x)), Some(Tag::Record(y))) => self.join_fields(x, y),
            (Some(Tag::Record(made)), Some(Tag::Shape(shape))) | (Some(Tag::Shape(shape)), Some(Tag::Record(made))) => {
                let declared = self.fields(*shape).ok_or(())?;
                if made.iter().any(|(at, _)| usize::from(*at) >= declared.len()) {
                    return Err(());
                }
                let fields: Vec<(u16, Tag)> = declared
                    .into_iter()
                    .enumerate()
                    .filter_map(|(at, tag)| Some((u16::try_from(at).ok()?, tag?)))
                    .collect();
                self.join_fields(made, &fields)
            }
            (Some(x), Some(y)) if x == y => Ok(Some(x.clone())),
            _ => Err(()),
        }
    }

    /// Two records' fields joined position by position, in one pass over
    /// both ([`merged`]).
    fn join_fields(&self, x: &[(u16, Tag)], y: &[(u16, Tag)]) -> Result<Option<Tag>, ()> {
        let mut fields = Vec::new();
        for (at, a, b) in merged(x, y) {
            if let Some(tag) = self.join(a, b)? {
                fields.push((at, tag));
            }
        }
        Ok((!fields.is_empty()).then_some(Tag::Record(fields)))
    }
}

/// Whether a constant holds no record: `none`, an empty list, a plain
/// value, or optionals and lists of them. Such a constant holds nothing of
/// the router's own. Walked without recursion, one unit of `work` per value.
fn holds_no_record(value: &Value, work: &Cell<usize>) -> bool {
    let mut next: Vec<&Value> = vec![value];
    while let Some(value) = next.pop() {
        work.set(work.get().saturating_add(1));
        match value {
            Value::Record(_) => return false,
            Value::Some(inner) => next.push(inner),
            Value::List(items) => next.extend(items.iter()),
            _ => {}
        }
    }
    true
}

/// Whether a constant may stand where a value tagged `want` is wanted: one
/// that holds no record ([`holds_no_record`]), or a record of a shape that
/// holds the router's own whose fields that hold it are such constants
/// (or records of the same kind), never a router or an entry itself.
fn constant_fits(look: &Look<'_>, value: &Value, want: &Tag, depth: usize) -> bool {
    if holds_no_record(value, &look.work) {
        return true;
    }
    if depth >= MAX_TAG_DEPTH {
        return false;
    }
    match (value, want) {
        (Value::Some(inner), Tag::Some(want)) => constant_fits(look, inner, want, depth.saturating_add(1)),
        (Value::List(items), Tag::List(want)) => items.iter().all(|item| constant_fits(look, item, want, depth.saturating_add(1))),
        (Value::Record(fields), Tag::Shape(shape)) => {
            let Some(declared) = look.fields(*shape) else {
                return false;
            };
            fields.len() == declared.len()
                && fields.iter().zip(&declared).all(|(field, want)| match want {
                    None => true,
                    Some(want) => constant_fits(look, field, want, depth.saturating_add(1)),
                })
        }
        _ => false,
    }
}

/// Which body is checked, for what it may hold: what its parameters and
/// its value are, from the rows that declare them.
#[derive(Clone, PartialEq)]
pub(crate) struct RouterCode {
    /// The router slot's start, which gives the empty stack.
    pub(crate) start: bool,
    /// The router's slot.
    pub(crate) slot: SlotId,
    /// The tag of each parameter, by position.
    pub(crate) params: Vec<Option<Tag>>,
    /// What the body's value must be.
    pub(crate) returns: Option<Tag>,
    /// The component whose code it is, whose props and own slots it reads.
    pub(crate) component: Option<ComponentId>,
}

impl RouterCode {
    /// The work of making it from its rows, and of comparing it with
    /// another: a unit for it, for each parameter and for each tag it
    /// holds.
    pub(crate) fn size(&self) -> usize {
        let tag = |tag: &Option<Tag>| tag.as_ref().map_or(0, Tag::size);
        let params = self.params.iter().map(tag).fold(self.params.len(), usize::saturating_add);
        params.saturating_add(tag(&self.returns)).saturating_add(1)
    }
}

/// The values on the stack and in the locals that are the router's own,
/// by position, each sorted.
#[derive(Clone, Default, PartialEq)]
struct State {
    stack: Vec<(usize, Tag)>,
    locals: Vec<(u16, Tag)>,
}

impl State {
    /// The work of following it: the size of each tag it holds.
    fn len(&self) -> usize {
        let sizes = self.stack.iter().map(|(_, tag)| tag).chain(self.locals.iter().map(|(_, tag)| tag));
        sizes.fold(0usize, |sum, tag| sum.saturating_add(tag.size()))
    }

    /// A local set to a value of `tag`: an empty one is kept, so `none`
    /// or an empty list read back from it stands where it stood before.
    fn set_local(&mut self, local: u16, tag: Option<Tag>) {
        self.locals.retain(|(at, _)| *at != local);
        if let Some(tag) = tag {
            let at = self.locals.partition_point(|(l, _)| *l < local);
            self.locals.insert(at, (local, tag));
        }
    }

    fn local(&self, local: u16) -> Option<&Tag> {
        self.locals.iter().find(|(at, _)| *at == local).map(|(_, tag)| tag)
    }
}

/// Follow a body of a plan with a router, instruction by instruction, with
/// which values on the stack and in the locals are a router, a place, an
/// entry or hold one, from the depths the body's check found. A value read
/// from a row (a slot, a derive, a parameter, a prop, an own slot) is what
/// the row's type says; a store, a return, an argument handed on and an
/// item of a list must fit what is wanted there ([`Look::fits`]). A router
/// or a place is never compared, joined, listed or put in a record; an
/// entry, or a record that holds one, may be listed, made optional or put
/// in a record, never compared or joined. `none` and an empty list, from
/// an instruction or a constant, hold nothing of the router's own
/// ([`Tag::Empty`]), and so does what is read from one. Jumps go forward
/// and regions are their own stretch of the body, so one pass in order
/// reaches every instruction after every path into it. Two paths that
/// reach one instruction with stack values that are not one tag
/// ([`Look::join`]) refuse the body. Charged one unit per instruction, per
/// tag followed and per field of a shape read.
pub(crate) fn check_router_code(
    t: &Tables,
    instrs: &[Instr],
    depths: &[Option<usize>],
    code: &RouterCode,
    holds: Option<&Holds>,
    meter: &mut Meter,
) -> Result<(), (usize, Problem)> {
    let misused = |pc| Err((pc, Problem::RouterMisused));
    let look = Look { t, holds, work: Cell::new(0) };
    let typed = |ty: TypeId| look.typed(ty);
    let mut states: Vec<Option<State>> = vec![None; instrs.len().saturating_add(1)];
    // For each region's end, whether it filters, and its list's tag.
    let mut regions: Vec<Option<(bool, Option<Tag>)>> = vec![None; instrs.len().saturating_add(1)];
    if let Some(first) = states.first_mut() {
        *first = Some(State::default());
    }
    for (pc, instr) in instrs.iter().enumerate() {
        if !meter.take(look.work.take()) {
            return Err((pc, Problem::TooMuchWork));
        }
        let Some(mut state) = states.get_mut(pc).and_then(Option::take) else {
            continue;
        };
        let Some(depth) = depths.get(pc).copied().flatten() else {
            continue;
        };
        if !meter.take(state.len().saturating_add(1)) {
            return Err((pc, Problem::TooMuchWork));
        }
        let next = pc.saturating_add(1);
        let (pops, pushes) = instr.stack_effect().unwrap_or((0, 0));
        let pops = pops as usize;
        // What is popped, top last; the state keeps what stays.
        let base = depth.saturating_sub(pops);
        let split = state.stack.partition_point(|(at, _)| *at < base);
        let popped: Vec<(usize, Tag)> = state.stack.split_off(split);
        let tag_at = |at: usize| popped.iter().find(|(p, _)| *p == at).map(|(_, tag)| tag);
        let plain = popped.iter().all(|(_, tag)| tag.bare());
        let top = depth.saturating_sub(1);
        let mut push: Option<Tag> = None;
        match *instr {
            Instr::Slot(slot) if slot == code.slot => push = Some(Tag::Router),
            Instr::Slot(slot) => push = t.slots.get(slot.index()).and_then(|row| typed(row.ty)),
            Instr::Derive(derive) => push = t.derives.get(derive.index()).and_then(|row| typed(row.ty)),
            Instr::Param(index) => push = code.params.get(index as usize).cloned().flatten(),
            Instr::Prop(index) => {
                push = code
                    .component
                    .and_then(|c| t.props_of(c))
                    .and_then(|props| props.get(index as usize))
                    .and_then(|prop| match prop.ty {
                        PropType::Value(ty) => typed(ty),
                        PropType::Action(_) => None,
                    });
            }
            Instr::Own(index) => {
                push = code
                    .component
                    .and_then(|c| t.component_slots_of(c))
                    .and_then(|slots| slots.get(index as usize))
                    .and_then(|slot| typed(slot.ty));
            }
            Instr::Local(local) => match state.local(local) {
                Some(Tag::Mixed) => return misused(pc),
                tag => push = tag.cloned(),
            },
            Instr::SetLocal(local) => match tag_at(top) {
                Some(Tag::Place | Tag::Pack | Tag::Mixed) => return misused(pc),
                tag => state.set_local(local, tag.cloned()),
            },
            Instr::None | Instr::List(0) => push = Some(Tag::Empty),
            // A constant is the router's own only as a row declares it; one
            // that holds no record holds nothing of it.
            Instr::Const(data) => {
                if t.data.get(data.index()).is_some_and(|value| holds_no_record(value, &look.work)) {
                    push = Some(Tag::Empty);
                }
            }
            Instr::Some => match tag_at(top) {
                None => {}
                Some(tag) => match tag.clone().some() {
                    Some(tag) if tag.depth() <= MAX_TAG_DEPTH => push = Some(tag),
                    _ => return misused(pc),
                },
            },
            Instr::List(_) => {
                let mut item: Option<Option<Tag>> = None;
                for at in base..depth {
                    let given = tag_at(at);
                    item = Some(match item {
                        None => given.cloned(),
                        Some(known) => match look.join(known.as_ref(), given) {
                            Ok(joined) => joined,
                            Err(()) => return misused(pc),
                        },
                    });
                }
                if let Some(Some(tag)) = item {
                    match tag.list() {
                        Some(tag) if tag.depth() <= MAX_TAG_DEPTH => push = Some(tag),
                        _ => return misused(pc),
                    }
                }
            }
            Instr::Record(count) if takes_own(&look, code, instrs.get(next)) => {
                // The arguments of a call of an action prop that takes the
                // router's own, handed straight to it, are each checked
                // where the prop's parameter has its type, whatever they
                // hold, so a value that only has its record's layout is not
                // taken for one.
                let Some(Instr::CallProp(prop)) = instrs.get(next).copied() else {
                    return misused(pc);
                };
                let Some(fields) = prop_takes(t, code, prop).filter(|fields| fields.len() == count as usize) else {
                    return misused(pc);
                };
                if !fields.iter().enumerate().all(|(i, field)| look.fits(tag_at(base.saturating_add(i)), typed(field.ty).as_ref())) {
                    return misused(pc);
                }
                push = Some(Tag::Pack);
            }
            Instr::Record(_) => {
                // Any other record, as a shape is made: a field may hold an
                // entry, never a router or a place.
                let mut fields = Vec::new();
                for (position, at) in (base..depth).enumerate() {
                    match tag_at(at) {
                        None => {}
                        Some(tag) if !tag.holdable() => return misused(pc),
                        Some(tag) => {
                            let Ok(position) = u16::try_from(position) else {
                                return misused(pc);
                            };
                            fields.push((position, tag.clone()));
                        }
                    }
                }
                if !fields.is_empty() {
                    let tag = Tag::Record(fields);
                    if tag.depth() > MAX_TAG_DEPTH {
                        return misused(pc);
                    }
                    push = Some(tag);
                }
            }
            Instr::Field(index) => match tag_at(top) {
                None => {}
                Some(Tag::Empty) => push = Some(Tag::Empty),
                Some(Tag::Record(fields)) => push = Tag::field_of(fields, index).cloned(),
                Some(Tag::Shape(shape)) => push = look.field(*shape, index),
                Some(_) => return misused(pc),
            },
            Instr::CallProp(_) => {
                // A prop that takes the router's own is called only with
                // the record of arguments checked just before it.
                let wanted = if takes_own(&look, code, Some(instr)) {
                    matches!(tag_at(top), Some(Tag::Pack))
                } else {
                    tag_at(top).is_none_or(|tag| *tag == Tag::Pack || tag.bare())
                };
                if !wanted {
                    return misused(pc);
                }
            }
            Instr::StoreSlot(slot) if slot == code.slot => {
                if !matches!(tag_at(top), Some(Tag::Router)) {
                    return misused(pc);
                }
            }
            Instr::StoreSlot(slot) => {
                let want = t.slots.get(slot.index()).and_then(|row| typed(row.ty));
                if !look.fits(tag_at(top), want.as_ref()) {
                    return misused(pc);
                }
            }
            Instr::StoreOwn(index) => {
                let want = code
                    .component
                    .and_then(|c| t.component_slots_of(c))
                    .and_then(|slots| slots.get(index as usize))
                    .and_then(|slot| typed(slot.ty));
                if !look.fits(tag_at(top), want.as_ref()) {
                    return misused(pc);
                }
            }
            Instr::Return => {
                if !look.fits(tag_at(top), code.returns.as_ref()) {
                    return misused(pc);
                }
                continue;
            }
            Instr::Unwrap => match tag_at(top) {
                Some(Tag::Some(inner)) => push = Some((**inner).clone()),
                None => {}
                Some(Tag::Empty) => push = Some(Tag::Empty),
                Some(_) => return misused(pc),
            },
            Instr::JumpIfNone(target) => {
                let held = match tag_at(top) {
                    Some(Tag::Some(inner)) => Some((**inner).clone()),
                    None => None,
                    Some(Tag::Empty) => Some(Tag::Empty),
                    Some(_) => return misused(pc),
                };
                put(&look, &mut states, target as usize, state.clone(), pc)?;
                if let Some(tag) = held {
                    state.stack.push((top, tag));
                }
                put(&look, &mut states, next, state, pc)?;
                continue;
            }
            Instr::Item => match tag_at(top.saturating_sub(1)) {
                _ if tag_at(top).is_some_and(|tag| !tag.bare()) => return misused(pc),
                Some(Tag::List(inner)) => match (**inner).clone().some() {
                    Some(tag) => push = Some(tag),
                    None => return misused(pc),
                },
                None => {}
                Some(Tag::Empty) => push = Some(Tag::Empty),
                Some(_) => return misused(pc),
            },
            Instr::Call(number) if Builtin::from_number(number) == Some(Builtin::Length) => {
                if !matches!(tag_at(top), None | Some(Tag::List(_) | Tag::Empty)) {
                    return misused(pc);
                }
            }
            Instr::Call(number) if Builtin::from_number(number) == Some(Builtin::Append) => {
                let list_tag = tag_at(base);
                let elem_tag = tag_at(top);
                let list_elem = match list_tag {
                    None => None,
                    Some(Tag::List(inner)) => Some(&**inner),
                    Some(Tag::Empty) => Some(&Tag::Empty),
                    Some(_) => return misused(pc),
                };
                if elem_tag.is_some_and(|tag| !tag.holdable()) {
                    return misused(pc);
                }
                let joined = match look.join(list_elem, elem_tag) {
                    Ok(joined) => joined,
                    Err(()) => return misused(pc),
                };
                if let Some(tag) = joined {
                    match tag.list() {
                        Some(tag) if tag.depth() <= MAX_TAG_DEPTH => push = Some(tag),
                        _ => return misused(pc),
                    }
                }
            }
            Instr::Router(op) => {
                let want: &[Tag] = match op {
                    _ if !meter.take(pops) => return Err((pc, Problem::TooMuchWork)),
                    RouterOp::New if code.start => &[],
                    RouterOp::New => return misused(pc),
                    RouterOp::Path { .. } => &[],
                    RouterOp::Push | RouterOp::Replace | RouterOp::Go | RouterOp::Open => &[Tag::Router, Tag::Place],
                    RouterOp::Back | RouterOp::Empty | RouterOp::Top | RouterOp::Depth => &[Tag::Router],
                    RouterOp::EntryId | RouterOp::EntryRoute | RouterOp::EntryParam(_) | RouterOp::EntryPresented | RouterOp::Query(_) => &[Tag::Entry],
                };
                // A place's parameters are plain values: `want` is empty and
                // nothing popped may be the router's own.
                let given: Vec<Option<&Tag>> = (base..depth).map(tag_at).collect();
                let fits = if want.is_empty() {
                    plain
                } else {
                    given.len() == want.len() && given.iter().zip(want).all(|(g, w)| look.fits(*g, Some(w)))
                };
                if !fits {
                    return misused(pc);
                }
                push = match op {
                    RouterOp::New
                    | RouterOp::Push
                    | RouterOp::Back
                    | RouterOp::Empty
                    | RouterOp::Replace
                    | RouterOp::Go
                    | RouterOp::Open => Some(Tag::Router),
                    RouterOp::Path { .. } => Some(Tag::Place),
                    RouterOp::Top => Some(Tag::Some(Box::new(Tag::Entry))),
                    RouterOp::Depth | RouterOp::EntryId | RouterOp::EntryRoute | RouterOp::EntryParam(_) | RouterOp::EntryPresented | RouterOp::Query(_) => None,
                };
            }
            Instr::Jump(target) => {
                if !plain {
                    return misused(pc);
                }
                put(&look, &mut states, target as usize, state, pc)?;
                continue;
            }
            Instr::JumpIfFalse(target) => {
                if !plain {
                    return misused(pc);
                }
                put(&look, &mut states, target as usize, state.clone(), pc)?;
            }
            Instr::Map { item, len } | Instr::Filter { item, len } => {
                let list = match tag_at(top) {
                    None => None,
                    Some(tag @ (Tag::List(_) | Tag::Empty)) => Some(tag.clone()),
                    Some(_) => return misused(pc),
                };
                // The region runs with the list popped and its item in a
                // local; it lands after it with the list it builds in the
                // list's place, which over no items holds nothing.
                let end = next.saturating_add(len as usize);
                let filters = matches!(instr, Instr::Filter { .. });
                if let Some(region) = regions.get_mut(end) {
                    *region = Some((filters, list.clone()));
                }
                let mut after = state.clone();
                after.stack.push((base, Tag::Empty));
                put(&look, &mut states, end, after, pc)?;
                let item_tag = match list {
                    Some(Tag::List(inner)) => Some(*inner),
                    Some(Tag::Empty) => Some(Tag::Empty),
                    _ => None,
                };
                state.set_local(item, item_tag);
                put(&look, &mut states, next, state, pc)?;
                continue;
            }
            Instr::EndRegion => {
                let region = regions.get(next).cloned().flatten();
                let value = tag_at(top);
                let made = match region {
                    Some((true, list)) => {
                        if !plain {
                            return misused(pc);
                        }
                        list
                    }
                    _ => match value {
                        None => None,
                        Some(tag) => match tag.clone().list() {
                            Some(tag) if tag.depth() <= MAX_TAG_DEPTH => Some(tag),
                            _ => return misused(pc),
                        },
                    },
                };
                if let Some(tag) = made {
                    state.stack.push((base, tag));
                }
                put(&look, &mut states, next, state, pc)?;
                continue;
            }
            _ => {
                if !plain {
                    return misused(pc);
                }
            }
        }
        if let (Some(tag), true) = (push, pushes > 0) {
            state.stack.push((base, tag));
        }
        put(&look, &mut states, next, state, pc)?;
    }
    if !meter.take(look.work.take()) {
        return Err((instrs.len(), Problem::TooMuchWork));
    }
    Ok(())
}

/// The parameters of the action prop at `prop` of the component whose
/// code it is: none for a value prop or one out of range.
fn prop_takes<'t>(t: &'t Tables, code: &RouterCode, prop: u16) -> Option<&'t [FieldRow]> {
    let row = code.component.and_then(|c| t.props_of(c)).and_then(|props| props.get(prop as usize))?;
    match row.ty {
        PropType::Action(shape) => t.fields_of(shape),
        PropType::Value(_) => None,
    }
}

/// Whether `instr` calls an action prop with a parameter that takes the
/// router's own.
fn takes_own(look: &Look<'_>, code: &RouterCode, instr: Option<&Instr>) -> bool {
    let Some(&Instr::CallProp(prop)) = instr else {
        return false;
    };
    prop_takes(look.t, code, prop).is_some_and(|fields| fields.iter().any(|field| look.typed(field.ty).is_some()))
}

/// A path reaches `target` with `state`; a second path must agree on the
/// stack ([`Look::join`]). A local the paths left different is mixed. The
/// stack and the locals are each kept in order of position, so the two
/// states are joined in one pass over each ([`merged`]). Charged the size
/// of both states: the one already there may be met again by every path
/// into `target`.
fn put(look: &Look<'_>, states: &mut [Option<State>], target: usize, state: State, from: usize) -> Result<(), (usize, Problem)> {
    let Some(slot) = states.get_mut(target) else {
        return Ok(());
    };
    let Some(known) = slot.take() else {
        *slot = Some(state);
        return Ok(());
    };
    look.work.set(look.work.get().saturating_add(known.len()).saturating_add(state.len()));
    if known == state {
        *slot = Some(state);
        return Ok(());
    }
    let refused = Err((from, Problem::RouterMisused));
    let mut stack: Vec<(usize, Tag)> = Vec::new();
    for (at, a, b) in merged(&known.stack, &state.stack) {
        match look.join(a, b) {
            Ok(Some(tag)) => stack.push((at, tag)),
            Ok(None) => {}
            Err(()) => return refused,
        }
    }
    let mut locals: Vec<(u16, Tag)> = Vec::new();
    for (local, a, b) in merged(&known.locals, &state.locals) {
        match look.join(a, b) {
            Ok(Some(tag)) => locals.push((local, tag)),
            Ok(None) => {}
            Err(()) => locals.push((local, Tag::Mixed)),
        }
    }
    *slot = Some(State { stack, locals });
    Ok(())
}

/// Whether an action stores a handed router in the router's slot, which
/// can grow the stack: its body stores the slot and reads a parameter, a
/// derive or another slot of the router's type. Said of the body as written, as the
/// machine's model says it; the offset of the first such store.
///
/// The rule is about showing a page: an action that may grow the stack
/// needs a client (`HomeNeedsClient`). The commit's own write of the
/// router's next id, when it keeps an entry of a `push` no action stored,
/// is not such a store: the counter shows nothing, so the machine may move
/// it on any side.
pub(crate) fn stores_handed(t: &Tables, action: ActionId, instrs: &[Instr]) -> Option<usize> {
    let types = router_types(t)?;
    let slot = t.router?.slot;
    let params = t.params(action).unwrap_or_default();
    let handed = instrs.iter().any(|instr| match *instr {
        Instr::Param(index) => params.get(index as usize).is_some_and(|field| field.ty == types.router),
        Instr::Derive(derive) => t.derives.get(derive.index()).is_some_and(|row| row.ty == types.router),
        Instr::Slot(other) => other != slot && t.slots.get(other.index()).is_some_and(|row| row.ty == types.router),
        _ => false,
    });
    if !handed {
        return None;
    }
    instrs.iter().position(|instr| *instr == Instr::StoreSlot(slot))
}

/// The rows that hand the router's own from outside the code: no action an
/// entry, a task or a mutation's `then` starts, whose values come from a
/// host or an answer, takes one; no resource, fact, declaration's answer or
/// read's answer ([`Tables::read_answer`]: its source's or its own), whose
/// values a host gives, is of a type that holds one; no constant an
/// action fill hands first at a parameter that takes one holds a record
/// there that could be taken for the router's own ([`constant_fits`]); no
/// saved slot holds one. Here a type holds one wherever it holds an entry
/// or a router, a map's values too ([`kept_types`]): a host never holds
/// either, so no value a host gives, and nothing saved, has an entry or a
/// router in it. Charged one unit per row looked at, per type and field
/// marked, per parameter and per value of a constant walked.
pub(crate) fn check_router_handing(t: &Tables, meter: &mut Meter) -> LoadResult<()> {
    let Some(holds) = router_holds(t, meter)? else {
        return Ok(());
    };
    meter.charge(
        t.types
            .len()
            .saturating_add(t.fields.len())
            .saturating_add(t.variants.len())
            .saturating_add(t.variant_fields.len()),
        Table::Types,
        0,
    )?;
    let kept = kept_types(t, holds.types);
    let marked = |ty: TypeId| kept.get(ty.index()).copied().unwrap_or(false);
    // Tagged enums may not hold router/place/entry payloads.
    for (row, kind) in t.types.iter().enumerate() {
        if matches!(kind, TypeKind::TaggedEnum { .. }) {
            let ty = TypeId(u32::try_from(row).unwrap_or(u32::MAX));
            if holds.held(ty) || marked(ty) {
                return meter.fail(Table::Types, row, "variants", Problem::RouterMisused);
            }
        }
    }
    let holds = Some(&holds);
    let takes = |action: ActionId, from: usize, meter: &mut Meter, table: Table, row: usize| -> LoadResult<bool> {
        let params = t.params(action).unwrap_or_default();
        meter.charge(params.len().saturating_add(1), table, row)?;
        Ok(params.iter().skip(from).any(|field| marked(field.ty)))
    };
    for (row, entry) in t.entries.iter().enumerate() {
        if takes(entry.action, 0, meter, Table::Entries, row)? {
            return meter.fail(Table::Entries, row, "action", Problem::RouterMisused);
        }
        if let Some(action) = entry.else_ {
            if takes(action, 0, meter, Table::Entries, row)? {
                return meter.fail(Table::Entries, row, "else", Problem::RouterMisused);
            }
        }
    }
    for (row, task) in t.tasks.iter().enumerate() {
        if takes(task.action, 0, meter, Table::Tasks, row)? {
            return meter.fail(Table::Tasks, row, "action", Problem::RouterMisused);
        }
        if let Some(action) = task.else_ {
            if takes(action, 0, meter, Table::Tasks, row)? {
                return meter.fail(Table::Tasks, row, "else", Problem::RouterMisused);
            }
        }
    }
    for (row, mutation) in t.mutations.iter().enumerate() {
        if let Some(action) = mutation.then {
            if takes(action, 0, meter, Table::Mutations, row)? {
                return meter.fail(Table::Mutations, row, "then", Problem::RouterMisused);
            }
        }
        if let Some(action) = mutation.else_action {
            if takes(action, 0, meter, Table::Mutations, row)? {
                return meter.fail(Table::Mutations, row, "else", Problem::RouterMisused);
            }
        }
    }
    for (row, fill) in t.stack_props.iter().enumerate() {
        if let Fill::Action { action, leading } = fill.fill {
            let params = t.params(action).unwrap_or_default();
            meter.charge(params.len().saturating_add(1), Table::StackProps, row)?;
            let values = t.leading(leading).unwrap_or_default();
            let look = Look { t, holds, work: Cell::new(0) };
            let fits = params.iter().zip(values).all(|(field, value)| match look.typed(field.ty) {
                None => true,
                Some(want) => constant_fits(&look, value, &want, 0),
            });
            meter.charge(look.work.take(), Table::StackProps, row)?;
            if !fits || values.len() != leading.len as usize {
                return meter.fail(Table::StackProps, row, "leading", Problem::RouterMisused);
            }
        }
    }
    for (row, slot) in t.slots.iter().enumerate() {
        meter.charge(1, Table::Slots, row)?;
        if slot.saved && marked(slot.ty) {
            return meter.fail(Table::Slots, row, "saved", Problem::RouterMisused);
        }
    }
    for (row, resource) in t.resources.iter().enumerate() {
        meter.charge(1, Table::Resources, row)?;
        if marked(resource.ty) {
            return meter.fail(Table::Resources, row, "type", Problem::RouterMisused);
        }
    }
    for (row, fact) in t.facts.iter().enumerate() {
        meter.charge(1, Table::Facts, row)?;
        if marked(fact.ty) {
            return meter.fail(Table::Facts, row, "type", Problem::RouterMisused);
        }
    }
    for (row, ext) in t.externs.iter().enumerate() {
        meter.charge(1, Table::Externs, row)?;
        if ext.answer.is_some_and(&marked) {
            return meter.fail(Table::Externs, row, "answer", Problem::RouterMisused);
        }
    }
    // A read of a source with no answer type states its own, which a host
    // gives as the source's would be given.
    for row in 0..t.reads.len() {
        meter.charge(1, Table::Reads, row)?;
        if t.read_answer(ReadId(u32::try_from(row).unwrap_or(u32::MAX))).is_some_and(&marked) {
            return meter.fail(Table::Reads, row, "answer", Problem::RouterMisused);
        }
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
mod tests {
    //! What reading the rows a stack route is nested under costs.
    use super::check_parents;
    use crate::flow::Presentation;
    use crate::limits::{LOAD_WORK_PER_UNIT, MAX_PLAN_SIZE, MAX_PRESENTED, MAX_ROUTE_PARAMS};
    use crate::load::{Meter, Plan, Provides};
    use crate::tables::Tables;
    use crate::value::Measure;
    use crate::{Builder, RouterOp};

    /// A full chain: `MAX_PRESENTED` rows, each nested under the one before
    /// and each with `MAX_ROUTE_PARAMS` parameters, called `len` bytes long
    /// and all but their last byte the same, each filling its parent's
    /// parameter at the same position; and an action that opens the
    /// deepest row.
    fn full_chain(len: usize) -> Tables {
        let names: Vec<String> = (0..MAX_ROUTE_PARAMS).map(|i| format!("{}{i}", "p".repeat(len - 1))).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let fills: Vec<u8> = (0..MAX_ROUTE_PARAMS as u8).collect();
        let mut b = Builder::new("app", "chain", 1);
        let nav = b.router("nav");
        let page = b.component("Page");
        let mut above = b.stack_route("level0", "/", &names, page, Presentation::Push);
        for n in 1..MAX_PRESENTED {
            let row = b.stack_route(&format!("level{n}"), &format!("/level/{n}"), &names, page, Presentation::Push);
            b.stack_route_parent(row, above, &fills);
            above = row;
        }
        b.action("opens", &[], &[nav], move |e| {
            e.change_router(nav, RouterOp::Open, |e| {
                for i in 0..MAX_ROUTE_PARAMS {
                    e.text(&i.to_string());
                }
                e.path(above, MAX_ROUTE_PARAMS as u16);
            });
        });
        b.finish()
    }

    /// What `check_parents` charges for `t`.
    fn charge(t: &Tables) -> u64 {
        let mut meter = Meter::new(MAX_PLAN_SIZE);
        check_parents(t, &mut meter).unwrap();
        u64::from(MAX_PLAN_SIZE) * LOAD_WORK_PER_UNIT - meter.left()
    }

    /// A full chain whose parameters have the longest names a string may
    /// have, sharing all but their last byte, loads, and reading its parents
    /// costs exactly what it costs with one-byte names: one unit per row
    /// and one per position read, and no name is compared.
    #[test]
    fn the_parents_charge_does_not_depend_on_the_names_length() {
        let mut longest = 1;
        while Measure::text(longest + 1).admitted() {
            longest += 1;
        }
        let long = full_chain(longest);
        assert_eq!(long.strings.iter().map(String::len).max(), Some(longest));
        let short = full_chain(1);
        let rows = u64::from(MAX_PRESENTED);
        let positions = u64::from(MAX_PRESENTED - 1) * u64::from(MAX_ROUTE_PARAMS);
        assert_eq!(charge(&short), rows + positions);
        assert_eq!(charge(&long), charge(&short));
        Plan::load(long, &Provides::nothing()).unwrap();
    }
}
