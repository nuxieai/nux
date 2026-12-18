//! Wheel (scroll delta) and hover (pointer over without press) delivery
//! into a presented page (Goal 2 Ask A9).
//!
//! - [`crate::Delivery::scene_wheel`] routes a scroll delta `(delta_x, delta_y)`
//!   to the nearest enclosing live `ScrollConstraint` on the target element (or
//!   the constraint itself), respects its axis direction, tracks the live scroll
//!   offset, queues `Write::SetId` writes onto the page's next round (translated
//!   through `IdRemap`), and dispatches any `"wheel"` handler if declared.
//! - [`crate::Delivery::scene_hover`] routes pointer-over without press (and
//!   pointer exit via `None`) into a presented page, tracks the live hovered
//!   target per page ([`crate::Session::hovered`]), and dispatches any
//!   `"hoverleave"` / `"pointerleave"` / `"hoverenter"` / `"pointerenter"` /
//!   `"hover"` handlers if declared.

use nux_machine::{CommandValue, ComponentView, EventKind, Heard, Instance, InstanceView, Moment, Step, Write};
use primer_plan::{ComponentId, ElementAt, ElementId, EngineValue, HandlerId, Plan, RowId};
use nux_scene_driver::{PressTarget, SceneTarget, Segment, Stacked, row_instance};

use crate::adopt::{engine_path_in, nested_component_in};
use crate::session::{Presentation, Session, Status, on_stack};

/// Engine type & property keys matching `nux-runtime`'s `ScrollConstraintBase`
/// and `DraggableConstraintBase`.
pub(crate) const SCROLL_CONSTRAINT_TYPE_KEY: u16 = 521;
pub(crate) const DRAGGABLE_DIRECTION_PROPERTY_KEY: u16 = 722;
pub(crate) const SCROLL_OFFSET_X_PROPERTY_KEY: u16 = 759;
pub(crate) const SCROLL_OFFSET_Y_PROPERTY_KEY: u16 = 760;

pub(crate) const DIRECTION_HORIZONTAL: u32 = 0;
pub(crate) const DIRECTION_VERTICAL: u32 = 1;
pub(crate) const DIRECTION_ALL: u32 = 2;

pub(crate) const EVENT_WHEEL: &str = "wheel";
pub(crate) const EVENT_HOVER: &str = "hover";
pub(crate) const EVENT_HOVER_ENTER: &str = "hoverenter";
pub(crate) const EVENT_HOVER_LEAVE: &str = "hoverleave";
pub(crate) const EVENT_POINTER_ENTER: &str = "pointerenter";
pub(crate) const EVENT_POINTER_LEAVE: &str = "pointerleave";

/// The currently hovered target on a presented native page.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HoveredTarget {
    /// The presented row instance containing the hovered target.
    pub instance: u64,
    /// The live engine target (`Loaded` local ID or `Created` engine ID).
    pub target: PressTarget,
    /// Path segments from the page to the target's artboard.
    pub path: Vec<Segment>,
}

/// Resolved command-built object inside a live `InstanceView`.
pub(crate) struct LocatedCreated {
    pub(crate) nested_index: Option<u32>,
    pub(crate) component: ComponentId,
    pub(crate) element: ElementId,
    pub(crate) position: u32,
}

