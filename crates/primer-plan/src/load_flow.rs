//! The loader's checks of the flow's rows: components with their props, own
//! slots, own actions and bindings (their regions, inputs and engine events
//! are checked in `load_view.rs`); routes with their close actions and what
//! they give each prop; handlers and their arguments; entries with their side, `on`,
//! frequency, `within`, `else`, exits and goals, and the goals; the `on rest`
//! entries and the tasks that can start a record through them. Every
//! reference is in range, and
//! where a row owns a range of another table's rows, ownership is checked in
//! both directions. Each loop charges the loader's one work meter. The code
//! bodies these rows hold are checked with every other body, in `load.rs`.
//!
//! The header's kind decides what the flow may hold (`check_kind`): a server
//! program is entries that answer sends, their actions and mutations, and
//! nothing that presents, holds a task, exits or reads.

use crate::flow::{Does, EntrySurface, Fill, Frequency, On, PropType};
use crate::ids::{ActionId, DataId, RowId, Rows, TypeId};
use crate::limits::{MAX_ARGUMENTS, MAX_GOAL_WITHIN_MS, PlanLimits};
use crate::load::{Malformed, Meter, Problem, Table, inside, malformed, sort_work};
use crate::load_view::check_view;
use crate::tables::{ActionRow, Home, Place, PlanKind, Tables, TypeKind};

/// What the header's kind allows. A server program holds no component,
/// route, handler, task, exit, goal, read or refresh, and none of their
/// rows; no slot saved as the person goes, since only a client saves one;
/// no action that needs a client; and only entries that answer a
/// send, each started on the server `on api`, every time, with no `if`,
/// `within` or `else`. An Experience plan holds no entry that answers a
/// send. Charged one unit per table looked at and per row.
fn check_kind(t: &Tables, meter: &mut Meter) -> Result<(), Malformed> {
    if t.header.kind == PlanKind::Experience {
        for (row, entry) in t.entries.iter().enumerate() {
            meter.charge(1, Table::Entries, row)?;
            if entry.answers.is_some() {
                return Err(malformed(Table::Entries, row, "answers", Problem::ServerOnly));
            }
        }
        return Ok(());
    }
    let held = [
        (Table::Components, t.components.len()),
        (Table::Props, t.props.len()),
        (Table::ComponentSlots, t.component_slots.len()),
        (Table::ComponentActions, t.component_actions.len()),
        (Table::Bindings, t.bindings.len()),
        (Table::Regions, t.regions.len()),
        (Table::Arms, t.arms.len()),
        (Table::ObjectArms, t.object_arms.len()),
        (Table::Elements, t.elements.len()),
        (Table::ElementObjects, t.element_objects.len()),
        (Table::Constants, t.constants.len()),
        (Table::BindingTargets, t.binding_targets.len()),
        (Table::SiteConstants, t.site_constants.len()),
        (Table::SiteTargets, t.site_targets.len()),
        (Table::ExitAnimations, t.exit_animations.len()),
        (Table::ExitObjects, t.exit_objects.len()),
        (Table::ExitConstants, t.exit_constants.len()),
        (Table::ExitTargets, t.exit_targets.len()),
        (Table::Faces, t.faces.len()),
        (Table::FaceSlots, t.face_slots.len()),
        (Table::Follows, t.follows.len()),
        (Table::FollowParts, t.follow_parts.len()),
        (Table::FollowConstants, t.follow_constants.len()),
        (Table::FollowTargets, t.follow_targets.len()),
        (Table::Motions, t.motions.len()),
        (Table::MotionParts, t.motion_parts.len()),
        (Table::MotionConstants, t.motion_constants.len()),
        (Table::MotionTargets, t.motion_targets.len()),
        (Table::MotionInputs, t.motion_inputs.len()),
        (Table::MotionTriggers, t.motion_triggers.len()),
        (Table::ArmProps, t.arm_props.len()),
        (Table::Handed, t.handed.len()),
        (Table::Inputs, t.inputs.len()),
        (Table::EngineEvents, t.engine_events.len()),
        (Table::EventArguments, t.event_arguments.len()),
        (Table::Routes, t.routes.len()),
        (Table::RouteProps, t.route_props.len()),
        (Table::Router, usize::from(t.router.is_some())),
        (Table::StackRoutes, t.stack_routes.len()),
        (Table::PathParams, t.path_params.len()),
        (Table::Detents, t.detents.len()),
        (Table::StackProps, t.stack_props.len()),
        (Table::SwipeControls, t.swipe_controls.len()),
        (Table::SwipeSides, t.swipe_sides.len()),
        (Table::Islands, t.islands.len()),
        (Table::Handlers, t.handlers.len()),
        (Table::Arguments, t.arguments.len()),
        (Table::Exits, t.exits.len()),
        (Table::EntryWaitReads, t.entry_wait_reads.len()),
        (Table::Goal, usize::from(t.goal.is_some())),
        (Table::Tasks, t.tasks.len()),
        (Table::Reads, t.reads.len()),
        (Table::Refreshes, t.refreshes.len()),
        (Table::Prepared, t.prepared.len()),
    ];
    meter.charge(held.len(), Table::Header, 0)?;
    if let Some((table, _)) = held.iter().find(|(_, len)| *len > 0) {
        return Err(malformed(*table, 0, "kind", Problem::NotOnServer));
    }
    for (row, slot) in t.slots.iter().enumerate() {
        meter.charge(1, Table::Slots, row)?;
        if slot.saved {
            return Err(malformed(Table::Slots, row, "saved", Problem::NotOnServer));
        }
    }
    for (row, action) in t.actions.iter().enumerate() {
        meter.charge(1, Table::Actions, row)?;
        if action.home == Home::Client {
            return Err(malformed(Table::Actions, row, "home", Problem::NotOnServer));
        }
    }
    for (row, entry) in t.entries.iter().enumerate() {
        meter.charge(1, Table::Entries, row)?;
        let fields = [
            ("answers", entry.answers.is_none()),
            ("starts", entry.starts != Place::Server),
            ("entry_surface", entry.entry_surface != EntrySurface::Server),
            ("on", entry.on != On::Api),
            ("if", entry.if_.is_some()),
            ("frequency", entry.frequency != Frequency::Always),
            ("exits", entry.exits.len > 0),
            ("wait_reads", entry.wait_reads.len > 0),
            ("within", entry.within.is_some()),
            ("else", entry.else_.is_some()),
        ];
        if let Some((field, _)) = fields.iter().find(|(_, wrong)| *wrong) {
            return Err(malformed(Table::Entries, row, field, Problem::NotOnServer));
        }
    }
    Ok(())
}

