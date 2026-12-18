//! Pure view/engine inspection helpers shared between the open-core standalone
//! test runner and the full cloud harness.

use core::fmt;

use nux_machine::{CommandValue, ComponentView, Instance, InstanceView, Key, Moment, Step, View};
use primer_plan::{
    ArmRow, BindingId, ComponentId, ElementId, ObjectId, Plan, Presentation, RegionKind, RowId,
    SceneNames, Shows, Tables, Value,
    property::{ValueKind, Written, look},
};

use crate::Engine;

/// One live property value observed on a named element of a mounted component
/// instance on the top presented screen.
#[derive(Debug, Clone, PartialEq)]
pub struct LiveProperty {
    /// Mounted component path (`""` for the top screen, or `"r<region>:a<arm>/..."`
    /// / `"r<region>:row<idx>/..."` for nested components).
    pub path: String,
    pub component: String,
    pub object: String,
    pub key: String,
    pub value: Value,
}

/// Why a `navigate` step failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NavigateFailed {
    /// `navigate`: the root has no `on navigate` line.
    NoOnNavigate,
    /// `navigate "<address>"`: no route's path matches the address and the
    /// table has no `notfound` row.
    NoMatch(String),
    /// `navigate "<address>"`: the address cannot be read: it is too long,
    /// or a segment of its path does not decode to text.
    Unreadable(String),
    /// `navigate "<address>"`: the record has not started or has ended.
    NotOpen(String),
    /// `navigate "<address>" refused`: the address was taken: the address,
    /// and the route then on top.
    Taken { address: String, route: String },
}

/// Why a `swipe` or a `swipe back` moved nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SwipeStill {
    /// `swipe`: no sheet is on top: the route on top and how it is shown,
    /// or none when nothing is showing.
    NoSheet(Option<(String, Presentation)>),
    /// `swipe`: the sheet's row says `swipe=none`: the sheet's route.
    CannotSwipe(String),
    /// `swipe`: the control is disabled: the sheet's route, the control's
    /// id and the component it is in.
    Disabled { sheet: String, control: String, page: String },
    /// `swipe back`: the entry on top is no push: its route and how it is
    /// shown, or none when nothing is showing.
    NoPushedPage(Option<(String, Presentation)>),
    /// `swipe back`: the entry on top is a push with nothing beneath it:
    /// its route.
    FirstPage(String),
    /// `swipe back`: the page's row says `swipe=none`: its route.
    CannotSwipeBack(String),
    /// `swipe back`: the control is disabled: the page's route, the
    /// control's id and the component it is in.
    BackDisabled { route: String, control: String, page: String },
    /// `back`: nothing on top can go back (nothing is showing, or the
    /// top page is a cover).
    NoBack(Option<(String, Presentation)>),
}

impl fmt::Display for NavigateFailed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NavigateFailed::NoOnNavigate => write!(f, "`navigate`: the root has no `on navigate`."),
            NavigateFailed::NoMatch(address) => {
                write!(f, "`navigate \"{address}\"`: no route's path matches that address, and `routes` has no `notfound` row.")
            }
            NavigateFailed::Unreadable(address) => write!(
                f,
                "`navigate \"{address}\"`: that address cannot be matched: it is longer than a text may be, or a part of its path is not text once decoded."
            ),
            NavigateFailed::NotOpen(address) => {
                write!(f, "`navigate \"{address}\"`: the Experience has not started or has ended, so no address is taken.")
            }
            NavigateFailed::Taken { address, route } => write!(f, "`navigate \"{address}\" refused`: the address was taken; `{route}` is on top."),
        }
    }
}