fn find_created_in_component(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    machine_id: u64,
) -> Option<(ElementId, u32)> {
    let t = plan.tables();
    if let Some(base) = state.made_with {
        for &el in plan.instance_content(comp) {
            let Some(before) = plan.instance_place(el) else { continue };
            let Some(first) = base.checked_add(before) else { continue };
            let Some(objs) = t.element_objects_of(el) else { continue };
            let Ok(count) = u64::try_from(objs.len()) else { continue };
            let Some(end) = first.checked_add(count) else { continue };
            if machine_id >= first && machine_id < end {
                let pos = u32::try_from(machine_id.saturating_sub(first)).ok()?;
                return Some((el, pos));
            }
        }
    }
    if let Some(regions) = t.regions_of(comp) {
        for (k, region) in regions.iter().enumerate() {
            let Some(arm_pos) = state.showing.get(k).copied().flatten() else { continue };
            if matches!(region.kind, primer_plan::RegionKind::For | primer_plan::RegionKind::Children) {
                continue;
            }
            let Some(arm_id) = region.arms.nth(arm_pos) else { continue };
            let Some(arm_row) = t.arms.get(arm_id.index()) else { continue };
            if !arm_row.is_created_object() {
                continue;
            }
            let Some(base) = state.made.get(k).copied().flatten() else { continue };
            for &el in plan.arm_content(arm_id) {
                let Some((of_arm, before)) = plan.element_place(el) else { continue };
                if of_arm != arm_id {
                    continue;
                }
                let Some(first) = base.checked_add(before) else { continue };
                let Some(objs) = t.element_objects_of(el) else { continue };
                let Ok(count) = u64::try_from(objs.len()) else { continue };
                let Some(end) = first.checked_add(count) else { continue };
                if machine_id >= first && machine_id < end {
                    let pos = u32::try_from(machine_id.saturating_sub(first)).ok()?;
                    return Some((el, pos));
                }
            }
        }
    }
    None
}

fn resolve_element_base_machine_id(
    plan: &Plan,
    comp: ComponentId,
    state: &ComponentView,
    el: ElementId,
) -> Option<u64> {
    if let Some(before) = plan.instance_place(el) {
        return state.made_with?.checked_add(before);
    }
    let (arm_id, before) = plan.element_place(el)?;
    let t = plan.tables();
    let regions = t.regions_of(comp)?;
    for (k, region) in regions.iter().enumerate() {
        let Some(arm_pos) = state.showing.get(k).copied().flatten() else { continue };
        if matches!(region.kind, primer_plan::RegionKind::For | primer_plan::RegionKind::Children) {
            continue;
        }
        if region.arms.nth(arm_pos) == Some(arm_id)
            && let Some(base) = state.made.get(k).copied().flatten()
        {
            return base.checked_add(before);
        }
    }
    None
}

pub(crate) fn locate_created_object(
    plan: &Plan,
    root_comp: ComponentId,
    iv: &InstanceView,
    machine_id: u64,
) -> Option<LocatedCreated> {
    if let Some(root_state) = iv.state.as_ref()
        && let Some((element, position)) = find_created_in_component(plan, root_comp, root_state, machine_id)
    {
        return Some(LocatedCreated {
            nested_index: None,
            component: root_comp,
            element,
            position,
        });
    }
    for (idx, nested) in iv.nested.iter().enumerate() {
        let Ok(idx_u32) = u32::try_from(idx) else { continue };
        let Some(comp) = nested_component_in(plan, &iv.nested, idx) else { continue };
        if let Some((element, position)) = find_created_in_component(plan, comp, &nested.state, machine_id) {
            return Some(LocatedCreated {
                nested_index: Some(idx_u32),
                component: comp,
                element,
                position,
            });
        }
    }
    None
}

fn node_steps(iv: &InstanceView, node: Option<u32>) -> Vec<Step> {
    let mut rev = Vec::new();
    let mut cur = node;
    for _ in 0..=32 {
        let Some(idx) = cur.and_then(|i| usize::try_from(i).ok()) else {
            break;
        };
        let Some(n) = iv.nested.get(idx) else {
            break;
        };
        rev.push(n.step.clone());
        cur = n.parent;
    }
    rev.reverse();
    rev
}

pub(crate) struct FoundScrollConstraint {
    pub(crate) engine_path: Vec<Step>,
    pub(crate) machine_id: u64,
    pub(crate) direction: u32,
    pub(crate) initial_x: f32,
    pub(crate) initial_y: f32,
}