/// No two entries answer one send: the host finds an entry by the name of
/// the send it answers, so a second one would never be reached. The later
/// of the two is named. Compared by text, sorted, each comparison charged
/// the longest name's length.
fn check_answered_once(t: &Tables, meter: &mut Meter) -> Result<(), Malformed> {
    let mut answered: Vec<(&str, usize)> = Vec::new();
    for (row, entry) in t.entries.iter().enumerate() {
        meter.charge(1, Table::Entries, row)?;
        if let Some(name) = entry.answers.and_then(|answers| t.string(answers.send)) {
            answered.push((name, row));
        }
    }
    let longest = answered.iter().map(|(name, _)| name.len()).max().unwrap_or(0);
    meter.charge(sort_work(answered.len()).saturating_mul(longest.saturating_add(1)), Table::Entries, 0)?;
    answered.sort_unstable();
    for pair in answered.windows(2) {
        if let [(first, _), (second, row)] = pair
            && first == second
        {
            return Err(malformed(Table::Entries, *row, "answers", Problem::AnsweredTwice));
        }
    }
    Ok(())
}

/// An `on rest` entry: a root task's `when` came true with no record. It
/// has no `if`, `within`, `else`, exits or goals, and its action takes no
/// parameters and needs no client: what starts it is a task that starts
/// through it, which its side judges with no record. The shared row starts
/// every time; a task's own row, once ever, and names a task in range. The
/// action's parameters were checked to be a shape with the actions' loop.
fn check_rest(t: &Tables, row: usize, entry: &crate::flow::EntryRow, task: Option<crate::ids::TaskId>) -> Result<(), Malformed> {
    let frequency = match task {
        None => Frequency::Always,
        Some(_) => Frequency::Once,
    };
    if task.is_some_and(|task| task.index() >= t.tasks.len()) {
        return Err(malformed(Table::Entries, row, "on", Problem::OutOfRange));
    }
    let fields = [
        ("if", entry.if_.is_some()),
        ("frequency", entry.frequency != frequency),
        ("exits", entry.exits.len > 0),
        ("within", entry.within.is_some()),
        ("else", entry.else_.is_some()),
        ("action", t.actions.get(entry.action.index()).is_some_and(ActionRow::needs_client)),
    ];
    if let Some((field, _)) = fields.iter().find(|(_, wrong)| *wrong) {
        return Err(malformed(Table::Entries, row, field, Problem::NotAtRest));
    }
    if t.params(entry.action).is_none_or(|params| !params.is_empty()) {
        return Err(malformed(Table::Entries, row, "action", Problem::WrongCount));
    }
    Ok(())
}