impl fmt::Display for SwipeStill {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SwipeStill::NoSheet(None) => write!(f, "`swipe` found no sheet on top: nothing is showing."),
            SwipeStill::NoSheet(Some((route, presentation))) => {
                write!(f, "`swipe` found no sheet on top: `{route}` is showing as a {} over no sheet.", presented_as(*presentation))
            }
            SwipeStill::CannotSwipe(sheet) => write!(f, "The sheet `{sheet}` cannot be swiped away: its row says `swipe=none`."),
            SwipeStill::Disabled { sheet, control, page } => write!(f, "The sheet `{sheet}` did not move: `{control}` in `{page}` is disabled."),
            SwipeStill::NoPushedPage(None) => write!(f, "`swipe back` found no pushed page to swipe: nothing is showing."),
            SwipeStill::NoPushedPage(Some((route, presentation))) => {
                write!(f, "`swipe back` found no pushed page to swipe: `{route}` is showing as a {}.", presented_as(*presentation))
            }
            SwipeStill::FirstPage(route) => write!(f, "`swipe back` found no pushed page to swipe: `{route}` is the first page of its stack."),
            SwipeStill::CannotSwipeBack(route) => write!(f, "`{route}` cannot be swiped back: its row says `swipe=none`."),
            SwipeStill::BackDisabled { route, control, page } => write!(f, "`{route}` did not move: `{control}` in `{page}` is disabled."),
            SwipeStill::NoBack(None) => write!(f, "`back` found nothing to go back from: nothing is showing."),
            SwipeStill::NoBack(Some((route, presentation))) => {
                write!(f, "`back` found nothing to go back from: `{route}` is showing as a {}.", presented_as(*presentation))
            }
        }
    }
}

fn presented_as(presentation: Presentation) -> &'static str {
    match presentation {
        Presentation::Push => "push",
        Presentation::Sheet => "sheet",
        Presentation::Cover => "cover",
        Presentation::Fade => "fade",
        Presentation::None => "none",
        Presentation::Custom => "custom",
    }
}

/// The moment a `next HH:MM` resource holds at `now`, as a device works it
/// out on the person's clock (UTC): the first moment after `now` that is
/// `of_day` milliseconds into a day. At that time itself it is the next day's.
pub fn next_of_day(now: Moment, of_day: i64) -> Moment {
    const DAY: i64 = 86_400_000;
    let today = now.0.div_euclid(DAY).saturating_mul(DAY).saturating_add(of_day);
    Moment(if today > now.0 { today } else { today.saturating_add(DAY) })
}

/// Convert a binding's `value` for `kind` into the [`CommandValue`] that
/// `nux-machine` writes in `Write::SetId`.
pub fn command_value_for(tables: &Tables, kind: ValueKind, value: &Value) -> Option<CommandValue> {
    match kind {
        ValueKind::Face(table) => tables.face_asset(table, value).map(|name| CommandValue::Asset(name.to_owned())),
        ValueKind::ImageAsset | ValueKind::VideoAsset => match value {
            Value::Text(name) => Some(CommandValue::Asset(name.clone())),
            _ => None,
        },
        other => other.written(value).map(|written| match written {
            Written::Number(n) => CommandValue::Number(n),
            Written::Unsigned(n) => CommandValue::Unsigned(n),
            Written::Bool(b) => CommandValue::Bool(b),
            Written::Color(c) => CommandValue::Color(c),
            Written::Text(text) => CommandValue::Text(text),
        }),
    }
}

/// Decode one live [`CommandValue`] held by the stand-in engine into a [`Value`].
pub fn decode_command_value(kind: ValueKind, value: &CommandValue) -> Option<Value> {
    match value {
        CommandValue::Text(text) => Some(Value::Text(text.clone())),
        CommandValue::Bool(b) => Some(Value::Bool(*b)),
        CommandValue::Number(n) => Value::number(f64::from(*n)),
        CommandValue::Unsigned(u) => {
            if matches!(kind, ValueKind::CheckState) {
                Some(Value::Bool(*u != 0))
            } else {
                Value::number(f64::from(*u))
            }
        }
        CommandValue::Color(c) => {
            let a = (c >> 24) & 0xff;
            let r = (c >> 16) & 0xff;
            let g = (c >> 8) & 0xff;
            let b = c & 0xff;
            if a == 0xff {
                Some(Value::Text(format!("#{r:02x}{g:02x}{b:02x}")))
            } else {
                Some(Value::Text(format!("#{r:02x}{g:02x}{b:02x}{a:02x}")))
            }
        }
        CommandValue::Asset(name) => Some(Value::Text(name.clone())),
        CommandValue::Id(id) => Value::number(*id as f64),
        CommandValue::Bytes(_) => None,
    }
}