fn scroll_constraint_on_element(
    plan: &Plan,
    iv: &InstanceView,
    nested_index: Option<u32>,
    comp: ComponentId,
    el: ElementId,
) -> Option<FoundScrollConstraint> {
    let t = plan.tables();
    let state = match nested_index {
        None => iv.state.as_ref()?,
        Some(idx) => iv.nested.get(usize::try_from(idx).ok()?).map(|n| &n.state)?,
    };
    let base = resolve_element_base_machine_id(plan, comp, state, el)?;
    let objs = t.element_objects_of(el)?;
    let row = t.elements.get(el.index())?;
    for (pos, obj) in (0u32..).zip(objs) {
        if obj.kind != SCROLL_CONSTRAINT_TYPE_KEY {
            continue;
        }
        let machine_id = base.checked_add(u64::from(pos))?;
        let mut direction = DIRECTION_VERTICAL;
        let mut initial_x = 0.0_f32;
        let mut initial_y = 0.0_f32;
        let row_num = row.objects.start.saturating_add(pos);
        if let Some(constants) = t.constants_of(row_num) {
            for c in constants {
                match (c.property, &c.value) {
                    (DRAGGABLE_DIRECTION_PROPERTY_KEY, EngineValue::Unsigned(d)) => direction = *d,
                    (SCROLL_OFFSET_X_PROPERTY_KEY, EngineValue::Number(n)) => initial_x = *n,
                    (SCROLL_OFFSET_Y_PROPERTY_KEY, EngineValue::Number(n)) => initial_y = *n,
                    _ => {}
                }
            }
        }
        let engine_path = engine_path_in(plan, &iv.nested, nested_index);
        return Some(FoundScrollConstraint {
            engine_path,
            machine_id,
            direction,
            initial_x,
            initial_y,
        });
    }
    None
}

/// Walk up from `(nested_index, component, element)` to find the nearest
/// enclosing live `ScrollConstraint` object on `iv`.
pub(crate) fn find_enclosing_scroll_constraint(
    plan: &Plan,
    root_comp: ComponentId,
    iv: &InstanceView,
    start: &LocatedCreated,
) -> Option<FoundScrollConstraint> {
    let t = plan.tables();
    let mut cur_node = start.nested_index;
    let mut cur_comp = start.component;
    let mut cur_el = Some(start.element);

    for _ in 0..=64 {
        if let Some(el) = cur_el {
            if let Some(found) = scroll_constraint_on_element(plan, iv, cur_node, cur_comp, el) {
                return Some(found);
            }
            let Some(el_row) = t.elements.get(el.index()) else {
                break;
            };
            match el_row.at {
                ElementAt::Under { element: parent_el, .. } => {
                    cur_el = Some(parent_el);
                    continue;
                }
                ElementAt::Arm(arm_id) => {
                    let holder_el = t
                        .arms
                        .get(arm_id.index())
                        .and_then(|arm| t.regions.get(arm.region.index()))
                        .and_then(|r| plan.made_object(cur_comp, r.object))
                        .map(|(el, _)| el);
                    cur_el = holder_el;
                    if cur_el.is_some() {
                        continue;
                    }
                }
                ElementAt::Instance { holder, .. } => {
                    let holder_el = plan.made_object(cur_comp, holder).map(|(el, _)| el);
                    if holder_el.is_some() && holder_el != Some(el) {
                        cur_el = holder_el;
                        continue;
                    }
                }
            }
        }

        // Cross out of a nested component (`use` / `for`) into its parent node's holder element.
        let Some(node_idx) = cur_node else {
            break;
        };
        let Some(nested) = iv.nested.get(usize::try_from(node_idx).ok()?) else {
            break;
        };
        cur_node = nested.parent;
        cur_comp = match cur_node {
            None => root_comp,
            Some(p) => nested_component_in(plan, &iv.nested, usize::try_from(p).ok()?)?,
        };
        cur_el = t
            .regions
            .get(nested.step.region.index())
            .and_then(|r| plan.made_object(cur_comp, r.object))
            .map(|(el, _)| el);
    }

    None
}