/// The `on rest` entries and the tasks that start through them: at most
/// one shared row for each side and one row for each task, the later of
/// two named; a task that can start a record names an `on rest` entry, its
/// own when that entry names a task, and a task marked her phone's only a
/// client's, since the server is never told what it reads; and a task's
/// own row is the one its task starts through. Charged one unit per entry
/// and per task.
fn check_starting_tasks(t: &Tables, meter: &mut Meter) -> Result<(), Malformed> {
    let mut shared: [bool; 2] = [false; 2];
    let mut own = vec![false; t.tasks.len()]; // unmetered: one mark for each task, charged below
    let side = |place: Place| usize::from(place == Place::Server);
    for (row, entry) in t.entries.iter().enumerate() {
        meter.charge(1, Table::Entries, row)?;
        let seen = match entry.on {
            On::Rest(None) => shared.get_mut(side(entry.starts)),
            On::Rest(Some(task)) => own.get_mut(task.index()),
            _ => continue,
        };
        let seen = seen.ok_or_else(|| malformed(Table::Entries, row, "on", Problem::OutOfRange))?;
        if *seen {
            return Err(malformed(Table::Entries, row, "on", Problem::RestTwice));
        }
        *seen = true;
        if let On::Rest(Some(task)) = entry.on
            && t.tasks.get(task.index()).and_then(|k| k.starts).is_none_or(|starts| starts.index() != row)
        {
            return Err(malformed(Table::Entries, row, "on", Problem::NotItsRest));
        }
    }
    for (row, task) in t.tasks.iter().enumerate() {
        meter.charge(1, Table::Tasks, row)?;
        let Some(starts) = task.starts else {
            continue;
        };
        let Some(entry) = t.entries.get(starts.index()) else {
            return Err(malformed(Table::Tasks, row, "starts", Problem::OutOfRange));
        };
        match entry.on {
            On::Rest(None) => {}
            On::Rest(Some(named)) if named.index() == row => {}
            On::Rest(Some(_)) => return Err(malformed(Table::Tasks, row, "starts", Problem::NotItsRest)),
            _ => return Err(malformed(Table::Tasks, row, "starts", Problem::NoRest)),
        }
        if task.phone && entry.starts == Place::Server {
            return Err(malformed(Table::Tasks, row, "starts", Problem::PhoneOnServer));
        }
    }
    Ok(())
}