/// Decode a binding's live engine [`CommandValue`]s, preferring value-bearing
/// targets over auxiliary kind/flag targets.
pub fn decode_live_targets(live: &[(ValueKind, &CommandValue)]) -> Option<Value> {
    let percent = live.iter().find_map(|(kind, val)| match (kind, val) {
        (ValueKind::Percent(_), CommandValue::Number(p)) => Some(*p),
        _ => None,
    });
    let size_kind = live.iter().find_map(|(kind, val)| match (kind, val) {
        (ValueKind::SizeKind, CommandValue::Unsigned(u)) => Some(*u),
        _ => None,
    });
    if let Some(kind) = size_kind {
        if kind == look::SIZE_PERCENT
            && let Some(p) = percent
        {
            return Some(Value::Text(format!("{p}%")));
        }
        if kind == 0 {
            return Some(Value::Text("auto".to_owned()));
        }
        if kind == 3 {
            return Some(Value::Text("max-content".to_owned()));
        }
    }
    let limit_kind = live.iter().find_map(|(kind, val)| match (kind, val) {
        (ValueKind::LimitKind, CommandValue::Unsigned(u)) => Some(*u),
        _ => None,
    });
    if let Some(kind) = limit_kind {
        if kind == 2
            && let Some(p) = percent
        {
            return Some(Value::Text(format!("{p}%")));
        }
        if kind == 0 {
            return Some(Value::Text("none".to_owned()));
        }
    }
    let inset_kind = live.iter().find_map(|(kind, val)| match (kind, val) {
        (ValueKind::InsetKind, CommandValue::Unsigned(u)) => Some(*u),
        _ => None,
    });
    if inset_kind == Some(0) {
        return Some(Value::Text("auto".to_owned()));
    }
    if size_kind.is_none()
        && limit_kind.is_none()
        && let Some(p) = percent
        && p != 0.0
    {
        return Some(Value::Text(format!("{p}%")));
    }
    let primary = live.iter().find(|(kind, _)| {
        matches!(
            kind,
            ValueKind::Text
                | ValueKind::Bool
                | ValueKind::Number
                | ValueKind::Size
                | ValueKind::Fraction
                | ValueKind::Points(_)
                | ValueKind::Weight
                | ValueKind::LineHeight
                | ValueKind::Share
                | ValueKind::Color
                | ValueKind::Faded
                | ValueKind::CheckState
                | ValueKind::ImageAsset
                | ValueKind::VideoAsset
                | ValueKind::PlaybackRate
                | ValueKind::Face(_)
        )
    });
    if let Some((kind, val)) = primary {
        return decode_command_value(*kind, val);
    }
    live.first().and_then(|(kind, val)| decode_command_value(*kind, val))
}

/// The node index (`None` for the instance root, `Some(i)` for `held.nested[i]`)
/// and component state `view` holds for `(instance, path)`.
pub fn node_at<'a>(view: &'a View, instance: Instance, path: &[Step]) -> Option<(Option<u32>, &'a ComponentView)> {
    let held = view.of(instance)?;
    if path.is_empty() {
        return held.state.as_ref().map(|state| (None, state));
    }
    let mut parent: Option<u32> = None;
    let mut found: Option<&ComponentView> = None;
    for step in path {
        let (index, nested) = held.nested.iter().enumerate().find(|(_, nested)| nested.parent == parent && nested.step == *step)?;
        parent = Some(u32::try_from(index).ok()?);
        found = Some(&nested.state);
    }
    found.map(|state| (parent, state))
}

/// Whether `step` enters a placed component (`Arm::Placed`), which shares its
/// enclosing artboard rather than mounting a nested artboard host.
pub fn is_placed_step(tables: &Tables, step: &Step) -> bool {
    let Some(region) = tables.regions.get(step.region.index()) else { return false };
    if region.kind == RegionKind::Children {
        return true;
    }
    let arm = match step.key {
        Key::Arm(arm) => arm,
        Key::Row(_) => 0,
    };
    region
        .arms
        .nth(arm)
        .and_then(|arm_id| tables.arms.get(arm_id.index()))
        .is_some_and(ArmRow::is_placed)
}