pub(crate) fn lookup_created_handler(
    plan: &Plan,
    iv: &InstanceView,
    located: &LocatedCreated,
    instance: Instance,
    event: &str,
) -> Option<EventKind> {
    let t = plan.tables();
    let objs = t.element_objects_of(located.element)?;
    let obj_id = objs.get(usize::try_from(located.position).ok()?)?.object?;
    let handler = t.handlers.iter().enumerate().find_map(|(at, row)| {
        (row.component == located.component && row.object == obj_id && t.string(row.event) == Some(event))
            .then(|| u32::try_from(at).ok().map(HandlerId))
            .flatten()
    })?;
    let path = node_steps(iv, located.nested_index);
    Some(EventKind::Scene {
        instance,
        path,
        heard: Heard::Handler(handler),
        values: Vec::new(),
    })
}

fn dispatch_surface_event(
    session: &mut Session,
    row_inst: u64,
    engine_id: u64,
    events: &[&str],
    now: Moment,
) -> Result<bool, Status> {
    let machine_id = session.to_machine_id(row_inst, engine_id);
    let inst = Instance(row_inst);
    let stack = on_stack(session.device.alive.copy.as_ref());
    let Some(root_comp) = stack
        .iter()
        .find(|one| one.instance == inst)
        .and_then(|one| one.component(session.plan.tables()))
    else {
        return Ok(false);
    };
    let kind = {
        let Some(iv) = session.device.alive.view.of(inst) else {
            return Ok(false);
        };
        let Some(located) = locate_created_object(&session.plan, root_comp, iv, machine_id) else {
            return Ok(false);
        };
        events
            .iter()
            .find_map(|ev| lookup_created_handler(&session.plan, iv, &located, inst, ev))
    };
    let Some(kind) = kind else {
        return Ok(false);
    };
    session.scene_report_pub(kind, None, now)?;
    Ok(true)
}