pub(crate) fn check_flow(t: &Tables, meter: &mut Meter, limits: PlanLimits) -> Result<(), Malformed> {
    let need = |ok: bool, table: Table, row: usize, field: &'static str| {
        if ok {
            Ok(())
        } else {
            Err(malformed(table, row, field, Problem::OutOfRange))
        }
    };
    let strings = t.strings.len();
    check_kind(t, meter)?;

    for (row, component) in t.components.iter().enumerate() {
        meter.charge(1, Table::Components, row)?;
        need(component.name.index() < strings, Table::Components, row, "name")?;
        need(component.root.0 < component.objects, Table::Components, row, "root")?;
        // Each range is inside its table, inside its bound, and every row in
        // it names this component; each table's own loop checks the other
        // direction.
        let ranges = [
            ("props", component.props.start, component.props.len, t.props.len(), limits.max_props),
            ("slots", component.slots.start, component.slots.len, t.component_slots.len(), limits.max_component_slots),
            ("actions", component.actions.start, component.actions.len, t.component_actions.len(), limits.max_component_actions),
            ("bindings", component.bindings.start, component.bindings.len, t.bindings.len(), limits.max_bindings),
            ("regions", component.regions.start, component.regions.len, t.regions.len(), limits.max_regions),
            ("inputs", component.inputs.start, component.inputs.len, t.inputs.len(), limits.max_inputs),
            (
                "engine_events",
                component.engine_events.start,
                component.engine_events.len,
                t.engine_events.len(),
                limits.max_engine_events,
            ),
        ];
        for (field, start, len, count, bound) in ranges {
            need((start as usize).saturating_add(len as usize) <= count, Table::Components, row, field)?;
            if len > bound {
                return Err(malformed(Table::Components, row, field, Problem::TooLarge));
            }
            meter.charge(len as usize, Table::Components, row)?;
        }
        let owned = component.props.iter().all(|p| t.props.get(p.index()).is_some_and(|r| r.component.index() == row))
            && component
                .slots
                .iter()
                .all(|v| t.component_slots.get(v.index()).is_some_and(|r| r.component.index() == row))
            && component
                .actions
                .iter()
                .all(|a| t.component_actions.get(a.index()).is_some_and(|r| r.component.index() == row))
            && component
                .bindings
                .iter()
                .all(|b| t.bindings.get(b.index()).is_some_and(|r| r.component.index() == row))
            && component
                .regions
                .iter()
                .all(|r| t.regions.get(r.index()).is_some_and(|r| r.component.index() == row))
            && component.inputs.iter().all(|i| t.inputs.get(i.index()).is_some_and(|r| r.component.index() == row))
            && component
                .engine_events
                .iter()
                .all(|e| t.engine_events.get(e.index()).is_some_and(|r| r.component.index() == row));
        if !owned {
            return Err(malformed(Table::Components, row, "rows", Problem::NotOwned));
        }
    }
    let component_of = |table: Table, row: usize, component: crate::ids::ComponentId| {
        t.components
            .get(component.index())
            .ok_or_else(|| malformed(table, row, "component", Problem::OutOfRange))
    };
    for (row, prop) in t.props.iter().enumerate() {
        meter.charge(1, Table::Props, row)?;
        let component = component_of(Table::Props, row, prop.component)?;
        need(prop.name.index() < strings, Table::Props, row, "name")?;
        if !inside(row, component.props.start, component.props.len) {
            return Err(malformed(Table::Props, row, "component", Problem::NotOwned));
        }
        match prop.ty {
            PropType::Value(ty) => need(ty.index() < t.types.len(), Table::Props, row, "type")?,
            PropType::Action(shape) => {
                need(shape.index() < t.types.len(), Table::Props, row, "type")?;
                if !matches!(t.type_kind(shape), Some(TypeKind::Shape { .. })) {
                    return Err(malformed(Table::Props, row, "type", Problem::WrongKind));
                }
            }
        }
    }
    for (row, slot) in t.component_slots.iter().enumerate() {
        meter.charge(1, Table::ComponentSlots, row)?;
        let component = component_of(Table::ComponentSlots, row, slot.component)?;
        need(slot.name.index() < strings, Table::ComponentSlots, row, "name")?;
        need(slot.ty.index() < t.types.len(), Table::ComponentSlots, row, "type")?;
        if !inside(row, component.slots.start, component.slots.len) {
            return Err(malformed(Table::ComponentSlots, row, "component", Problem::NotOwned));
        }
    }
    for (row, action) in t.component_actions.iter().enumerate() {
        meter.charge(1, Table::ComponentActions, row)?;
        let component = component_of(Table::ComponentActions, row, action.component)?;
        need(action.name.index() < strings, Table::ComponentActions, row, "name")?;
        need(action.params.index() < t.types.len(), Table::ComponentActions, row, "params")?;
        if !matches!(t.type_kind(action.params), Some(TypeKind::Shape { .. })) {
            return Err(malformed(Table::ComponentActions, row, "params", Problem::WrongKind));
        }
        if !inside(row, component.actions.start, component.actions.len) {
            return Err(malformed(Table::ComponentActions, row, "component", Problem::NotOwned));
        }
    }
    for (row, binding) in t.bindings.iter().enumerate() {
        meter.charge(1, Table::Bindings, row)?;
        let component = component_of(Table::Bindings, row, binding.component)?;
        need(binding.object.0 < component.objects, Table::Bindings, row, "object")?;
        need(binding.key.index() < strings, Table::Bindings, row, "key")?;
        if !inside(row, component.bindings.start, component.bindings.len) {
            return Err(malformed(Table::Bindings, row, "component", Problem::NotOwned));
        }
    }
    for (row, route) in t.routes.iter().enumerate() {
        meter.charge(1, Table::Routes, row)?;
        need(route.name.index() < strings, Table::Routes, row, "name")?;
        need(route.component.index() < t.components.len(), Table::Routes, row, "component")?;
        // One row per prop of its component, each naming this route.
        need(route.props.within(t.route_props.len()), Table::Routes, row, "props")?;
        let props = t.components.get(route.component.index()).map_or(0, |c| c.props.len);
        if route.props.len != props {
            return Err(malformed(Table::Routes, row, "props", Problem::WrongCount));
        }
        meter.charge(route.props.len as usize, Table::Routes, row)?;
        if !route.props.iter().all(|p| t.route_props.get(p.index()).is_some_and(|r| r.route.index() == row)) {
            return Err(malformed(Table::Routes, row, "props", Problem::NotOwned));
        }
        if let Some(close) = route.close {
            need(close.index() < t.actions.len(), Table::Routes, row, "close")?;
            // A `closed` carries nothing to hand it. The parameters were
            // checked to be a shape with the actions' loop.
            if t.params(close).is_none_or(|params| !params.is_empty()) {
                return Err(malformed(Table::Routes, row, "close", Problem::WrongCount));
            }
        }
    }
    for (row, fill) in t.route_props.iter().enumerate() {
        meter.charge(1, Table::RouteProps, row)?;
        let Some(route) = t.routes.get(fill.route.index()) else {
            return Err(malformed(Table::RouteProps, row, "route", Problem::OutOfRange));
        };
        if !inside(row, route.props.start, route.props.len) {
            return Err(malformed(Table::RouteProps, row, "route", Problem::NotOwned));
        }
        // The prop it fills: the one at the same position of the route's
        // component. The routes' loop checked the counts match.
        let position = row.saturating_sub(route.props.start as usize);
        let Some(prop) = t.props_of(route.component).and_then(|props| props.get(position)) else {
            return Err(malformed(Table::RouteProps, row, "route", Problem::OutOfRange));
        };
        check_fill(t, fill.fill, prop.ty, Table::RouteProps, row, meter)?;
    }
    for (row, handler) in t.handlers.iter().enumerate() {
        meter.charge(1, Table::Handlers, row)?;
        let Some(component) = t.components.get(handler.component.index()) else {
            return Err(malformed(Table::Handlers, row, "component", Problem::OutOfRange));
        };
        need(handler.object.0 < component.objects, Table::Handlers, row, "object")?;
        need(handler.event.index() < strings, Table::Handlers, row, "event")?;
        need(handler.values.index() < t.types.len(), Table::Handlers, row, "values")?;
        if !matches!(t.type_kind(handler.values), Some(TypeKind::Shape { .. })) {
            return Err(malformed(Table::Handlers, row, "values", Problem::WrongKind));
        }
        check_does(t, handler.component, handler.does, Table::Handlers, row)?;
        need(handler.arguments.within(t.arguments.len()), Table::Handlers, row, "arguments")?;
        if handler.arguments.len > MAX_ARGUMENTS {
            return Err(malformed(Table::Handlers, row, "arguments", Problem::TooLarge));
        }
        for argument in handler.arguments.iter() {
            meter.charge(1, Table::Handlers, row)?;
            let owned = t.arguments.get(argument.index()).is_some_and(|a| a.handler.index() == row);
            if !owned {
                return Err(malformed(Table::Handlers, row, "arguments", Problem::NotOwned));
            }
        }
        // What it does takes a shape, checked with the props' and the
        // component actions' loops.
        let params = t.handler_params(crate::ids::HandlerId(u32::try_from(row).unwrap_or(u32::MAX))).map_or(0, <[_]>::len);
        if handler.arguments.len as usize != params {
            return Err(malformed(Table::Handlers, row, "arguments", Problem::WrongCount));
        }
    }
    for (row, argument) in t.arguments.iter().enumerate() {
        meter.charge(1, Table::Arguments, row)?;
        need(argument.handler.index() < t.handlers.len(), Table::Arguments, row, "handler")?;
        let owned = t
            .handlers
            .get(argument.handler.index())
            .is_some_and(|handler| inside(row, handler.arguments.start, handler.arguments.len));
        if !owned {
            return Err(malformed(Table::Arguments, row, "handler", Problem::NotOwned));
        }
    }
    for (row, entry) in t.entries.iter().enumerate() {
        meter.charge(1, Table::Entries, row)?;
        need(entry.action.index() < t.actions.len(), Table::Entries, row, "action")?;
        need(entry.exits.within(t.exits.len()), Table::Entries, row, "exits")?;
        need(entry.wait_reads.within(t.entry_wait_reads.len()), Table::Entries, row, "wait_reads")?;
        if entry.within.is_some_and(|ms| ms < 0) {
            return Err(malformed(Table::Entries, row, "within", Problem::OutOfRange));
        }
        if let Some(else_) = entry.else_ {
            need(else_.index() < t.actions.len(), Table::Entries, row, "else")?;
            // An `else` runs when a deadline comes, with nothing to hand it.
            // The parameters were checked to be a shape with the actions'
            // loop.
            if t.params(else_).is_none_or(|params| !params.is_empty()) {
                return Err(malformed(Table::Entries, row, "else", Problem::WrongCount));
            }
        }
        for exit in entry.exits.iter() {
            meter.charge(1, Table::Entries, row)?;
            let owned = t.exits.get(exit.index()).is_some_and(|x| x.entry.index() == row);
            if !owned {
                return Err(malformed(Table::Entries, row, "exits", Problem::NotOwned));
            }
        }
        let mut prev_wait_read: Option<crate::ids::ReadId> = None;
        for wait_row in entry.wait_reads.iter() {
            meter.charge(1, Table::Entries, row)?;
            let Some(wr) = t.entry_wait_reads.get(wait_row.index()) else {
                return Err(malformed(Table::Entries, row, "wait_reads", Problem::OutOfRange));
            };
            if wr.entry.index() != row {
                return Err(malformed(Table::Entries, row, "wait_reads", Problem::NotOwned));
            }
            if prev_wait_read.is_some_and(|prev| wr.read <= prev) {
                return Err(malformed(Table::Entries, row, "wait_reads", Problem::OutOfOrder));
            }
            prev_wait_read = Some(wr.read);
        }
        match entry.on {
            On::Event(name) => need(name.index() < strings, Table::Entries, row, "on")?,
            On::Becomes(fact) | On::BecomesNot(fact) => {
                let Some(fact) = t.facts.get(fact.index()) else {
                    return Err(malformed(Table::Entries, row, "on", Problem::OutOfRange));
                };
                if !matches!(t.type_kind(fact.ty), Some(TypeKind::Boolean)) {
                    return Err(malformed(Table::Entries, row, "on", Problem::WrongKind));
                }
                // A fact carries nothing to hand `do`. The parameters were
                // checked to be a shape with the actions' loop.
                if t.params(entry.action).is_none_or(|params| !params.is_empty()) {
                    return Err(malformed(Table::Entries, row, "on", Problem::WrongCount));
                }
            }
            On::Api => {}
            On::Rest(task) => check_rest(t, row, entry, task)?,
        }
        // The send it answers is named by its string; what it answers with
        // is a type, as an extern's answer is: a shape for a send, any type
        // for a source.
        if let Some(answers) = entry.answers {
            need(answers.send.index() < strings, Table::Entries, row, "answers")?;
            if let Some(answer) = answers.answer {
                need(answer.index() < t.types.len(), Table::Entries, row, "answer")?;
            }
        }
        if let Frequency::Every(ms) = entry.frequency {
            if ms < 0 {
                return Err(malformed(Table::Entries, row, "frequency", Problem::OutOfRange));
            }
        }
        match (entry.starts, entry.entry_surface) {
            (Place::Server, EntrySurface::Server) | (Place::Client, EntrySurface::Client) => {}
            (Place::Client, EntrySurface::Web) => {
                if !matches!(entry.on, On::Event(_)) {
                    return Err(malformed(Table::Entries, row, "entry_surface", Problem::SurfaceMismatch));
                }
            }
            _ => return Err(malformed(Table::Entries, row, "entry_surface", Problem::SurfaceMismatch)),
        }
        // Run or owe drops, on the server, an action that needs a client and
        // has no deadline: only a client may start such an entry, once
        // `begin` has found the person here and nothing else showing.
        let needs_client = t.actions.get(entry.action.index()).is_some_and(ActionRow::needs_client);
        if entry.starts == Place::Server && needs_client && entry.within.is_none() {
            return Err(malformed(Table::Entries, row, "within", Problem::NoDeadline));
        }
    }
    check_answered_once(t, meter)?;
    check_starting_tasks(t, meter)?;
    if let Some(goal) = t.goal {
        meter.charge(1, Table::Goal, 0)?;
        need(goal.event.index() < strings, Table::Goal, 0, "event")?;
        if let Some(event) = t.string(goal.event) {
            if event.is_empty() {
                return Err(malformed(Table::Goal, 0, "event", Problem::EmptyEvent));
            }
            if event == "$experience_started" || event == "$experiment_exposure" || event.starts_with("$journey_leg_") {
                return Err(malformed(Table::Goal, 0, "event", Problem::ReservedEvent));
            }
        }
        if goal.within_ms <= 0 || goal.within_ms > MAX_GOAL_WITHIN_MS || goal.within_ms.checked_rem(60_000) != Some(0) {
            return Err(malformed(Table::Goal, 0, "within_ms", Problem::OutOfRange));
        }
    }
    for (row, exit) in t.exits.iter().enumerate() {
        meter.charge(1, Table::Exits, row)?;
        need(exit.entry.index() < t.entries.len(), Table::Exits, row, "entry")?;
        let owned = t
            .entries
            .get(exit.entry.index())
            .is_some_and(|entry| inside(row, entry.exits.start, entry.exits.len));
        if !owned {
            return Err(malformed(Table::Exits, row, "entry", Problem::NotOwned));
        }
    }
    for (row, wr) in t.entry_wait_reads.iter().enumerate() {
        meter.charge(1, Table::EntryWaitReads, row)?;
        need(wr.entry.index() < t.entries.len(), Table::EntryWaitReads, row, "entry")?;
        let owned = t
            .entries
            .get(wr.entry.index())
            .is_some_and(|entry| inside(row, entry.wait_reads.start, entry.wait_reads.len));
        if !owned {
            return Err(malformed(Table::EntryWaitReads, row, "entry", Problem::NotOwned));
        }
        let Some(read_row) = t.reads.get(wr.read.index()) else {
            return Err(malformed(Table::EntryWaitReads, row, "read", Problem::OutOfRange));
        };
        let Some(ext) = t.externs.get(read_row.source.index()) else {
            return Err(malformed(Table::EntryWaitReads, row, "read", Problem::OutOfRange));
        };
        if ext.place != Place::Client {
            return Err(malformed(Table::EntryWaitReads, row, "read", Problem::WrongKind));
        }
    }
    check_view(t, meter, limits)?;
    // One writer per property (a binding, or an input: a property and an
    // input of one object share their names' space), one input row per
    // input, one handler per event of an object, and one engine event row
    // per event of an object.
    let bindings = t.bindings.iter().enumerate().map(|(row, b)| (b.component.0, b.object.0, b.key, Table::Bindings, row));
    let inputs = t.inputs.iter().enumerate().map(|(row, i)| (i.component.0, i.object.0, i.input, Table::Inputs, row));
    let writers: Vec<_> = {
        meter.charge(t.bindings.len().saturating_add(t.inputs.len()), Table::Bindings, 0)?;
        bindings.chain(inputs).collect()
    };
    one_per_target(t, writers.into_iter(), meter)?;
    let handlers = t.handlers.iter().enumerate().map(|(row, h)| (h.component.0, h.object.0, h.event, Table::Handlers, row));
    one_per_target(t, handlers, meter)?;
    let events = t
        .engine_events
        .iter()
        .enumerate()
        .map(|(row, e)| (e.component.0, e.object.0, e.event, Table::EngineEvents, row));
    one_per_target(t, events, meter)?;
    Ok(())
}