/// The physical artboard path in the stand-in engine corresponding to logical `path`.
pub fn physical_path(tables: &Tables, path: &[Step]) -> Vec<Step> {
    path.iter().cloned().filter(|step| !is_placed_step(tables, step)).collect()
}

fn element_id(plan: &Plan, state: &ComponentView, element: ElementId) -> Option<u64> {
    if let Some(before) = plan.instance_place(element) {
        return state.made_with?.checked_add(before);
    }
    let tables = plan.tables();
    let (arm, before) = plan.element_place(element)?;
    let region = tables.arms.get(arm.index())?.region;
    let row = tables.regions.get(region.index())?;
    let comp = tables.components.get(row.component.index())?;
    let region_offset = usize::try_from(region.0.checked_sub(comp.regions.start)?).ok()?;
    let position = arm.0.checked_sub(row.arms.start)?;
    if state.showing.get(region_offset).copied().flatten() != Some(position) {
        return None;
    }
    state.made.get(region_offset).copied().flatten()?.checked_add(before)
}

fn resolve_wrapped_child(
    plan: &Plan,
    held: &InstanceView,
    mut node: usize,
    mut comp: ComponentId,
) -> Option<(usize, ComponentId)> {
    let limit = usize::try_from(plan.limits().max_view_depth).unwrap_or(64);
    for _ in 0..=limit {
        let Some((wrapper_region, next_comp)) = plan.single_use_wrapper(comp) else {
            return Some((node, comp));
        };
        let parent = Some(u32::try_from(node).ok()?);
        let (next_idx, _) = held
            .nested
            .iter()
            .enumerate()
            .find(|(_, nested)| nested.parent == parent && nested.step.region == wrapper_region && nested.step.key == Key::Arm(0))?;
        node = next_idx;
        comp = next_comp;
    }
    None
}