/// Wheel (scroll delta) delivery implementation for [`crate::Delivery::scene_wheel`].
pub(crate) fn deliver_scene_wheel(
    session: &mut Session,
    page: Presentation,
    target: SceneTarget,
    delta_x: f32,
    delta_y: f32,
    path: &[Segment],
    now: i64,
) -> Result<bool, Status> {
    if page.journey == session.journey && session.is_leaving(page.instance) {
        return Ok(false);
    }
    if !session.current(page) {
        return Err(Status::UnknownInstance);
    }
    if !delta_x.is_finite() || !delta_y.is_finite() {
        return Ok(false);
    }
    let bottom = session.page_bottom_for(page.instance);

    if !path.is_empty() {
        session.fail_engine();
        return Err(Status::Faulted);
    }
    let SceneTarget::Created(engine_id) = target else {
        return Ok(false);
    };
    let active_rows = session.surface_active_rows_pub(page.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());

    for row_inst in active_rows {
        let machine_id = session.to_machine_id(row_inst.0, engine_id);
        let Some(root_comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        let located_and_scroll = {
            let Some(iv) = session.device.alive.view.of(row_inst) else {
                continue;
            };
            let Some(located) = locate_created_object(&session.plan, root_comp, iv, machine_id) else {
                continue;
            };
            let scroll = find_enclosing_scroll_constraint(&session.plan, root_comp, iv, &located);
            Some(scroll)
        };
        let Some(scroll_opt) = located_and_scroll else {
            continue;
        };

        let mut scrolled = false;
        if let Some(found) = scroll_opt {
            let constraint_engine_id = session.to_engine_id(row_inst.0, found.machine_id);
            let (cur_x, cur_y) = session
                .scroll_offsets
                .get(&(bottom, constraint_engine_id))
                .copied()
                .unwrap_or((found.initial_x, found.initial_y));
            let allow_x = matches!(found.direction, DIRECTION_HORIZONTAL | DIRECTION_ALL);
            let allow_y = matches!(found.direction, DIRECTION_VERTICAL | DIRECTION_ALL);
            let next_x = if allow_x { cur_x + delta_x } else { cur_x };
            let next_y = if allow_y { cur_y + delta_y } else { cur_y };

            let mut writes = Vec::new();
            if allow_x && delta_x != 0.0 && (next_x - cur_x).abs() > 0.0 {
                writes.push(Write::SetId {
                    at: found.engine_path.clone(),
                    id: constraint_engine_id,
                    property: SCROLL_OFFSET_X_PROPERTY_KEY,
                    value: CommandValue::Number(next_x),
                });
            }
            if allow_y && delta_y != 0.0 && (next_y - cur_y).abs() > 0.0 {
                writes.push(Write::SetId {
                    at: found.engine_path,
                    id: constraint_engine_id,
                    property: SCROLL_OFFSET_Y_PROPERTY_KEY,
                    value: CommandValue::Number(next_y),
                });
            }
            if !writes.is_empty() {
                session
                    .scroll_offsets
                    .insert((bottom, constraint_engine_id), (next_x, next_y));
                if session.queue_instance_writes(row_inst.0, &writes).is_err() {
                    session.fail_engine();
                    return Err(Status::Faulted);
                }
                scrolled = true;
            }
        }

        let stepped = dispatch_surface_event(session, row_inst.0, engine_id, &[EVENT_WHEEL], Moment(now))?;
        return Ok(scrolled || stepped);
    }
    Ok(false)
}

/// Hover (pointer over without press) delivery implementation for [`crate::Delivery::scene_hover`].
pub(crate) fn deliver_scene_hover(
    session: &mut Session,
    page: Presentation,
    target: Option<PressTarget>,
    path: &[Segment],
    now: i64,
) -> Result<bool, Status> {
    if page.journey == session.journey && session.is_leaving(page.instance) {
        return Ok(false);
    }
    if !session.current(page) {
        return Err(Status::UnknownInstance);
    }
    let bottom = session.page_bottom_for(page.instance);
    let moment = Moment(now);

    let dispatch_leave = |session: &mut Session, prev: &HoveredTarget| -> Result<(), Status> {
        if let PressTarget::Created(id) = prev.target {
            let _ = dispatch_surface_event(
                session,
                prev.instance,
                id,
                &[EVENT_HOVER_LEAVE, EVENT_POINTER_LEAVE],
                moment,
            )?;
        }
        Ok(())
    };

    // Hover exit (`target == None`).
    let Some(target) = target else {
        let Some(prev) = session.hovered.remove(&bottom) else {
            return Ok(false);
        };
        dispatch_leave(session, &prev)?;
        return Ok(true);
    };

    // Validate & resolve which live row owns `target`.
    if !path.is_empty() {
        session.fail_engine();
        return Err(Status::Faulted);
    }
    let resolved_row: Option<u64> = match target {
        PressTarget::Loaded(_) => None,
        PressTarget::Created(engine_id) => {
            let active_rows = session.surface_active_rows_pub(page.instance);
            let stack = on_stack(session.device.alive.copy.as_ref());
            active_rows.into_iter().find_map(|row_inst| {
                let machine_id = session.to_machine_id(row_inst.0, engine_id);
                let root_comp = stack
                    .iter()
                    .find(|one| one.instance == row_inst)
                    .and_then(|one| one.component(session.plan.tables()))?;
                let iv = session.device.alive.view.of(row_inst)?;
                locate_created_object(&session.plan, root_comp, iv, machine_id).map(|_| row_inst.0)
            })
        }
    };

    let Some(row_inst) = resolved_row else {
        // Target is stale or unknown: clear any existing hover cleanly.
        if let Some(prev) = session.hovered.remove(&bottom) {
            dispatch_leave(session, &prev)?;
        }
        return Ok(false);
    };

    let next_hover = HoveredTarget {
        instance: row_inst,
        target,
        path: path.to_vec(),
    };

    if session.hovered.get(&bottom) == Some(&next_hover) {
        // Still hovering the same target: dispatch continuous `"hover"` if present.
        let stepped = match target {
            PressTarget::Created(id) => dispatch_surface_event(session, row_inst, id, &[EVENT_HOVER], moment)?,
            PressTarget::Loaded(_) => false,
        };
        return Ok(stepped);
    }

    // Hover target changed: leave previous, record new, enter new.
    if let Some(prev) = session.hovered.remove(&bottom) {
        dispatch_leave(session, &prev)?;
    }
    session.hovered.insert(bottom, next_hover);

    if let PressTarget::Created(id) = target {
        let _ = dispatch_surface_event(
            session,
            row_inst,
            id,
            &[EVENT_HOVER_ENTER, EVENT_POINTER_ENTER],
            moment,
        )?;
        let _ = dispatch_surface_event(session, row_inst, id, &[EVENT_HOVER], moment)?;
    }

    Ok(true)
}

/// Inspect the current tracked `(offset_x, offset_y)` for `target` (or its
/// nearest enclosing `ScrollConstraint`) on `page`.
pub(crate) fn scroll_offset_of(session: &Session, page: Presentation, target: SceneTarget) -> Option<(f32, f32)> {
    if !session.current(page) || !session.is_empty_surface() {
        return None;
    }
    let SceneTarget::Created(engine_id) = target else {
        return None;
    };
    let bottom = session.page_bottom_for(page.instance);
    let active_rows = session.surface_active_rows_pub(page.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());

    for row_inst in active_rows {
        let machine_id = session.to_machine_id(row_inst.0, engine_id);
        let Some(root_comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        let Some(iv) = session.device.alive.view.of(row_inst) else {
            continue;
        };
        let Some(located) = locate_created_object(&session.plan, root_comp, iv, machine_id) else {
            continue;
        };
        let found = find_enclosing_scroll_constraint(&session.plan, root_comp, iv, &located)?;
        let constraint_engine_id = session.to_engine_id(row_inst.0, found.machine_id);
        return Some(
            session
                .scroll_offsets
                .get(&(bottom, constraint_engine_id))
                .copied()
                .unwrap_or((found.initial_x, found.initial_y)),
        );
    }
    None
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]
mod tests {
    use primer_compile::{Header, compile_with_scene};
    use nux_machine::Instance;
    use primer_plan::{ComponentId, Plan, encode_plan};
    use nux_scene_driver::{Operation, PressTarget, SceneTarget};

    use crate::{ElementKey, HoveredTarget, Presentation, Session, Status};

    struct Built {
        plan: Plan,
        plan_bytes: Vec<u8>,
        names: primer_plan::SceneNames,
    }

    fn build_empty(source: &str, _event: &str) -> Built {
        let files = [("main.pr", source)];
        let (plan, names, scene) = compile_with_scene(
            &files,
            "main",
            &Header {
                app: "app",
                experience: "input",
                version: 1,
            },
        )
        .unwrap_or_else(|refused| panic!("compile failed: {refused:#?}"));
        assert!(scene.file.is_empty(), "expected empty command-built surface");
        let plan_bytes = encode_plan(plan.tables()).expect("encode plan");
        Built {
            plan,
            plan_bytes,
            names,
        }
    }

    fn start_session(built: &Built, event: &str) -> (Session, Presentation) {
        let (mut session, _) = Session::open(&built.plan_bytes).expect("open");
        session.delivery().unwrap().start(event, 100).expect("start");
        let pres = session.presented(0).expect("root presented").presentation;
        (session, pres)
    }

    fn component_by_name(plan: &Plan, name: &str) -> ComponentId {
        let t = plan.tables();
        t.components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (t.string(c.name) == Some(name)).then_some(ComponentId(i as u32)))
            .expect("component exists")
    }

    fn drain_round(session: &mut Session, pres: Presentation) -> Vec<Operation> {
        let mut ops = Vec::new();
        session
            .round(pres, true, &[], &mut |op| {
                ops.push(op.clone());
                true
            })
            .expect("round");
        ops
    }

    fn live_id(session: &Session, names: &primer_plan::SceneNames, pres: Presentation, comp_name: &str, id: &str) -> u64 {
        let plan = session.plan();
        let comp = component_by_name(plan, comp_name);
        let obj = names.object(comp, id).expect("named object");
        let (el, pos) = plan.made_object(comp, obj).expect("made object");
        let iv = session.device().alive.view.of(Instance(pres.instance)).expect("iv");
        let base = iv.state.as_ref().and_then(|s| s.made_with).expect("made_with");
        let before = plan.instance_place(el).expect("instance_place");
        session.live_object_id(pres, base + before + u64::from(pos))
    }

    fn element_key(built: &Built, comp_name: &str, id: &str) -> ElementKey {
        let comp = component_by_name(&built.plan, comp_name);
        let obj = built.names.object(comp, id).expect("obj");
        let (el, _) = built.plan.made_object(comp, obj).expect("made");
        let start = built.plan.tables().elements.partition_point(|row| row.component < comp) as u32;
        ElementKey {
            component: comp,
            element: el.0 - start,
        }
    }

    #[test]
    fn scene_wheel_scrolls_enclosing_scroll_container_and_emits_offset_ops() {
        let src = r##"
routes nav
  home "/"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column width="100%" height="100%"
      box id="header" width="100%" height=40
      scroll id="scroller" width="100%" height=200
        column width="100%"
          box id="item" width="100%" height=600
"##;
        let built = build_empty(src, "opened");
        let (mut session, home) = start_session(&built, "opened");
        drain_round(&mut session, home);

        let header_id = live_id(&session, &built.names, home, "Home", "header");
        let item_id = live_id(&session, &built.names, home, "Home", "item");

        // Wheeling over a non-scrollable sibling returns Ok(false) and queues no ops.
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_wheel(home, SceneTarget::Created(header_id), 0.0, -40.0, &[], 200),
            Ok(false)
        );
        assert!(drain_round(&mut session, home).is_empty());

        // Wheeling over a descendant inside `scroll` walks up to the enclosing
        // `ScrollConstraint`, updates its Y offset (ignoring X on vertical scroll),
        // and queues command ops for the next round!
        assert_eq!(
            session.scroll_offset(home, SceneTarget::Created(item_id)),
            Some((0.0, 0.0))
        );
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_wheel(home, SceneTarget::Created(item_id), 15.0, -48.0, &[], 250),
            Ok(true)
        );
        assert_eq!(
            session.scroll_offset(home, SceneTarget::Created(item_id)),
            Some((0.0, -48.0))
        );
        let ops = drain_round(&mut session, home);
        assert!(
            ops.iter().any(|op| matches!(
                op,
                Operation::SetCreated { property, .. }
                    if *property == super::SCROLL_OFFSET_Y_PROPERTY_KEY
            ) || matches!(op, Operation::Commands { buffer, .. } if !buffer.is_empty())),
            "expected SetCreated or Commands op for ScrollConstraint offset, got: {ops:?}"
        );

        // Second wheel accumulates cleanly.
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_wheel(home, SceneTarget::Created(item_id), 0.0, -32.0, &[], 300),
            Ok(true)
        );
        assert_eq!(
            session.scroll_offset(home, SceneTarget::Created(item_id)),
            Some((0.0, -80.0))
        );
        assert!(!drain_round(&mut session, home).is_empty());

        // Unknown presentation returns UnknownInstance.
        let bogus = Presentation { journey: home.journey, instance: 9999 };
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_wheel(bogus, SceneTarget::Created(item_id), 0.0, -10.0, &[], 350),
            Err(Status::UnknownInstance)
        );

        // Adopting a new plan that inserts a sibling before `scroller` while pairing
        // `scroller` and `item` preserves the tracked scroll offset and routes
        // further wheel deltas through `IdRemap`!
        let src_v2 = r##"