/// What a component does, for a row of `table` that names it: one of its
/// own actions, or one of its action props. A handler's, an engine event's
/// and an arm's action fill's.
pub(crate) fn check_does(
    t: &Tables,
    component: crate::ids::ComponentId,
    does: Does,
    table: Table,
    row: usize,
) -> Result<(), Malformed> {
    let Some(row_of) = t.components.get(component.index()) else {
        return Err(malformed(table, row, "does", Problem::OutOfRange));
    };
    match does {
        Does::Action(position) if u32::from(position) < row_of.actions.len => Ok(()),
        Does::Action(_) => Err(malformed(table, row, "does", Problem::OutOfRange)),
        Does::Prop(position) => match t.props_of(component).and_then(|p| p.get(position as usize)) {
            Some(prop) if matches!(prop.ty, PropType::Action(_)) => Ok(()),
            Some(_) => Err(malformed(table, row, "does", Problem::WrongKind)),
            None => Err(malformed(table, row, "does", Problem::OutOfRange)),
        },
    }
}

/// What a route gives a prop of type `ty`: a value for a value prop, and
/// for an action prop a root action taking the constants, then the prop's
/// arguments, each of its parameter's type.
pub(crate) fn check_fill(
    t: &Tables,
    fill: Fill,
    ty: PropType,
    table: Table,
    row: usize,
    meter: &mut Meter,
) -> Result<(), Malformed> {
    match (fill, ty) {
        (Fill::Value(_), PropType::Value(_)) => Ok(()),
        (Fill::Action { action, leading }, PropType::Action(shape)) => {
            check_action_fill(t, action, leading, shape, table, row, meter)
        }
        _ => Err(malformed(table, row, "fill", Problem::WrongKind)),
    }
}