/// All live command targets `(made_id, property, kind)` for `binding_id` on
/// `(instance, path)` in `view`.
pub fn live_command_targets_in(
    plan: &Plan,
    view: &View,
    instance: Instance,
    path: &[Step],
    binding_id: BindingId,
) -> Vec<(u64, u16, ValueKind)> {
    let tables = plan.tables();
    let Some(held) = view.of(instance) else {
        return Vec::new();
    };
    let Some((owner, state)) = node_at(view, instance, path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for target in tables.binding_targets_of(binding_id) {
        if let Some(first) = element_id(plan, state, target.element)
            && let Some(id) = first.checked_add(u64::from(target.position))
        {
            out.push((id, target.property, target.kind));
        }
    }
    for target in tables.site_targets_of(binding_id) {
        let Some(arm_row) = tables.arms.get(target.arm.index()) else {
            continue;
        };
        let Some(region_row) = tables.regions.get(arm_row.region.index()) else {
            continue;
        };
        let matching_children: Vec<(usize, ComponentId)> = if region_row.kind == RegionKind::For {
            let Shows::Component { component, .. } = &arm_row.shows else {
                continue;
            };
            held.nested
                .iter()
                .enumerate()
                .filter(|(_, nested)| nested.parent == owner && nested.step.region == arm_row.region)
                .map(|(idx, _)| (idx, *component))
                .collect()
        } else {
            let Some(arm_pos) = target.arm.0.checked_sub(region_row.arms.start) else {
                continue;
            };
            let Shows::Component { component, .. } = &arm_row.shows else {
                continue;
            };
            held.nested
                .iter()
                .enumerate()
                .find(|(_, nested)| {
                    nested.parent == owner && nested.step.region == arm_row.region && nested.step.key == Key::Arm(arm_pos)
                })
                .map(|(idx, _)| (idx, *component))
                .into_iter()
                .collect()
        };
        for (child_idx, child_comp) in matching_children {
            let Some((leaf_idx, leaf_comp)) = resolve_wrapped_child(plan, held, child_idx, child_comp) else {
                continue;
            };
            let Some(leaf) = held.nested.get(leaf_idx) else {
                continue;
            };
            let Some(&root_el) = plan.instance_roots(leaf_comp).get(target.root as usize) else {
                continue;
            };
            if let Some(first) = element_id(plan, &leaf.state, root_el)
                && let Some(id) = first.checked_add(u64::from(target.position))
            {
                out.push((id, target.property, target.kind));
            }
        }
    }
    out
}

/// Live value held by `engine` for `binding_id` on `(instance, path)`.
#[allow(clippy::too_many_arguments)]
pub fn property_for_binding_in(
    plan: &Plan,
    view: &View,
    engine: &Engine,
    instance: Instance,
    path: &[Step],
    engine_path: &[Step],
    object: ObjectId,
    offset: usize,
    binding_id: BindingId,
    key: &str,
) -> Option<Value> {
    let tables = plan.tables();
    let site_targets = tables.site_targets_of(binding_id);
    let is_made = plan.binding_made(binding_id) || !site_targets.is_empty();
    let live_targets = live_command_targets_in(plan, view, instance, path, binding_id);
    let live_values: Vec<(ValueKind, &CommandValue)> = live_targets
        .iter()
        .filter_map(|(id, property, kind)| {
            engine
                .made_property(instance, engine_path, *id, *property)
                .map(|val| (*kind, val))
        })
        .collect();
    if is_made {
        if live_targets.is_empty() || live_values.len() != live_targets.len() {
            return None;
        }
        if let Some((_, state)) = node_at(view, instance, path)
            && let Some(written) = state.written.get(offset).and_then(Option::as_ref)
            && live_values
                .iter()
                .all(|(kind, live)| command_value_for(tables, *kind, written).as_ref() == Some(*live))
        {
            return Some(written.clone());
        }
        return decode_live_targets(&live_values);
    }
    if !live_targets.is_empty() {
        if live_values.len() == live_targets.len() {
            if !path.last().is_some_and(|step| is_placed_step(tables, step))
                && let Some(file_val) = engine.property_at(tables, instance, engine_path, object, key)
                && live_values
                    .iter()
                    .all(|(kind, live)| command_value_for(tables, *kind, file_val).as_ref() == Some(*live))
            {
                return Some(file_val.clone());
            }
            return decode_live_targets(&live_values);
        }
        if path.last().is_some_and(|step| is_placed_step(tables, step)) {
            return None;
        }
    }
    if path.last().is_some_and(|step| is_placed_step(tables, step)) {
        return None;
    }
    engine.property_at(tables, instance, engine_path, object, key).cloned()
}

/// Live value held by `engine` for `key` of `object` on `(instance, path)`.
#[allow(clippy::too_many_arguments)]
pub fn property_in_view(
    plan: &Plan,
    view: &View,
    engine: &Engine,
    instance: Instance,
    path: &[Step],
    component: ComponentId,
    object: ObjectId,
    key: &str,
) -> Option<Value> {
    let tables = plan.tables();
    let engine_path = physical_path(tables, path);
    let binding = tables.bindings_of(component).and_then(|bindings| {
        let start = tables.components.get(component.index())?.bindings.start;
        let offset = bindings.iter().position(|row| row.object == object && tables.string(row.key) == Some(key))?;
        Some((offset, BindingId(start.checked_add(u32::try_from(offset).ok()?)?)))
    });
    if let Some((offset, binding_id)) = binding {
        return property_for_binding_in(plan, view, engine, instance, path, &engine_path, object, offset, binding_id, key);
    }
    if path.last().is_some_and(|step| is_placed_step(tables, step)) {
        return None;
    }
    engine.property_at(tables, instance, &engine_path, object, key).cloned()
}

/// Checks whether a live, enabled `option` under `(instance, path, component, select_object)`
/// has value `wanted`.
pub fn select_has_enabled_option_in(
    plan: &Plan,
    view: &View,
    instance: Instance,
    path: &[Step],
    component: ComponentId,
    select_object: ObjectId,
    wanted: &str,
) -> bool {
    let Some(iv) = view.of(instance) else {
        return false;
    };
    let Some((node_idx, state)) = node_at(view, instance, path) else {
        return false;
    };
    let t = plan.tables();
    let select_el = plan.made_object(component, select_object).map(|(el, _)| el);
    let mut holders = vec![select_object];
    if let Some(sel_el) = select_el
        && let Some(objs) = t.element_objects_of(sel_el)
    {
        for o in objs {
            if let Some(oid) = o.object
                && !holders.contains(&oid)
            {
                holders.push(oid);
            }
        }
    }
    let check_state_options = |comp: ComponentId, st: &ComponentView, only_under: bool| -> bool {
        let under_select = |at: &primer_plan::ElementAt| -> bool {
            if !only_under {
                return true;
            }
            match (select_el, at) {
                (Some(sel_el), primer_plan::ElementAt::Under { element, .. }) => *element == sel_el,
                (Some(_), primer_plan::ElementAt::Arm(arm)) => {
                    t.arms.get(arm.index()).and_then(|a| t.regions.get(a.region.index())).is_some_and(|r| holders.contains(&r.object))
                }
                (Some(_), primer_plan::ElementAt::Instance { holder, .. }) => holders.contains(holder),
                _ => false,
            }
        };
        let matches_opt = |oid: ObjectId| -> bool {
            let Some(bindings) = t.bindings_of(comp) else {
                return false;
            };
            let read = |key: &str| {
                bindings
                    .iter()
                    .position(|b| b.object == oid && t.string(b.key) == Some(key))
                    .and_then(|idx| st.written.get(idx))
                    .and_then(Option::as_ref)
            };
            let Some(Value::Text(val)) = read(primer_plan::property::words::CONTROL_OPTION_VALUE) else {
                return false;
            };
            if val != wanted {
                return false;
            }
            !matches!(read(primer_plan::property::words::CONTROL_OPTION_DISABLED), Some(Value::Bool(true)))
        };
        if st.made_with.is_some() {
            for &el_id in plan.instance_content(comp) {
                if let Some(el_row) = t.elements.get(el_id.index())
                    && under_select(&el_row.at)
                    && let Some(objs) = t.element_objects_of(el_id)
                    && let Some(oid) = objs.first().and_then(|o| o.object)
                    && matches_opt(oid)
                {
                    return true;
                }
            }
        }
        if only_under
            && let Some(sel_el) = select_el
            && let Some((arm, _)) = plan.element_place(sel_el)
            && let Some(arm_row) = t.arms.get(arm.index())
            && let Some(comp_row) = t.components.get(comp.index())
            && let Some(k) = arm_row.region.0.checked_sub(comp_row.regions.start).map(|n| n as usize)
            && let Some(region_row) = t.regions.get(arm_row.region.index())
            && let Some(arm_pos) = arm.0.checked_sub(region_row.arms.start)
            && st.showing.get(k).copied().flatten() == Some(arm_pos)
        {
            for &el_id in plan.arm_content(arm) {
                if let Some(el_row) = t.elements.get(el_id.index())
                    && under_select(&el_row.at)
                    && let Some(objs) = t.element_objects_of(el_id)
                    && let Some(oid) = objs.first().and_then(|o| o.object)
                    && matches_opt(oid)
                {
                    return true;
                }
            }
        }
        if let Some(regions) = t.regions_of(comp) {
            for (k, region) in regions.iter().enumerate() {
                if only_under && !holders.contains(&region.object) {
                    continue;
                }
                if region.kind != RegionKind::For
                    && let Some(arm_pos) = st.showing.get(k).copied().flatten()
                    && let Some(arm_id) = region.arms.nth(arm_pos)
                {
                    for &el_id in plan.arm_content(arm_id) {
                        if let Some(objs) = t.element_objects_of(el_id)
                            && let Some(oid) = objs.first().and_then(|o| o.object)
                            && matches_opt(oid)
                        {
                            return true;
                        }
                    }
                }
            }
        }
        false
    };
    if check_state_options(component, state, true) {
        return true;
    }
    if let Some(regions) = t.regions_of(component)
        && let Some(comp_row) = t.components.get(component.index())
    {
        for (k, region) in regions.iter().enumerate() {
            if region.kind != RegionKind::For || !holders.contains(&region.object) {
                continue;
            }
            let Ok(k_u32) = u32::try_from(k) else { continue };
            let region_id = primer_plan::RegionId(comp_row.regions.start.saturating_add(k_u32));
            let Some(Shows::Component { component: row_comp, .. }) =
                region.arms.nth(0).and_then(|arm| t.arms.get(arm.index())).map(|a| a.shows)
            else {
                continue;
            };
            for nested in &iv.nested {
                let parent_matches = match (node_idx, nested.parent) {
                    (None, None) => true,
                    (Some(idx), Some(p)) => idx == p,
                    _ => false,
                };
                if parent_matches && nested.step.region == region_id && check_state_options(row_comp, &nested.state, false) {
                    return true;
                }
            }
        }
    }
    false
}

/// Live property values currently held by `engine` on named elements of the top
/// presented screen `(instance, top_comp)` (including nested mounted components).
pub fn live_top_properties_in(
    plan: &Plan,
    names: &SceneNames,
    view: &View,
    engine: &Engine,
    on_top: Option<(Instance, Option<ComponentId>)>,
) -> Vec<LiveProperty> {
    const MODEL3D_TYPE_KEY: u16 = 63014;
    const COMPONENT_NAME_KEY: u16 = 4;
    const MODEL3D_YAW_KEY: u16 = 63061;
    const MODEL3D_ORBIT_KEY: u16 = 63065;
    const MODEL3D_AUTO_ROTATE_KEY: u16 = 63066;
    const MODEL3D_PAUSED_KEY: u16 = 63072;
    const MODEL3D_SHADOW_KEY: u16 = 63073;

    let Some((instance, Some(top_comp))) = on_top else {
        return Vec::new();
    };
    let tables = plan.tables();
    let mut out = Vec::new();
    let format_path = |steps: &[Step]| -> String {
        let mut buf = String::new();
        for (idx, step) in steps.iter().enumerate() {
            if idx > 0 {
                buf.push('/');
            }
            match step.key {
                Key::Arm(arm) => {
                    let _ = core::fmt::Write::write_fmt(&mut buf, format_args!("r{}:a{arm}", step.region.0));
                }
                Key::Row(ref row) => {
                    let _ = core::fmt::Write::write_fmt(&mut buf, format_args!("r{}:row{row:?}", step.region.0));
                }
            }
        }
        buf
    };
    let mut collect = |path: &[Step], comp: ComponentId| {
        let instance_path = format_path(path);
        let comp_name = tables
            .components
            .get(comp.index())
            .and_then(|row| tables.string(row.name))
            .unwrap_or("")
            .to_owned();
        let engine_path = physical_path(tables, path);
        let mut seen_keys: std::collections::HashSet<(String, String)> = std::collections::HashSet::new();
        if let (Some(comp_row), Some(bindings)) = (tables.components.get(comp.index()), tables.bindings_of(comp)) {
            let start = comp_row.bindings.start;
            for (offset, row) in bindings.iter().enumerate() {
                let Some(object_name) = names.name(comp, row.object) else {
                    continue;
                };
                let Some(key) = tables.string(row.key) else {
                    continue;
                };
                let Ok(offset_u32) = u32::try_from(offset) else {
                    continue;
                };
                let Some(bid) = start.checked_add(offset_u32).map(BindingId) else {
                    continue;
                };
                let Some(value) = property_for_binding_in(plan, view, engine, instance, path, &engine_path, row.object, offset, bid, key) else {
                    continue;
                };
                seen_keys.insert((object_name.to_owned(), key.to_owned()));
                out.push(LiveProperty {
                    path: instance_path.clone(),
                    component: comp_name.clone(),
                    object: object_name.to_owned(),
                    key: key.to_owned(),
                    value,
                });
            }
        }
        if let (Some(comp_row), Some(elements), Some((_, state))) = (
            tables.components.get(comp.index()),
            tables.elements_of(comp),
            node_at(view, instance, path),
        ) {
            let first_el = tables.elements.partition_point(|el| el.component < comp);
            for (el_idx, _el) in elements.iter().enumerate() {
                let Ok(el_id_raw) = u32::try_from(first_el.saturating_add(el_idx)) else {
                    continue;
                };
                let el_id = ElementId(el_id_raw);
                let first = if let Some(before) = plan.instance_place(el_id) {
                    state.made_with.and_then(|base| base.checked_add(before))
                } else if let Some((arm, before)) = plan.element_place(el_id) {
                    tables.arms.get(arm.index()).and_then(|arm_row| {
                        let region_row = tables.regions.get(arm_row.region.index())?;
                        let offset = usize::try_from(arm_row.region.0.checked_sub(comp_row.regions.start)?).ok()?;
                        let position = arm.0.checked_sub(region_row.arms.start)?;
                        if state.showing.get(offset).copied().flatten() != Some(position) {
                            return None;
                        }
                        state.made.get(offset).copied().flatten()?.checked_add(before)
                    })
                } else {
                    None
                };
                let Some(first) = first else {
                    continue;
                };
                let Some(objs) = tables.element_objects_of(el_id) else {
                    continue;
                };
                for (pos, obj) in objs.iter().enumerate() {
                    if obj.kind != MODEL3D_TYPE_KEY {
                        continue;
                    }
                    let Ok(pos_u64) = u64::try_from(pos) else {
                        continue;
                    };
                    let Some(made_id) = first.checked_add(pos_u64) else {
                        continue;
                    };
                    let Some(CommandValue::Text(name)) =
                        engine.made_property(instance, &engine_path, made_id, COMPONENT_NAME_KEY)
                    else {
                        continue;
                    };
                    let read_bool = |prop_key: u16, default: bool| -> Value {
                        match engine.made_property(instance, &engine_path, made_id, prop_key) {
                            Some(CommandValue::Bool(b)) => Value::Bool(*b),
                            _ => Value::Bool(default),
                        }
                    };
                    let read_num = |prop_key: u16, default: f64| -> Option<Value> {
                        let v = match engine.made_property(instance, &engine_path, made_id, prop_key) {
                            Some(CommandValue::Number(n)) => f64::from(*n),
                            _ => default,
                        };
                        Value::number(v)
                    };
                    for (key_name, val_opt) in [
                        ("yaw", read_num(MODEL3D_YAW_KEY, 0.0)),
                        ("orbit", Some(read_bool(MODEL3D_ORBIT_KEY, false))),
                        ("auto-rotate", read_num(MODEL3D_AUTO_ROTATE_KEY, 0.0)),
                        ("paused", Some(read_bool(MODEL3D_PAUSED_KEY, false))),
                        ("shadow", Some(read_bool(MODEL3D_SHADOW_KEY, false))),
                    ] {
                        let Some(value) = val_opt else {
                            continue;
                        };
                        if seen_keys.insert((name.clone(), key_name.to_owned())) {
                            out.push(LiveProperty {
                                path: instance_path.clone(),
                                component: comp_name.clone(),
                                object: name.clone(),
                                key: key_name.to_owned(),
                                value,
                            });
                        }
                    }
                }
            }
        }
    };
    collect(&[], top_comp);
    if let Some(held) = view.of(instance) {
        let mut slot_comps: Vec<Option<(ComponentId, Option<u32>)>> = Vec::with_capacity(held.nested.len());
        for (idx, entry) in held.nested.iter().enumerate() {
            let parent_slot = entry.parent.and_then(|p| slot_comps.get(p as usize).copied().flatten());
            let resolved = tables.regions.get(entry.step.region.index()).and_then(|region| {
                if region.kind == RegionKind::Children {
                    let (slot_comp, caller) = parent_slot?;
                    let next_slot = caller.and_then(|c| slot_comps.get(c as usize).copied().flatten());
                    Some((slot_comp, next_slot))
                } else {
                    let arm = match entry.step.key {
                        Key::Arm(arm) => region.arms.nth(arm)?,
                        Key::Row(_) => region.arms.nth(0)?,
                    };
                    let arm_row = tables.arms.get(arm.index())?;
                    let Shows::Component { component, .. } = arm_row.shows else {
                        return None;
                    };
                    let next_slot = arm_row.slot.map(|fill| (fill.component, entry.parent));
                    Some((component, next_slot))
                }
            });
            slot_comps.push(resolved.and_then(|(_, slot)| slot));
            let Some((comp, _)) = resolved else {
                continue;
            };
            let mut path = Vec::new();
            let mut cur = Some(idx);
            while let Some(pos) = cur {
                let Some(node) = held.nested.get(pos) else {
                    break;
                };
                path.push(node.step.clone());
                cur = node.parent.map(|p| p as usize);
            }
            path.reverse();
            collect(&path, comp);
        }
    }
    out
}