routes nav
  home "/"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="banner" width="100%" height=20
      box id="header" width="100%" height=40
      scroll id="scroller" width="100%" height=200
        column id="scroll_col" width="100%"
          box id="item" width="100%" height=600
"##;
        let v1_named = r##"
routes nav
  home "/"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="header" width="100%" height=40
      scroll id="scroller" width="100%" height=200
        column id="scroll_col" width="100%"
          box id="item" width="100%" height=600
"##;
        let v1 = build_empty(v1_named, "opened");
        let v2 = build_empty(src_v2, "opened");
        let (mut s2, h2) = start_session(&v1, "opened");
        drain_round(&mut s2, h2);
        let item2_eid = live_id(&s2, &v1.names, h2, "Home", "item");
        assert_eq!(
            s2.delivery().unwrap().scene_wheel(h2, SceneTarget::Created(item2_eid), 0.0, -40.0, &[], 200),
            Ok(true)
        );
        drain_round(&mut s2, h2);
        let pairs = vec![
            (element_key(&v1, "Home", "home_col"), element_key(&v2, "Home", "home_col")),
            (element_key(&v1, "Home", "header"), element_key(&v2, "Home", "header")),
            (element_key(&v1, "Home", "scroller"), element_key(&v2, "Home", "scroller")),
            (element_key(&v1, "Home", "scroll_col"), element_key(&v2, "Home", "scroll_col")),
            (element_key(&v1, "Home", "item"), element_key(&v2, "Home", "item")),
        ];
        s2.adopt(v2.plan, &pairs).expect("adopt with scroll");
        drain_round(&mut s2, h2);
        assert_eq!(s2.scroll_offset(h2, SceneTarget::Created(item2_eid)), Some((0.0, -40.0)));
        assert_eq!(
            s2.delivery().unwrap().scene_wheel(h2, SceneTarget::Created(item2_eid), 0.0, -25.0, &[], 250),
            Ok(true)
        );
        assert_eq!(s2.scroll_offset(h2, SceneTarget::Created(item2_eid)), Some((0.0, -65.0)));
    }

    #[test]
    fn scene_hover_tracks_enter_move_change_leave_and_survives_remap() {
        let src_v1 = r##"
routes nav
  home "/"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="first" width=100 height=40
      box id="second" width=100 height=40
"##;
        let src_v2 = r##"
routes nav
  home "/"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id="home_col" width="100%" height="100%"
      box id="banner" width=100 height=20
      box id="first" width=100 height=40
      box id="second" width=100 height=40
"##;
        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let (mut session, home) = start_session(&v1, "opened");
        drain_round(&mut session, home);

        let first_id = live_id(&session, &v1.names, home, "Home", "first");
        let second_id = live_id(&session, &v1.names, home, "Home", "second");

        assert!(session.hovered(home).is_none());

        // Pointer over `first` without press -> hovered becomes `first`.
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_hover(home, Some(PressTarget::Created(first_id)), &[], 200),
            Ok(true)
        );
        assert_eq!(
            session.hovered(home),
            Some(&HoveredTarget {
                instance: home.instance,
                target: PressTarget::Created(first_id),
                path: Vec::new(),
            })
        );

        // Moving over the same target with no hover handler returns Ok(false) and keeps hover.
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_hover(home, Some(PressTarget::Created(first_id)), &[], 220),
            Ok(false)
        );

        // Moving over `second` switches hovered target.
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_hover(home, Some(PressTarget::Created(second_id)), &[], 240),
            Ok(true)
        );
        assert_eq!(
            session.hovered(home).map(|h| h.target),
            Some(PressTarget::Created(second_id))
        );

        // Pointer exit (`None`) clears hover.
        assert_eq!(
            session.delivery().unwrap().scene_hover(home, None, &[], 260),
            Ok(true)
        );
        assert!(session.hovered(home).is_none());
        assert_eq!(
            session.delivery().unwrap().scene_hover(home, None, &[], 280),
            Ok(false)
        );

        // Stale created ID returns Ok(false) without faulting.
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_hover(home, Some(PressTarget::Created(999_999)), &[], 300),
            Ok(false)
        );
        assert!(session.hovered(home).is_none());

        // Hover works with remapped engine IDs after `adopt`!
        let pairs = vec![
            (element_key(&v1, "Home", "home_col"), element_key(&v2, "Home", "home_col")),
            (element_key(&v1, "Home", "first"), element_key(&v2, "Home", "first")),
            (element_key(&v1, "Home", "second"), element_key(&v2, "Home", "second")),
        ];
        session.adopt(v2.plan, &pairs).expect("adopt");
        drain_round(&mut session, home);

        assert_eq!(
            session
                .delivery()
                .unwrap()
                .scene_hover(home, Some(PressTarget::Created(second_id)), &[], 400),
            Ok(true)
        );
        assert_eq!(
            session.hovered(home).map(|h| h.target),
            Some(PressTarget::Created(second_id))
        );
    }
}