fn check_action_fill(
    t: &Tables,
    action: ActionId,
    leading: Rows<DataId>,
    shape: TypeId,
    table: Table,
    row: usize,
    meter: &mut Meter,
) -> Result<(), Malformed> {
    if action.index() >= t.actions.len() {
        return Err(malformed(table, row, "action", Problem::OutOfRange));
    }
    if !leading.within(t.data.len()) {
        return Err(malformed(table, row, "leading", Problem::OutOfRange));
    }
    let (Some(params), Some(given), Some(values)) = (t.params(action), t.fields_of(shape), t.leading(leading)) else {
        return Err(malformed(table, row, "action", Problem::OutOfRange));
    };
    if params.len() != values.len().saturating_add(given.len()) {
        return Err(malformed(table, row, "action", Problem::WrongCount));
    }
    for (value, param) in values.iter().zip(params) {
        // Every constant was measured with the plan's size.
        let size = value.size().unwrap_or(u32::MAX);
        meter.charge((size as usize).saturating_add(1), table, row)?;
        if !t.fits(value, param.ty) {
            return Err(malformed(table, row, "leading", Problem::WrongKind));
        }
    }
    meter.charge(given.len(), table, row)?;
    let rest = params.get(values.len()..).unwrap_or(&[]);
    for (param, field) in rest.iter().zip(given) {
        if !t.same_values(param.ty, field.ty, meter, table, row)? {
            return Err(malformed(table, row, "action", Problem::WrongKind));
        }
    }
    Ok(())
}

/// No two rows share a target: the same component, the same object and the
/// same text (compared as text, since two string rows may hold the same).
/// Each row comes with its table and row number; the rows are sorted by
/// component and object, then by the order they were given, then each row's
/// text is compared with every earlier row's of its group, each comparison
/// charged for the bytes it walks. A row whose target an earlier row has is
/// refused (`SameTarget`), the first one found. The references are in range
/// (the row loops checked them).
fn one_per_target(
    t: &Tables,
    rows: impl ExactSizeIterator<Item = (u32, u32, crate::ids::StrId, Table, usize)>,
    meter: &mut Meter,
) -> Result<(), Malformed> {
    let count = rows.len();
    meter.charge(sort_work(count).saturating_add(count), Table::Components, 0)?;
    let mut sorted: Vec<(u32, u32, &str, usize, Table, usize)> = rows
        .enumerate()
        .map(|(order, (component, object, text, table, row))| {
            (component, object, t.string(text).unwrap_or_default(), order, table, row)
        })
        .collect();
    sorted.sort_unstable_by_key(|&(component, object, _, order, _, _)| (component, object, order));
    let mut start = 0;
    for (at, &(component, object, text, _, table, row)) in sorted.iter().enumerate() {
        let Some(&(c, o, ..)) = sorted.get(start) else {
            break;
        };
        if (c, o) != (component, object) {
            start = at;
            continue;
        }
        for &(_, _, earlier, ..) in sorted.get(start..at).unwrap_or_default() {
            meter.charge(text.len().min(earlier.len()).saturating_add(1), table, row)?;
            if earlier == text {
                let field = match table {
                    Table::Inputs => "input",
                    Table::Bindings => "key",
                    _ => "event",
                };
                return Err(malformed(table, row, field, Problem::SameTarget));
            }
        }
    }
    Ok(())
}
