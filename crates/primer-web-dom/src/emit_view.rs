//! View & region lowering: reconstructs each `ComponentRow`'s DOM tree from
//! `PRMP` `elements`, `element_objects`, `constants`, `regions`, `arms`,
//! `bindings`, `binding_targets`, `handlers`, `engine_events`, `islands`, and
//! `inputs`.
//!
//! Pure DOM components emit semantic HTML (`div`, `button`, `input`, `select`,
//! `option`, `span`, `p`, `img`, `video`, `svg`) with zero WASM imports. Any
//! `canvas` (`ScriptedDrawable`) element emits an `islandCanvas(...)` lazy
//! WASM mount hook and records itself in `WebDomManifest`.

use std::collections::{BTreeMap, BTreeSet};
use core::fmt::Write as _;

use primer_plan::{
    ArmId, ArmPropFill, BindingId, BindingRow, ComponentId, ComponentRow, ConstantRow, Does, ElementAt,
    ElementId, ElementObjectRow, ElementRow, EngineValue, Fill, HandlerId, HandlerRow, InputRow, IslandRow, ObjectId,
    RegionId, RegionKind, RowId, SceneAsset, Shows, SlotFill, Tables,
    property::{semantics, words},
};

use crate::emit_css::{
    CssEmitter, f32_to_clean_f64, find_asset, find_bool, find_color, find_number, find_text, find_uint,
};
use crate::emit_expr::{BodyScope, EmitCtx, emit_action_body, emit_expr, emit_value};
use crate::json::{css_color, js_number, js_string, sanitize_js_comment};
use crate::keys;
use crate::{ElementSourceAttr, WasmIslandNode, WebDomError};

/// Returns `true` when `objects` represents an explicit `<scroll>` tag (whose
/// inner scroll-content box uses `DISPLAY_FLOW_ROOT = 4`), as opposed to a
/// regular container (`box`, `column`, `row`, `stack`) with `overflow-x` or
/// `overflow-y` set to `"scroll"`/`"auto"` (which keeps its own `display` on
/// the inner scroll-content box so DOM lowering preserves its flex/block class
/// and explicit `scroll` vs `auto` CSS keyword).
pub(crate) fn is_explicit_scroll_element(tables: &Tables, objects: &[ElementObjectRow]) -> bool {
    const DISPLAY_FLOW_ROOT: u32 = 4;
    if !objects.iter().any(|o| o.kind == keys::TYPE_SCROLL_CONSTRAINT) {
        return false;
    }
    objects.iter().any(|o| {
        o.kind == keys::TYPE_LAYOUT_CSS_STYLE
            && o.parent != Some(0)
            && find_uint(object_constants(tables, o), keys::PROP_CSS_DISPLAY)
                == Some(DISPLAY_FLOW_ROOT)
    })
}

/// Validates that every `HandlerRow` attached to a non-island DOM element uses
/// an event kind lowered by `primer-web-dom` (rather than silently dropping
/// gesture handlers such as `swiperight` / `swipeleft` / `swipeup` / `swipedown`).
pub(crate) fn validate_supported_view_handlers(
    tables: &Tables,
    allow_host_features: bool,
    allow_library_widgets: bool,
) -> Result<(), WebDomError> {
    let empty_modals = BTreeSet::new();
    let empty_sources = BTreeMap::new();
    for (idx, comp) in tables.components.iter().enumerate() {
        let comp_id = ComponentId(u32::try_from(idx).unwrap_or(0));
        let comp_idx = ComponentIndex::build(tables, comp_id, comp, &empty_modals, &empty_sources);
        let is_complex_animator = tables
            .motions
            .iter()
            .any(|m| m.component == comp_id && is_complex_state_machine_motion(tables, m));

        for ev_row in &tables.engine_events {
            if ev_row.component != comp_id {
                continue;
            }
            let ev_name = tables.string(ev_row.event).unwrap_or("engine_event");
            let is_element_animation_callback = ev_name.starts_with("animationend ")
                || ev_name.starts_with("animationcue ")
                || ev_name.starts_with("transitionend ");
            if is_element_animation_callback {
                return Err(WebDomError::Unsupported(format!(
                    "engine event `{ev_name}` is not supported on DOM elements in AOT web DOM"
                )));
            }
            if is_complex_animator {
                continue;
            }
            let is_island_target = comp_idx
                .obj_to_el
                .get(&ev_row.object)
                .and_then(|el_id| tables.elements.get(el_id.index()))
                .is_some_and(|el| {
                    detect_canvas_island_object(element_objects(tables, el)).is_some()
                });
            if !is_island_target {
                return Err(WebDomError::Unsupported(format!(
                    "engine event `{ev_name}` is not supported on DOM elements in AOT web DOM"
                )));
            }
        }

        if is_complex_animator {
            let has_exit_haptics = tables.exit_animations.iter().any(|exit| {
                tables
                    .elements
                    .get(exit.element.index())
                    .is_some_and(|el| el.component == comp_id)
                    && {
                    let o_start = exit.objects.start as usize;
                    let o_end = exit.objects.end().unwrap_or(exit.objects.start) as usize;
                    tables
                        .exit_objects
                        .get(o_start..o_end)
                        .is_some_and(|objs| objs.iter().any(|o| o.kind == keys::TYPE_KEYFRAME_HAPTIC))
                }
            });
            if has_exit_haptics {
                return Err(WebDomError::Unsupported(
                    "exit animation haptic tracks inside an animator WASM island are not supported in AOT web DOM"
                        .to_owned(),
                ));
            }
            let has_pres_follow_haptics = tables.follows.iter().any(|follow| {
                follow.component == comp_id
                    && matches!(follow.source, primer_plan::FollowRef::Presentation)
                    && {
                        let p_start = follow.parts.start as usize;
                        let p_end = follow.parts.end().unwrap_or(follow.parts.start) as usize;
                        tables
                            .follow_parts
                            .get(p_start..p_end)
                            .is_some_and(|parts| parts.iter().any(|p| p.kind == keys::TYPE_KEYFRAME_HAPTIC))
                    }
            });
            if has_pres_follow_haptics {
                return Err(WebDomError::Unsupported(
                    "presentation follow haptic tracks inside an animator WASM island are not supported in AOT web DOM"
                        .to_owned(),
                ));
            }
            continue;
        }

        // Fail closed when any DOM haptic track (mount, exit, or presentation follow)
        // targets a canvas island element or a descendant rendered inside one, since
        // `canvasIsland(...)` does not wire DOM haptic track schedules.
        validate_canvas_island_haptic_tracks(tables, comp_id, &comp_idx)?;

        for handler in &tables.handlers {
            if handler.component != comp_id {
                continue;
            }
            let Some(ev_name) = tables.string(handler.event) else {
                continue;
            };
            let Some(&el_id) = comp_idx.obj_to_el.get(&handler.object) else {
                return Err(WebDomError::Unsupported(format!(
                    "event handler `{ev_name}` targets an unsupported object in AOT web DOM"
                )));
            };
            let Some(el) = tables.elements.get(el_id.index()) else {
                continue;
            };
            let objects = element_objects(tables, el);
            if detect_canvas_island_object(objects).is_some() {
                continue;
            }
            let is_library_widget = objects.iter().any(|obj| {
                obj.kind == keys::TYPE_HOST_MODULE
                    && object_constants(tables, obj).iter().any(|c| {
                        c.property == keys::PROP_HOST_MODULE_KIND
                            && c.value
                                == primer_plan::EngineValue::Unsigned(
                                    keys::HOST_MODULE_KIND_LIBRARY_WIDGET,
                                )
                    })
            });
            let supported = if (allow_library_widgets || allow_host_features) && is_library_widget {
                true
            } else if allow_host_features && detect_host_module_tag(tables, objects).is_some() {
                is_host_module_event(ev_name)
                    || is_app_desktop_event(ev_name)
                    || ev_name == primer_plan::TAP_EVENT
            } else if comp_idx.overlay_for_element(el_id).is_some() {
                ev_name == primer_plan::DISMISS_EVENT
                    || ev_name == primer_plan::TAP_EVENT
                    || is_app_desktop_event(ev_name)
            } else if let Some(island) = comp_idx.island_for_element(el_id) {
                is_app_desktop_event(ev_name)
                    || ev_name == primer_plan::BLUR_EVENT
                    || match island.control_kind {
                        IslandRow::CONTROL_INPUT => matches!(
                            ev_name,
                            primer_plan::TAP_EVENT | words::CHANGE | words::SUBMIT
                        ),
                        IslandRow::CONTROL_TOGGLE
                        | IslandRow::CONTROL_SLIDER
                        | IslandRow::CONTROL_SELECT => {
                            matches!(ev_name, primer_plan::TAP_EVENT | words::CHANGE)
                        }
                        IslandRow::CONTROL_BUTTON => ev_name == primer_plan::TAP_EVENT,
                        _ => false,
                    }
            } else if objects.iter().any(|o| {
                o.kind == keys::TYPE_IMAGE
                    || o.kind == keys::TYPE_SHAPE
                    || o.kind == keys::TYPE_POINTS_PATH
            }) {
                is_app_desktop_event(ev_name)
            } else if objects.iter().any(|o| o.kind == keys::TYPE_VIDEO) {
                is_app_desktop_event(ev_name)
                    || matches!(
                        ev_name,
                        words::VIDEO_ENDED
                            | words::VIDEO_PAUSE
                            | words::VIDEO_PLAYING
                            | words::VIDEO_TIMEUPDATE
                            | words::VIDEO_DURATIONCHANGE
                    )
            } else if is_explicit_scroll_element(tables, objects) {
                ev_name == primer_plan::TAP_EVENT
                    || ev_name == words::CHANGE
                    || is_app_desktop_event(ev_name)
            } else {
                ev_name == primer_plan::TAP_EVENT
                    || ev_name == primer_plan::BLUR_EVENT
                    || is_app_desktop_event(ev_name)
            };
            if !supported {
                return Err(WebDomError::Unsupported(format!(
                    "event handler `{ev_name}` is not supported on DOM elements in AOT web DOM"
                )));
            }
        }
    }
    Ok(())
}

/// Returns `true` when `el_id` or any enclosing ancestor (`ElementAt::Under`,
/// `ElementAt::Arm` -> enclosing region's holder element, or `ElementAt::Instance`
/// holder) lowers to a lazy WASM `<canvas>` island (`emit_wasm_canvas_island`).
fn element_is_under_canvas_island(
    tables: &Tables,
    comp_idx: &ComponentIndex<'_>,
    el_id: ElementId,
) -> bool {
    let mut cursor = Some(el_id);
    let mut hops = 0usize;
    while let Some(id) = cursor {
        if hops >= tables.elements.len() {
            break;
        }
        hops = hops.saturating_add(1);
        let Some(el) = tables.elements.get(id.index()) else {
            break;
        };
        if detect_canvas_island_object(element_objects(tables, el)).is_some() {
            return true;
        }
        cursor = match el.at {
            ElementAt::Under { element, .. } => Some(element),
            ElementAt::Arm(arm_id) => tables
                .arms
                .get(arm_id.index())
                .and_then(|arm| tables.regions.get(arm.region.index()))
                .and_then(|region| {
                    (region.object != ObjectId(0))
                        .then(|| comp_idx.obj_to_el.get(&region.object).copied())
                        .flatten()
                }),
            ElementAt::Instance { holder, .. } => (holder != ObjectId(0))
                .then(|| comp_idx.obj_to_el.get(&holder).copied())
                .flatten(),
        };
    }
    false
}

/// Fails closed when a component's DOM haptic tracks (mount, exit, or
/// `-primer-presentation` follow) target a canvas-island element or descendant
/// where `emit_wasm_canvas_island` would otherwise silently drop them.
fn validate_canvas_island_haptic_tracks(
    tables: &Tables,
    comp_id: ComponentId,
    comp_idx: &ComponentIndex<'_>,
) -> Result<(), WebDomError> {
    for exit in &tables.exit_animations {
        if !tables
            .elements
            .get(exit.element.index())
            .is_some_and(|el| el.component == comp_id)
        {
            continue;
        }
        let t_start = exit.targets.start as usize;
        let t_end = exit.targets.end().unwrap_or(exit.targets.start) as usize;
        let o_start = exit.objects.start as usize;
        let o_end = exit.objects.end().unwrap_or(exit.objects.start) as usize;
        let (Some(targets), Some(objs)) = (
            tables.exit_targets.get(t_start..t_end),
            tables.exit_objects.get(o_start..o_end),
        ) else {
            continue;
        };
        let mut current_slot: Option<u32> = None;
        for obj in objs {
            let c_start = obj.constants.start as usize;
            let c_end = obj.constants.end().unwrap_or(obj.constants.start) as usize;
            let consts = tables.exit_constants.get(c_start..c_end).unwrap_or(&[]);
            match obj.kind {
                keys::TYPE_KEYED_OBJECT => {
                    current_slot = find_uint(consts, keys::PROP_KEYED_OBJECT_ID);
                }
                keys::TYPE_KEYFRAME_HAPTIC => {
                    if let Some(slot) = current_slot
                        && let Some(target) = targets.get(slot as usize)
                        && element_is_under_canvas_island(tables, comp_idx, target.element)
                    {
                        return Err(WebDomError::Unsupported(
                            "exit animation haptic tracks on canvas island elements are not supported in AOT web DOM"
                                .to_owned(),
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    for follow in &tables.follows {
        if follow.component != comp_id || !matches!(follow.source, primer_plan::FollowRef::Presentation) {
            continue;
        }
        let t_start = follow.targets.start as usize;
        let t_end = follow.targets.end().unwrap_or(follow.targets.start) as usize;
        let p_start = follow.parts.start as usize;
        let p_end = follow.parts.end().unwrap_or(follow.parts.start) as usize;
        let (Some(targets), Some(parts)) = (
            tables.follow_targets.get(t_start..t_end),
            tables.follow_parts.get(p_start..p_end),
        ) else {
            continue;
        };
        let mut current_slot: Option<u32> = None;
        for part in parts {
            let c_start = part.constants.start as usize;
            let c_end = part.constants.end().unwrap_or(part.constants.start) as usize;
            let consts = tables.follow_constants.get(c_start..c_end).unwrap_or(&[]);
            match part.kind {
                keys::TYPE_LINEAR_ANIMATION => current_slot = None,
                keys::TYPE_KEYED_OBJECT => {
                    current_slot = find_uint(consts, keys::PROP_KEYED_OBJECT_ID);
                }
                keys::TYPE_KEYFRAME_HAPTIC => {
                    if let Some(slot) = current_slot
                        && let Some(target) = targets.get(slot as usize)
                        && let primer_plan::FollowRef::Made { element, .. } = target.target
                        && element_is_under_canvas_island(tables, comp_idx, element)
                    {
                        return Err(WebDomError::Unsupported(
                            "presentation follow haptic tracks on canvas island elements are not supported in AOT web DOM"
                                .to_owned(),
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    for motion in &tables.motions {
        if motion.component != comp_id || is_complex_state_machine_motion(tables, motion) {
            continue;
        }
        let t_start = motion.targets.start as usize;
        let t_end = motion.targets.end().unwrap_or(motion.targets.start) as usize;
        let p_start = motion.parts.start as usize;
        let p_end = motion.parts.end().unwrap_or(motion.parts.start) as usize;
        let (Some(targets), Some(parts)) = (
            tables.motion_targets.get(t_start..t_end),
            tables.motion_parts.get(p_start..p_end),
        ) else {
            continue;
        };
        let mut current_slot: Option<u32> = None;
        for part in parts {
            let c_start = part.constants.start as usize;
            let c_end = part.constants.end().unwrap_or(part.constants.start) as usize;
            let consts = tables.motion_constants.get(c_start..c_end).unwrap_or(&[]);
            match part.kind {
                keys::TYPE_LINEAR_ANIMATION => current_slot = None,
                keys::TYPE_KEYED_OBJECT => {
                    current_slot = find_uint(consts, keys::PROP_KEYED_OBJECT_ID);
                }
                keys::TYPE_KEYFRAME_HAPTIC => {
                    if let Some(slot) = current_slot
                        && let Some(target) = targets.get(slot as usize)
                        && let primer_plan::MotionTarget::Made { element, .. } = target.target
                        && element_is_under_canvas_island(tables, comp_idx, element)
                    {
                        return Err(WebDomError::Unsupported(
                            "haptic animation tracks on canvas island elements are not supported in AOT web DOM"
                                .to_owned(),
                        ));
                    }
                }
                _ => {}
            }
        }
    }

    Ok(())
}

/// Tracks manifest metadata discovered while lowering component views.
#[derive(Default)]
pub struct ViewManifestCollector {
    pub wasm_island_nodes: Vec<WasmIslandNode>,
    pub assets: BTreeSet<String>,
}

/// Emits JS component factory functions (`Comp_0`, `Comp_1`, ...) for every
/// component in `tables.components`.
pub fn emit_components(
    tables: &Tables,
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
    element_sources: &BTreeMap<(u32, u32), ElementSourceAttr>,
) -> String {
    // Collect modal command targets (`commandfor` with `command="show-modal" | "close"`)
    // per component first so local instance-scoped overlays never leak into
    // unrelated components that happen to share the same `id=`. Only unresolved
    // cross-component references are propagated globally.
    let mut comp_local_ids: Vec<BTreeSet<&str>> = vec![BTreeSet::new(); tables.components.len()];
    let mut comp_modal_refs: Vec<BTreeSet<&str>> = vec![BTreeSet::new(); tables.components.len()];
    for el in &tables.elements {
        let c_idx = el.component.index();
        let objs = element_objects(tables, el);
        if let Some(root) = objs.first()
            && let Some(name) = find_text(tables, object_constants(tables, root), keys::PROP_COMPONENT_NAME)
            && !name.is_empty()
            && let Some(ids) = comp_local_ids.get_mut(c_idx)
        {
            ids.insert(name);
        }
        let css_consts = layout_css_consts(tables, objs);
        if let Some(target) = find_text(tables, css_consts, keys::PROP_COMMAND_FOR)
            && matches!(
                find_text(tables, css_consts, keys::PROP_COMMAND_NAME),
                Some("show-modal" | "close")
            )
            && let Some(refs) = comp_modal_refs.get_mut(c_idx)
        {
            refs.insert(target);
        }
    }
    let mut plan_modal_targets: BTreeSet<&str> = BTreeSet::new();
    for (local_ids, modal_refs) in comp_local_ids.iter().zip(&comp_modal_refs) {
        for &target in modal_refs {
            if !local_ids.contains(target) {
                plan_modal_targets.insert(target);
            }
        }
    }
    let mut out = String::new();
    for (idx, comp) in tables.components.iter().enumerate() {
        let comp_id = ComponentId(u32::try_from(idx).unwrap_or(0));
        emit_component(
            tables,
            comp_id,
            comp,
            &plan_modal_targets,
            element_sources,
            css,
            collector,
            ctx,
            &mut out,
        );
    }
    out
}

/// Emits a `Fill` expression for route/stack props in root scope.
pub fn emit_fill_expr(tables: &Tables, fill: Fill, is_stack_entry: bool, ctx: &mut EmitCtx) -> String {
    match fill {
        Fill::Value(code) => {
            let expr = emit_expr(tables, code, BodyScope::RootExpr, ctx);
            if is_stack_entry {
                format!("() => {{ const params = [entrySig()]; return {expr}; }}")
            } else {
                format!("() => ({expr})")
            }
        }
        Fill::Action { action, leading } => {
            let mut lead: Vec<String> = Vec::new();
            for data_id in leading.iter() {
                if let Some(val) = tables.data.get(data_id.index()) {
                    lead.push(emit_value(val, ctx));
                }
            }
            let a_idx = action.index();
            if lead.is_empty() {
                format!("(...a) => actions[{a_idx}](...a)")
            } else {
                format!("(...a) => actions[{a_idx}]({}, ...a)", lead.join(", "))
            }
        }
    }
}

struct ComponentIndex<'a> {
    comp_id: ComponentId,
    comp_name: &'a str,
    /// Per-component 0-based element ordinal matching `primer_map::ElementKey::element`.
    el_ordinals: BTreeMap<ElementId, u32>,
    /// Optional caller-supplied source attribution metadata keyed by `(comp_id.0, ordinal)`.
    element_sources: &'a BTreeMap<(u32, u32), ElementSourceAttr>,
    /// `ObjectId` -> `ElementId` owning it.
    obj_to_el: BTreeMap<ObjectId, ElementId>,
    /// `ElementId` -> all `ObjectId`s carried by its `ElementObjectRow`s.
    el_objects_ids: BTreeMap<ElementId, Vec<ObjectId>>,
    /// Direct child elements under `ElementId`.
    el_children: BTreeMap<ElementId, Vec<ElementId>>,
    /// Top-level `ElementAt::Instance` elements of this component (`(after, order, el_id)`).
    root_elements: Vec<(Option<ObjectId>, u32, ElementId)>,
    /// Elements anchored at a created arm (`ElementAt::Arm`).
    arm_elements: BTreeMap<ArmId, Vec<ElementId>>,
    /// Regions held at component root (`region.object == ObjectId(0)`): `(after, order, region_id)`.
    root_regions: Vec<(Option<ObjectId>, u32, RegionId)>,
    /// Regions held under a made element (`ElementId`): `(after, order, region_id)`.
    el_regions: BTreeMap<ElementId, Vec<(Option<ObjectId>, u32, RegionId)>>,
    /// Bindings indexed by `(ElementId, pos, property)` from `binding_targets`.
    target_bindings: BTreeMap<(ElementId, u32, u16), BindingId>,
    /// Bindings indexed by `ObjectId`.
    obj_bindings: BTreeMap<ObjectId, Vec<BindingId>>,
    /// Handlers indexed by `ObjectId`.
    obj_handlers: BTreeMap<ObjectId, Vec<HandlerId>>,
    /// Islands indexed by `ObjectId`.
    obj_islands: BTreeMap<ObjectId, &'a IslandRow>,
    /// Script/animator inputs indexed by `ObjectId`.
    obj_inputs: BTreeMap<ObjectId, Vec<&'a InputRow>>,
    /// Precomputed visual presentation follow metadata indexed by `(ElementId, axis)`
    /// (`FOLLOW_AXIS_PRESENTATION` or `FOLLOW_AXIS_PRESENTATION_COVER`) ->
    /// list of `(kf_name, range_start, range_end)` in follow-table order.
    pres_follows: BTreeMap<(ElementId, u32), Vec<(String, f32, f32)>>,
    /// Element `id`s both defined and referenced by `popovertarget`/`commandfor`
    /// inside this component (instance-scoped so sibling component instances do
    /// not collide in the DOM).
    scoped_overlay_ids: BTreeSet<&'a str>,
    /// Element `id`s inside this component targeted by `command="show-modal"` or
    /// `command="close"` (either locally or from another component in the plan),
    /// emitted as native `<dialog>` elements.
    modal_target_ids: BTreeSet<&'a str>,
    /// Unique dashed anchor names declared inside this component (each gets a
    /// per-instance runtime CSS anchor token via `rt.anchorId("--name")`).
    component_anchors: Vec<&'a str>,
    /// Anchor element -> index into `component_anchors`.
    el_anchor: BTreeMap<ElementId, usize>,
    /// Overlay element -> `(OverlayRow, anchor index into component_anchors)`.
    el_overlay: BTreeMap<ElementId, (&'a primer_plan::OverlayRow, usize)>,
}

impl<'a> ComponentIndex<'a> {
    fn build(
        tables: &'a Tables,
        comp_id: ComponentId,
        comp: &'a ComponentRow,
        plan_modal_targets: &BTreeSet<&'a str>,
        element_sources: &'a BTreeMap<(u32, u32), ElementSourceAttr>,
    ) -> Self {
        let comp_name = tables.string(comp.name).unwrap_or("Component");
        let mut idx = Self {
            comp_id,
            comp_name,
            el_ordinals: BTreeMap::new(),
            element_sources,
            obj_to_el: BTreeMap::new(),
            el_objects_ids: BTreeMap::new(),
            el_children: BTreeMap::new(),
            root_elements: Vec::new(),
            arm_elements: BTreeMap::new(),
            root_regions: Vec::new(),
            el_regions: BTreeMap::new(),
            target_bindings: BTreeMap::new(),
            obj_bindings: BTreeMap::new(),
            obj_handlers: BTreeMap::new(),
            obj_islands: BTreeMap::new(),
            obj_inputs: BTreeMap::new(),
            pres_follows: BTreeMap::new(),
            scoped_overlay_ids: BTreeSet::new(),
            modal_target_ids: BTreeSet::new(),
            component_anchors: Vec::new(),
            el_anchor: BTreeMap::new(),
            el_overlay: BTreeMap::new(),
        };

        let mut local_ids: BTreeSet<&'a str> = BTreeSet::new();
        let mut overlay_refs: BTreeSet<&'a str> = BTreeSet::new();
        let mut local_modal_refs: BTreeSet<&'a str> = BTreeSet::new();
        let mut comp_element_ordinal: u32 = 0;

        for (e_i, el) in tables.elements.iter().enumerate() {
            if el.component != comp_id {
                continue;
            }
            let el_id = ElementId(u32::try_from(e_i).unwrap_or(0));
            idx.el_ordinals.insert(el_id, comp_element_ordinal);
            comp_element_ordinal = comp_element_ordinal.saturating_add(1);
            let objs = element_objects(tables, el);
            if let Some(root) = objs.first() {
                if let Some(name) = find_text(tables, object_constants(tables, root), keys::PROP_COMPONENT_NAME) {
                    if !name.is_empty() {
                        local_ids.insert(name);
                    }
                }
            }
            let css_consts = layout_css_consts(tables, objs);
            if let Some(target) = find_text(tables, css_consts, keys::PROP_POPOVER_TARGET) {
                overlay_refs.insert(target);
            }
            if let Some(target) = find_text(tables, css_consts, keys::PROP_COMMAND_FOR) {
                overlay_refs.insert(target);
                if matches!(
                    find_text(tables, css_consts, keys::PROP_COMMAND_NAME),
                    Some("show-modal" | "close")
                ) {
                    local_modal_refs.insert(target);
                }
            }
            let mut owned_ids = Vec::new();
            for obj in objs {
                if let Some(oid) = obj.object {
                    idx.obj_to_el.insert(oid, el_id);
                    owned_ids.push(oid);
                }
            }
            idx.el_objects_ids.insert(el_id, owned_ids);

            match el.at {
                ElementAt::Instance { seat, .. } => {
                    idx.root_elements.push((seat.after, seat.order, el_id));
                }
                ElementAt::Under { element: parent, .. } => {
                    idx.el_children.entry(parent).or_default().push(el_id);
                }
                ElementAt::Arm(arm_id) => {
                    idx.arm_elements.entry(arm_id).or_default().push(el_id);
                }
            }
        }
        for id in local_ids {
            if overlay_refs.contains(id) {
                idx.scoped_overlay_ids.insert(id);
            }
            if local_modal_refs.contains(id) || plan_modal_targets.contains(id) {
                idx.modal_target_ids.insert(id);
            }
        }
        idx.root_elements.sort_by_key(|(_, order, el_id)| (*order, el_id.0));

        for region_id in comp.regions.iter() {
            let Some(region) = tables.regions.get(region_id.index()) else {
                continue;
            };
            let after = region.seat.and_then(|s| s.after);
            let order = region.seat.map_or(u32::MAX, |s| s.order);
            if region.object == ObjectId(0) {
                idx.root_regions.push((after, order, region_id));
            } else if let Some(&holder_el) = idx.obj_to_el.get(&region.object) {
                idx.el_regions.entry(holder_el).or_default().push((after, order, region_id));
            } else {
                idx.root_regions.push((after, order, region_id));
            }
        }
        idx.root_regions.sort_by_key(|(_, order, rid)| (*order, rid.0));
        for list in idx.el_regions.values_mut() {
            list.sort_by_key(|(_, order, rid)| (*order, rid.0));
        }

        for binding_id in comp.bindings.iter() {
            if let Some(row) = tables.bindings.get(binding_id.index()) {
                idx.obj_bindings.entry(row.object).or_default().push(binding_id);
            }
        }
        for target in &tables.binding_targets {
            if tables
                .bindings
                .get(target.binding.index())
                .is_some_and(|b| b.component == comp_id)
            {
                idx.target_bindings
                    .insert((target.element, target.position, target.property), target.binding);
            }
        }

        for (h_i, handler) in tables.handlers.iter().enumerate() {
            if handler.component == comp_id {
                idx.obj_handlers
                    .entry(handler.object)
                    .or_default()
                    .push(HandlerId(u32::try_from(h_i).unwrap_or(0)));
            }
        }

        for island in &tables.islands {
            if island.component == comp_id {
                idx.obj_islands.insert(island.object, island);
            }
        }

        for input_id in comp.inputs.iter() {
            if let Some(input) = tables.inputs.get(input_id.index()) {
                idx.obj_inputs.entry(input.object).or_default().push(input);
            }
        }

        for (follow_idx, row) in tables.follows.iter().enumerate() {
            if row.component != comp_id || !matches!(row.source, primer_plan::FollowRef::Presentation) {
                continue;
            }
            let t_start = row.targets.start as usize;
            let t_end = row.targets.end().unwrap_or(row.targets.start) as usize;
            let p_start = row.parts.start as usize;
            let p_end = row.parts.end().unwrap_or(row.parts.start) as usize;
            let (Some(targets), Some(parts)) = (
                tables.follow_targets.get(t_start..t_end),
                tables.follow_parts.get(p_start..p_end),
            ) else {
                continue;
            };
            let mut axis = keys::FOLLOW_AXIS_PRESENTATION;
            let mut range_start = 0.0_f32;
            let mut range_end = 1.0_f32;
            let mut visual_elements: BTreeSet<ElementId> = BTreeSet::new();
            let mut current_slot: Option<u32> = None;
            let mut current_prop_is_css = false;
            let mut current_is_aux = false;
            for part in parts {
                let c_start = part.constants.start as usize;
                let c_end = part.constants.end().unwrap_or(part.constants.start) as usize;
                let consts = tables.follow_constants.get(c_start..c_end).unwrap_or(&[]);
                match part.kind {
                    keys::TYPE_LINEAR_ANIMATION => {
                        current_slot = None;
                        current_prop_is_css = false;
                        let anim_name = find_text(tables, consts, keys::PROP_ANIMATION_NAME).unwrap_or("");
                        current_is_aux = anim_name == "motion.still"
                            || anim_name.ends_with(".wait")
                            || anim_name.ends_with(".rest");
                    }
                    keys::TYPE_ANIMATION_FOLLOW => {
                        if let Some(a) = find_uint(consts, keys::PROP_FOLLOW_AXIS) {
                            axis = a;
                        }
                        if let Some(s) = find_number(consts, keys::PROP_FOLLOW_RANGE_START) {
                            range_start = s;
                        }
                        if let Some(e) = find_number(consts, keys::PROP_FOLLOW_RANGE_END) {
                            range_end = e;
                        }
                    }
                    keys::TYPE_KEYED_OBJECT => {
                        current_slot = find_uint(consts, keys::PROP_KEYED_OBJECT_ID);
                        current_prop_is_css = false;
                    }
                    keys::TYPE_KEYED_PROPERTY => {
                        current_prop_is_css = current_slot.is_some()
                            && find_uint(consts, keys::PROP_KEYED_PROPERTY_KEY)
                                .and_then(|k| keys::css_property_for_key(k as u16))
                                .is_some();
                    }
                    keys::TYPE_KEYFRAME_DOUBLE | keys::TYPE_KEYFRAME_COLOR if current_prop_is_css && !current_is_aux => {
                        if let Some(slot) = current_slot
                            && let Some(target) = targets.get(slot as usize)
                            && let primer_plan::FollowRef::Made { element, .. } = target.target
                        {
                            visual_elements.insert(element);
                        }
                    }
                    _ => {}
                }
            }
            let multi_element = visual_elements.len() > 1;
            for element in visual_elements {
                let kf_name = if multi_element {
                    format!("pr-kf-f{follow_idx}-e{}", element.index())
                } else {
                    format!("pr-kf-f{follow_idx}")
                };
                idx.pres_follows
                    .entry((element, axis))
                    .or_default()
                    .push((kf_name, range_start, range_end));
            }
        }

        let mut anchor_obj_to_idx: BTreeMap<ObjectId, usize> = BTreeMap::new();
        for anc in &tables.anchors {
            if anc.component != comp_id {
                continue;
            }
            let Some(name) = tables.string(anc.name) else {
                continue;
            };
            let k = if let Some(pos) = idx.component_anchors.iter().position(|&n| n == name) {
                pos
            } else {
                let pos = idx.component_anchors.len();
                idx.component_anchors.push(name);
                pos
            };
            anchor_obj_to_idx.insert(anc.object, k);
            if let Some(&el_id) = idx.obj_to_el.get(&anc.object) {
                idx.el_anchor.insert(el_id, k);
            }
        }
        for ov in &tables.overlays {
            if ov.component != comp_id {
                continue;
            }
            if let Some(&el_id) = idx.obj_to_el.get(&ov.object)
                && let Some(&anc_k) = anchor_obj_to_idx.get(&ov.anchor)
            {
                idx.el_overlay.insert(el_id, (ov, anc_k));
            }
        }

        idx
    }

    fn anchor_var_for_element(&self, el_id: ElementId) -> Option<String> {
        self.el_anchor.get(&el_id).map(|k| format!("_anc_{k}"))
    }

    fn overlay_for_element(&self, el_id: ElementId) -> Option<(&'a primer_plan::OverlayRow, String)> {
        self.el_overlay
            .get(&el_id)
            .map(|(ov, k)| (*ov, format!("_anc_{k}")))
    }

    fn bindings_for_element(&self, el_id: ElementId) -> Vec<BindingId> {
        let mut out = Vec::new();
        if let Some(oids) = self.el_objects_ids.get(&el_id) {
            for oid in oids {
                if let Some(list) = self.obj_bindings.get(oid) {
                    out.extend(list.iter().copied());
                }
            }
        }
        out
    }

    fn handlers_for_element(&self, el_id: ElementId) -> Vec<HandlerId> {
        let mut out = Vec::new();
        if let Some(oids) = self.el_objects_ids.get(&el_id) {
            for oid in oids {
                if let Some(list) = self.obj_handlers.get(oid) {
                    out.extend(list.iter().copied());
                }
            }
        }
        out
    }

    fn island_for_element(&self, el_id: ElementId) -> Option<&'a IslandRow> {
        self.el_objects_ids
            .get(&el_id)?
            .iter()
            .find_map(|oid| self.obj_islands.get(oid).copied())
    }

    fn inputs_for_element(&self, el_id: ElementId) -> Vec<&'a InputRow> {
        let mut out = Vec::new();
        if let Some(oids) = self.el_objects_ids.get(&el_id) {
            for oid in oids {
                if let Some(list) = self.obj_inputs.get(oid) {
                    out.extend(list.iter().copied());
                }
            }
        }
        out
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_component(
    tables: &Tables,
    comp_id: ComponentId,
    comp: &ComponentRow,
    plan_modal_targets: &BTreeSet<&str>,
    element_sources: &BTreeMap<(u32, u32), ElementSourceAttr>,
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
    out: &mut String,
) {
    let idx = ComponentIndex::build(tables, comp_id, comp, plan_modal_targets, element_sources);
    let c_num = comp_id.index();
    if !idx.scoped_overlay_ids.is_empty() {
        let _ = writeln!(out, "let _ovSeq_{c_num} = 0;");
    }
    let _ = writeln!(out, "function Comp_{c_num}(props, slotFill) {{");
    let _ = writeln!(out, "  // Component: {}", sanitize_js_comment(idx.comp_name));
    if !idx.scoped_overlay_ids.is_empty() {
        let _ = writeln!(
            out,
            "  const _ovSfx = \"-c{c_num}-\" + (++_ovSeq_{c_num});"
        );
    }
    for (k, anchor_name) in idx.component_anchors.iter().enumerate() {
        let anc_sym = ctx.use_rt("anchorId");
        let _ = writeln!(out, "  const _anc_{k} = {anc_sym}({});", js_string(anchor_name));
    }

    // Component own slots (`OwnSlotRow`)
    out.push_str("  const own = [\n");
    for own_id in comp.slots.iter() {
        if let Some(row) = tables.component_slots.get(own_id.index()) {
            let start = emit_expr(tables, row.start, BodyScope::ComponentExpr, ctx);
            let sig_sym = ctx.use_rt("sig");
            let _ = writeln!(out, "    {sig_sym}({start}),");
        }
    }
    out.push_str("  ];\n");

    // Component own actions (`ComponentActionRow`)
    out.push_str("  const ownActions = [\n");
    for act_id in comp.actions.iter() {
        if let Some(row) = tables.component_actions.get(act_id.index()) {
            let body = emit_action_body(tables, row.body, BodyScope::ComponentAction, ctx);
            let act_sym = ctx.use_rt("act");
            let _ = writeln!(out, "    (...params) => {act_sym}((tx) => {{\n{body}    }}, now()),");
        }
    }
    out.push_str("  ];\n");
    out.push_str("  const fireTrigger = (_obj, _trig) => {};\n");

    // Complex `animator` state machines (multi-layer, blended, cross-faded, or
    // exit-time synchronized) cannot lower cleanly to discrete CSS/WAAPI and
    // mount as a lazy WASM `<canvas>` island.
    if let Some(animator_js) = emit_complex_animator_island(tables, comp_id, &idx, css, collector, ctx) {
        let _ = writeln!(out, "  return {animator_js};");
        out.push_str("}\n");
        return;
    }

    // Build top-level child list respecting `seat.after` grouping and `seat.order`.
    let root_static: Vec<ElementId> = idx.root_elements.iter().map(|(_, _, el_id)| *el_id).collect();
    let ordered_top = order_elements_and_regions(&idx, &root_static, &idx.root_regions);

    let mut rendered: Vec<String> = Vec::new();
    for item in ordered_top {
        match item {
            ChildItem::Element(el_id) => rendered.push(emit_element(tables, &idx, el_id, css, collector, ctx)),
            ChildItem::Region(reg_id) => rendered.push(emit_region(tables, &idx, reg_id, css, collector, ctx)),
        }
    }

    if rendered.is_empty() {
        out.push_str("  return document.createDocumentFragment();\n");
    } else if rendered.len() == 1 {
        if let Some(first) = rendered.first() {
            let _ = writeln!(out, "  return {first};");
        }
    } else {
        let _ = writeln!(out, "  return [{}];", rendered.join(", "));
    }

    out.push_str("}\n");
}

fn emit_region(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    region_id: RegionId,
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let Some(region) = tables.regions.get(region_id.index()) else {
        return "null".to_owned();
    };
    let arm_ids: Vec<ArmId> = region.arms.iter().collect();

    match region.kind {
        RegionKind::If => {
            let cond = region
                .subject
                .map(|c| emit_expr(tables, c, BodyScope::ComponentExpr, ctx))
                .unwrap_or_else(|| "false".to_owned());
            let then_arm = arm_ids
                .first()
                .map(|&a| emit_arm(tables, idx, a, false, css, collector, ctx))
                .unwrap_or_else(|| "null".to_owned());
            let when_sym = ctx.use_rt("when");
            if let Some(&else_id) = arm_ids.get(1) {
                let else_arm = emit_arm(tables, idx, else_id, false, css, collector, ctx);
                format!("{when_sym}(() => Boolean({cond}), () => {then_arm}, () => {else_arm})")
            } else {
                format!("{when_sym}(() => Boolean({cond}), () => {then_arm})")
            }
        }
        RegionKind::Hidden => {
            let cond = region
                .subject
                .map(|c| emit_expr(tables, c, BodyScope::ComponentExpr, ctx))
                .unwrap_or_else(|| "false".to_owned());
            let then_arm = arm_ids
                .first()
                .map(|&a| emit_arm(tables, idx, a, false, css, collector, ctx))
                .unwrap_or_else(|| "null".to_owned());
            let hid_sym = ctx.use_rt("hidden");
            if let Some(&else_id) = arm_ids.get(1) {
                let else_arm = emit_arm(tables, idx, else_id, false, css, collector, ctx);
                format!("{hid_sym}(() => Boolean({cond}), () => {then_arm}, () => {else_arm})")
            } else {
                format!("{hid_sym}(() => Boolean({cond}), () => {then_arm})")
            }
        }
        RegionKind::Match => {
            let subj = region
                .subject
                .map(|c| emit_expr(tables, c, BodyScope::ComponentExpr, ctx))
                .unwrap_or_else(|| "-1".to_owned());
            let arms: Vec<String> = arm_ids
                .iter()
                .map(|&a| format!("() => {}", emit_arm(tables, idx, a, false, css, collector, ctx)))
                .collect();
            let match_sym = ctx.use_rt("matchArm");
            format!("{match_sym}(() => ({subj}), [{}])", arms.join(", "))
        }
        RegionKind::For => {
            let list_expr = region
                .subject
                .map(|c| emit_expr(tables, c, BodyScope::ComponentExpr, ctx))
                .unwrap_or_else(|| "[]".to_owned());
            let key_expr = region
                .key
                .map(|c| emit_expr(tables, c, BodyScope::ComponentExpr, ctx))
                .unwrap_or_else(|| "params[0]".to_owned());
            let row_body = arm_ids
                .first()
                .map(|&a| emit_arm(tables, idx, a, true, css, collector, ctx))
                .unwrap_or_else(|| "null".to_owned());
            let each_sym = ctx.use_rt("each");
            format!(
                "{each_sym}(() => ({list_expr}), (_item) => {{ const params = [_item]; return {key_expr}; }}, (_itemSig, _indexSig) => {row_body})"
            )
        }
        RegionKind::Use => arm_ids
            .first()
            .map(|&a| emit_arm(tables, idx, a, false, css, collector, ctx))
            .unwrap_or_else(|| "null".to_owned()),
        RegionKind::Children => {
            let slot_sym = ctx.use_rt("slot");
            if let Some(subj) = region.subject {
                let cond = emit_expr(tables, subj, BodyScope::ComponentExpr, ctx);
                format!("{slot_sym}(() => Boolean({cond}), slotFill)")
            } else {
                format!("{slot_sym}(null, slotFill)")
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_arm(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    arm_id: ArmId,
    in_for: bool,
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let Some(arm) = tables.arms.get(arm_id.index()) else {
        return "null".to_owned();
    };
    match arm.shows {
        Shows::Object(_) => {
            let els = idx.arm_elements.get(&arm_id).cloned().unwrap_or_default();
            if els.is_empty() {
                "null".to_owned()
            } else if els.len() == 1 {
                els.first()
                    .map(|&e| emit_element(tables, idx, e, css, collector, ctx))
                    .unwrap_or_else(|| "null".to_owned())
            } else {
                let parts: Vec<String> = els
                    .into_iter()
                    .map(|e| emit_element(tables, idx, e, css, collector, ctx))
                    .collect();
                format!("[{}]", parts.join(", "))
            }
        }
        Shows::Component { component, props } => {
            emit_component_use(tables, component, props, arm.slot, in_for, ctx)
        }
    }
}

fn emit_component_use(
    tables: &Tables,
    target_comp: ComponentId,
    props_range: primer_plan::Rows<primer_plan::ArmPropId>,
    slot_fill: Option<SlotFill>,
    in_for: bool,
    ctx: &mut EmitCtx,
) -> String {
    let mut prop_exprs: Vec<String> = Vec::new();
    for ap_id in props_range.iter() {
        let Some(ap) = tables.arm_props.get(ap_id.index()) else {
            continue;
        };
        match ap.fill {
            ArmPropFill::Value(code) => {
                let expr = emit_expr(tables, code, BodyScope::ComponentExpr, ctx);
                if in_for {
                    prop_exprs.push(format!(
                        "() => {{ const params = [_itemSig(), _indexSig()]; return {expr}; }}"
                    ));
                } else {
                    prop_exprs.push(format!("() => ({expr})"));
                }
            }
            ArmPropFill::Action { does, values } => {
                let mut handed_exprs: Vec<String> = Vec::new();
                for h_id in values.iter() {
                    if let Some(hrow) = tables.handed.get(h_id.index()) {
                        handed_exprs.push(emit_expr(tables, hrow.body, BodyScope::ComponentExpr, ctx));
                    }
                }
                let invoke = emit_does_call(does, &handed_exprs, in_for);
                prop_exprs.push(invoke);
            }
        }
    }

    let slot_arg = match slot_fill {
        Some(fill) => {
            let inner = emit_component_use(tables, fill.component, fill.props, None, in_for, ctx);
            format!(", () => {inner}")
        }
        None => String::new(),
    };

    format!("Comp_{}([{}]{slot_arg})", target_comp.index(), prop_exprs.join(", "))
}

fn emit_does_call(does: Does, handed_exprs: &[String], in_for: bool) -> String {
    let target = match does {
        Does::Action(pos) => format!("ownActions[{pos}]"),
        Does::Prop(pos) => format!("props[{pos}]"),
    };
    if handed_exprs.is_empty() {
        format!("(...a) => {target}?.(...a)")
    } else if in_for {
        format!(
            "(...a) => {{ const params = [_itemSig(), _indexSig()]; {target}?.({}, ...a); }}",
            handed_exprs.join(", ")
        )
    } else {
        format!("(...a) => {target}?.({}, ...a)", handed_exprs.join(", "))
    }
}

fn emit_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let Some(el) = tables.elements.get(el_id.index()) else {
        return "null".to_owned();
    };
    let objects = element_objects(tables, el);
    let root_consts = objects
        .first()
        .map(|o| object_constants(tables, o))
        .unwrap_or(&[]);
    let el_name = find_text(tables, root_consts, keys::PROP_COMPONENT_NAME);

    // Filter internal synthetic engine helper elements that map natively in HTML
    // (`__select_trigger`, `__select_menu`, `placeholder` under native `<input>`).
    if matches!(el_name, Some("__select_trigger" | "__select_menu")) {
        return emit_children_only(tables, idx, el_id, css, collector, ctx);
    }

    let bindings = idx.bindings_for_element(el_id);
    let handlers = idx.handlers_for_element(el_id);
    let is_specialized = detect_canvas_island_object(objects).is_some()
        || detect_host_module_tag(tables, objects).is_some()
        || idx.island_for_element(el_id).is_some()
        || idx.overlay_for_element(el_id).is_some()
        || has_binding_key(tables, &bindings, words::CONTROL_OPTION_VALUE)
        || has_binding_key(tables, &bindings, words::CONTROL_OPTION_LABEL)
        || has_binding_key(tables, &bindings, words::CONTROL_PROGRESS_FILL)
        || has_binding_key(tables, &bindings, words::CONTROL_PROGRESS_VALUE)
        || objects.iter().any(|o| {
            matches!(
                o.kind,
                keys::TYPE_IMAGE | keys::TYPE_VIDEO | keys::TYPE_SHAPE | keys::TYPE_POINTS_PATH
            )
        });
    let is_modal_dialog =
        !is_specialized && el_name.is_some_and(|n| idx.modal_target_ids.contains(n));
    let css_class = css.class_for_element_with_options(tables, el_id, &bindings, is_modal_dialog);

    // 1. Lazy WASM <canvas> islands: `canvas` (ScriptedDrawable), `shader`,
    //    `shader-effect`, `shader-paint`, `model3d`, and `text-motion`.
    if let Some((island_kind, target_obj)) = detect_canvas_island_object(objects) {
        let island_js = emit_wasm_canvas_island(
            tables,
            idx,
            el_id,
            objects,
            island_kind,
            target_obj,
            el_name,
            css_class.as_deref(),
            &bindings,
            &handlers,
            collector,
            ctx,
        );
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, island_js, ctx);
    }

    // 1b. Typed host module (`TYPE_HOST_MODULE`, e.g. `<nuxie-canvas>`).
    if let Some(module_tag) = detect_host_module_tag(tables, objects) {
        let mod_js = emit_host_module_element(
            tables,
            idx,
            el_id,
            objects,
            module_tag,
            el_name,
            css_class.as_deref(),
            &bindings,
            &handlers,
            ctx,
        );
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, mod_js, ctx);
    }

    // 1c. Anchored top-layer `overlay` element (`OverlayRow`)
    if let Some((ov, anc_var)) = idx.overlay_for_element(el_id) {
        let ov_js = emit_overlay_element(
            tables,
            idx,
            el_id,
            objects,
            ov,
            &anc_var,
            el_name,
            css_class.as_deref(),
            &bindings,
            &handlers,
            css,
            collector,
            ctx,
        );
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, ov_js, ctx);
    }

    // 2. Native HTML form controls (`IslandRow`)
    if let Some(island) = idx.island_for_element(el_id) {
        let ctrl_js = match island.control_kind {
            IslandRow::CONTROL_INPUT => Some(emit_input_control(
                tables,
                idx,
                el_id,
                objects,
                island,
                el_name,
                css_class.as_deref(),
                &bindings,
                &handlers,
                ctx,
            )),
            IslandRow::CONTROL_TOGGLE => Some(emit_toggle_control(
                tables,
                idx,
                el_id,
                objects,
                el_name,
                css_class.as_deref(),
                &bindings,
                &handlers,
                ctx,
            )),
            IslandRow::CONTROL_SLIDER => Some(emit_slider_control(
                tables,
                idx,
                el_id,
                objects,
                el_name,
                css_class.as_deref(),
                &bindings,
                &handlers,
                ctx,
            )),
            IslandRow::CONTROL_SELECT => Some(emit_select_control(
                tables,
                idx,
                el_id,
                objects,
                el_name,
                css_class.as_deref(),
                &bindings,
                &handlers,
                css,
                collector,
                ctx,
            )),
            IslandRow::CONTROL_BUTTON => Some(emit_button_element(
                tables,
                idx,
                el_id,
                objects,
                el_name,
                css_class.as_deref(),
                &bindings,
                &handlers,
                css,
                collector,
                ctx,
            )),
            _ => None,
        };
        if let Some(expr) = ctrl_js {
            return maybe_wrap_app_wrappers(tables, idx, el_id, objects, expr, ctx);
        }
    }

    // 3. `<option>` element inside a `select`
    if has_binding_key(tables, &bindings, words::CONTROL_OPTION_VALUE)
        || has_binding_key(tables, &bindings, words::CONTROL_OPTION_LABEL)
    {
        let expr = emit_option_element(tables, idx, el_id, objects, el_name, &bindings, &handlers, ctx);
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, expr, ctx);
    }

    // 3b. `<progress>` element (`CONTROL_PROGRESS_FILL` / `CONTROL_PROGRESS_VALUE`)
    if has_binding_key(tables, &bindings, words::CONTROL_PROGRESS_FILL)
        || has_binding_key(tables, &bindings, words::CONTROL_PROGRESS_VALUE)
    {
        let expr = emit_progress_element(tables, idx, el_id, objects, el_name, css_class.as_deref(), &bindings, &handlers, ctx);
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, expr, ctx);
    }

    // 4. `<img>` element (`ImageBase`)
    if let Some(img_obj) = objects.iter().find(|o| o.kind == keys::TYPE_IMAGE) {
        let expr = emit_image_element(
            tables,
            idx,
            el_id,
            objects,
            img_obj,
            el_name,
            css_class.as_deref(),
            &bindings,
            &handlers,
            collector,
            ctx,
        );
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, expr, ctx);
    }

    // 5. `<video>` element (`VideoBase`)
    if let Some(vid_obj) = objects.iter().find(|o| o.kind == keys::TYPE_VIDEO) {
        let expr = emit_video_element(
            tables,
            idx,
            el_id,
            objects,
            vid_obj,
            el_name,
            css_class.as_deref(),
            &bindings,
            &handlers,
            collector,
            ctx,
        );
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, expr, ctx);
    }

    // 6. Inline `<svg>` element (`ShapeBase` / `PointsPathBase`)
    if objects.iter().any(|o| o.kind == keys::TYPE_SHAPE || o.kind == keys::TYPE_POINTS_PATH) {
        let expr = emit_svg_element(
            tables,
            idx,
            el_id,
            objects,
            el_name,
            css_class.as_deref(),
            &bindings,
            &handlers,
            ctx,
        );
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, expr, ctx);
    }

    // 7. Interactive `<button>` (any element with a `tap` handler, `ROLE_BUTTON`,
    //    or native HTML popover/command invoker attributes), unless targeted as a modal `<dialog>`.
    let has_tap = handlers
        .iter()
        .any(|h| tables.handlers.get(h.index()).and_then(|r| tables.string(r.event)) == Some(primer_plan::TAP_EVENT));
    let semantic_role = objects
        .iter()
        .find(|o| o.kind == keys::TYPE_SEMANTIC_DATA)
        .and_then(|o| find_uint(object_constants(tables, o), keys::PROP_SEMANTIC_ROLE));
    if !is_modal_dialog
        && (has_tap
            || semantic_role == Some(semantics::ROLE_BUTTON)
            || has_popover_or_command_trigger(tables, objects))
    {
        let expr = emit_button_element(tables, idx, el_id, objects, el_name, css_class.as_deref(), &bindings, &handlers, css, collector, ctx);
        return maybe_wrap_app_wrappers(tables, idx, el_id, objects, expr, ctx);
    }

    // 8. Semantic text or layout container (`span`/`p`/`div`)
    let child_nodes = collect_element_children(tables, idx, el_id, objects, css, collector, ctx);
    let has_text_obj = objects.iter().any(|o| o.kind == keys::TYPE_TEXT);
    let has_sub_elements = idx.el_children.contains_key(&el_id) || idx.el_regions.contains_key(&el_id);
    let has_scroll = is_explicit_scroll_element(tables, objects);

    let (tag, base_cls) = if is_modal_dialog {
        ("dialog", infer_layout_class(tables, objects, !has_text_obj && !has_sub_elements))
    } else if has_text_obj && !has_sub_elements {
        ("span", "pr-text")
    } else if has_scroll {
        ("div", "pr-scroll")
    } else {
        ("div", infer_layout_class(tables, objects, !has_text_obj && !has_sub_elements))
    };

    let mut props_vec = build_common_props_vec(tables, idx, el_id, objects, el_name, base_cls, css_class.as_deref(), &bindings, &handlers, ctx);
    if has_scroll {
        push_scroll_control_props(tables, objects, &bindings, &handlers, &mut props_vec, ctx);
    }
    let props_js = format!("{{ {} }}", props_vec.join(", "));
    let h_sym = ctx.use_rt("h");
    let expr = if child_nodes.is_empty() {
        format!("{h_sym}({tag_q}, {props_js})", tag_q = js_string(tag))
    } else {
        format!(
            "{h_sym}({tag_q}, {props_js}, {})",
            child_nodes.join(", "),
            tag_q = js_string(tag)
        )
    };
    maybe_wrap_app_wrappers(tables, idx, el_id, objects, expr, ctx)
}

fn push_scroll_control_props(
    tables: &Tables,
    objects: &[ElementObjectRow],
    bindings: &[BindingId],
    handlers: &[HandlerId],
    props: &mut Vec<String>,
    ctx: &mut EmitCtx,
) {
    let index_expr = find_binding_expr(tables, bindings, &[words::SCROLL_INDEX], ctx);
    let scroll_to_expr = find_binding_expr(tables, bindings, &[words::SCROLL_TO], ctx);
    let change_cb = emit_handler_callback(tables, handlers, words::CHANGE, "[e]", ctx);
    if index_expr.is_none() && scroll_to_expr.is_none() && change_cb.is_none() {
        return;
    }
    let mut is_x = false;
    let mut is_page = false;
    let mut is_center = false;
    if let Some(sc) = objects.iter().find(|o| o.kind == keys::TYPE_SCROLL_CONSTRAINT) {
        let consts = object_constants(tables, sc);
        is_x = find_uint(consts, keys::PROP_DRAG_DIRECTION).unwrap_or(1) == 0;
        is_page = find_uint(consts, keys::PROP_SCROLL_SNAP_MODE).unwrap_or(0) == keys::SCROLL_SNAP_PAGE;
        is_center = find_uint(consts, keys::PROP_SCROLL_SNAP_ALIGN).unwrap_or(0) == keys::SCROLL_SNAP_ALIGN_CENTER;
    }
    let effect_sym = ctx.use_rt("effect");
    let cleanup_sym = ctx.use_rt("onCleanup");
    let scroll_prop = if is_x { "scrollLeft" } else { "scrollTop" };
    let axis_key = if is_x { "left" } else { "top" };
    let client_prop = if is_x { "clientWidth" } else { "clientHeight" };
    let scroll_size_prop = if is_x { "scrollWidth" } else { "scrollHeight" };
    let edge_prop = if is_x { "left" } else { "top" };
    let rect_size_prop = if is_x { "width" } else { "height" };

    let mut body = String::new();
    body.push_str(
        "let _dragging = false, _reported = -1, _mounted = false, _timer = 0, _raf = 0, _prog = false, _progTarget = 0, _progTimer = 0, _pendingIdx = null, _pendingScrollTo = null; ",
    );
    body.push_str(
        "const _down = () => { _dragging = true; _prog = false; clearTimeout(_progTimer); }; ",
    );
    body.push_str("const _wheel = () => { _prog = false; clearTimeout(_progTimer); }; ");
    body.push_str(
        "const _items = () => { const ch = el.children; return (ch.length === 1 && ch[0].children && ch[0].children.length > 0) ? ch[0].children : ch; }; ",
    );
    body.push_str(&format!(
        "const _stopOf = (i) => {{ const max = Math.max(0, el.{scroll_size_prop} - el.{client_prop}); if ({is_page}) return Math.min(max, Math.max(0, i * el.{client_prop})); const items = _items(); if (!items.length) return 0; const item = items[Math.min(items.length - 1, Math.max(0, i))]; const er = el.getBoundingClientRect(); const ir = item.getBoundingClientRect(); const start = ir.{edge_prop} - er.{edge_prop} + el.{scroll_prop}; const raw = {is_center} ? (start + ir.{rect_size_prop} * 0.5 - el.{client_prop} * 0.5) : start; return Math.min(max, Math.max(0, raw)); }}; "
    ));
    body.push_str(&format!(
        "const _indexOf = () => {{ const pos = el.{scroll_prop}; if ({is_page}) {{ const w = el.{client_prop}; return w > 0 ? Math.max(0, Math.round(pos / w)) : 0; }} const items = _items(); if (!items.length) return 0; let best = 0, bestD = Infinity; for (let i = 0; i < items.length; i++) {{ const d = Math.abs(_stopOf(i) - pos); if (d < bestD) {{ bestD = d; best = i; }} }} return best; }}; "
    ));
    body.push_str("const _rm = () => typeof window !== \"undefined\" && window.matchMedia?.(\"(prefers-reduced-motion: reduce)\")?.matches; ");
    body.push_str(&format!(
        "const _scrollToPos = (_t, _smooth) => {{ const _beh = (_smooth && !_rm()) ? \"smooth\" : \"auto\"; if (Math.abs(el.{scroll_prop} - _t) > 0.5) {{ _prog = true; _progTarget = _t; clearTimeout(_progTimer); _progTimer = setTimeout(() => {{ _prog = false; }}, _beh === \"smooth\" ? 600 : 80); }} if (typeof el.scrollTo === \"function\") el.scrollTo({{ {axis_key}: _t, behavior: _beh }}); else el.{scroll_prop} = _t; }}; "
    ));
    body.push_str(&format!(
        "const _ready = () => el.isConnected && el.{client_prop} > 0 && ({is_page} || _items().length > 0); "
    ));
    body.push_str(
        "const _applyPending = (_retries) => { _raf = 0; if (!_ready() && _retries > 0) { if (typeof requestAnimationFrame === \"function\") _raf = requestAnimationFrame(() => _applyPending(_retries - 1)); return; } if (_pendingIdx !== null) { const _idx = _pendingIdx; _pendingIdx = null; if (_idx !== _reported && !_dragging) { _reported = _idx; _scrollToPos(_stopOf(_idx), _mounted); } _mounted = true; } if (_pendingScrollTo !== null) { const _t = _pendingScrollTo; _pendingScrollTo = null; if (!_dragging) _scrollToPos(_t, _mounted); _mounted = true; } }; ",
    );
    body.push_str(
        "const _scheduleInit = () => { if (_raf) return; if (typeof requestAnimationFrame === \"function\") _raf = requestAnimationFrame(() => _applyPending(2)); else _applyPending(0); }; ",
    );

    if let Some(ref idx_expr) = index_expr {
        body.push_str(&format!(
            "{effect_sym}(() => {{ const _n = Number({idx_expr}); if (!Number.isFinite(_n)) return; const _idx = Math.max(0, Math.round(_n)); if (!_mounted && !_ready()) {{ _pendingIdx = _idx; _scheduleInit(); return; }} _pendingIdx = null; if (_idx === _reported || _dragging) {{ _mounted = true; return; }} _reported = _idx; _scrollToPos(_stopOf(_idx), _mounted); _mounted = true; }}); "
        ));
    }
    if let Some(ref st_expr) = scroll_to_expr {
        body.push_str(&format!(
            "{effect_sym}(() => {{ const _v = Number({st_expr}); if (!Number.isFinite(_v)) return; const _t = Math.max(0, _v); if (!_mounted && (!el.isConnected || el.{client_prop} === 0)) {{ _pendingScrollTo = _t; _scheduleInit(); return; }} _pendingScrollTo = null; if (_dragging) {{ _mounted = true; return; }} _scrollToPos(_t, _mounted); _mounted = true; }}); "
        ));
    }
    if let Some(cb) = change_cb {
        let reject_sync = if let Some(ref idx_expr) = index_expr {
            format!(
                " const _an = Number({idx_expr}); if (Number.isFinite(_an)) {{ const _auth = Math.max(0, Math.round(_an)); if (_auth !== _idx) {{ _reported = _auth; _scrollToPos(_stopOf(_auth), true); }} }}"
            )
        } else {
            String::new()
        };
        body.push_str(&format!(
            "const _cb = {cb}; const _commit = (_fromEnd) => {{ clearTimeout(_timer); if (_dragging) return; if (_prog) {{ if (_fromEnd || Math.abs(el.{scroll_prop} - _progTarget) <= 1.5) {{ _prog = false; clearTimeout(_progTimer); }} return; }} const _idx = _indexOf(); if (_idx !== _reported) {{ _reported = _idx; _cb(_idx);{reject_sync} }} }}; const _onScrollEnd = () => _commit(true); const _onScroll = () => {{ clearTimeout(_timer); _timer = setTimeout(() => _commit(false), 120); }}; const _up = () => {{ if (!_dragging) return; _dragging = false; clearTimeout(_timer); _timer = setTimeout(() => _commit(false), 120); }}; el.addEventListener(\"pointerdown\", _down); el.addEventListener(\"wheel\", _wheel, {{ passive: true }}); if (typeof window !== \"undefined\") {{ window.addEventListener(\"pointerup\", _up); window.addEventListener(\"pointercancel\", _up); }} el.addEventListener(\"scrollend\", _onScrollEnd); el.addEventListener(\"scroll\", _onScroll, {{ passive: true }}); "
        ));
        body.push_str(&format!(
            "{cleanup_sym}(() => {{ if (_raf && typeof cancelAnimationFrame === \"function\") cancelAnimationFrame(_raf); clearTimeout(_timer); clearTimeout(_progTimer); el.removeEventListener(\"pointerdown\", _down); el.removeEventListener(\"wheel\", _wheel); if (typeof window !== \"undefined\") {{ window.removeEventListener(\"pointerup\", _up); window.removeEventListener(\"pointercancel\", _up); }} el.removeEventListener(\"scrollend\", _onScrollEnd); el.removeEventListener(\"scroll\", _onScroll); }});"
        ));
    } else {
        body.push_str(
            "const _up = () => { _dragging = false; }; el.addEventListener(\"pointerdown\", _down); el.addEventListener(\"wheel\", _wheel, { passive: true }); if (typeof window !== \"undefined\") { window.addEventListener(\"pointerup\", _up); window.addEventListener(\"pointercancel\", _up); } ",
        );
        body.push_str(&format!(
            "{cleanup_sym}(() => {{ if (_raf && typeof cancelAnimationFrame === \"function\") cancelAnimationFrame(_raf); clearTimeout(_timer); clearTimeout(_progTimer); el.removeEventListener(\"pointerdown\", _down); el.removeEventListener(\"wheel\", _wheel); if (typeof window !== \"undefined\") {{ window.removeEventListener(\"pointerup\", _up); window.removeEventListener(\"pointercancel\", _up); }} }});"
        ));
    }
    props.push(format!("ref: (el) => {{ {body} }}"));
}

fn detect_canvas_island_object(objects: &[ElementObjectRow]) -> Option<(&'static str, &ElementObjectRow)> {
    // Primary drawables take priority over attached shader effects/paints so e.g.
    // a `<scene3d>` with a nested `<shader-effect>` stays a `"scene3d"` island.
    for obj in objects {
        let kind = match obj.kind {
            keys::TYPE_SCENE3D => "scene3d",
            keys::TYPE_MODEL3D => "model3d",
            keys::TYPE_SHADER_DRAWABLE => "shader",
            keys::TYPE_SCRIPTED_DRAWABLE => "canvas",
            _ => continue,
        };
        return Some((kind, obj));
    }
    for obj in objects {
        let kind = match obj.kind {
            keys::TYPE_SHADER_EFFECT => "shader-effect",
            keys::TYPE_SHADER_PAINT => "shader-paint",
            keys::TYPE_TEXT_MODIFIER_GROUP => "text-motion",
            _ => continue,
        };
        return Some((kind, obj));
    }
    None
}

fn is_complex_state_machine_motion(tables: &Tables, motion: &primer_plan::MotionRow) -> bool {
    let start = motion.parts.start as usize;
    let end = motion.parts.end().unwrap_or(motion.parts.start) as usize;
    let Some(parts) = tables.motion_parts.get(start..end) else {
        return false;
    };
    let mut has_state_machine = false;
    let mut layer_count: usize = 0;
    let mut layer_name: Option<&str> = None;
    let mut has_sm_inputs = motion.inputs.len > 0 || motion.triggers.len > 0;
    let mut has_blending = false;
    let mut has_transition_duration = false;
    let mut has_transition_conditions = false;
    let mut has_exit_time = false;
    let mut all_exit_times_100 = true;
    let mut anim_state_count: usize = 0;
    let mut anim_names: Vec<&str> = Vec::new();

    for part in parts {
        let c_start = part.constants.start as usize;
        let c_end = part.constants.end().unwrap_or(part.constants.start) as usize;
        let consts = tables.motion_constants.get(c_start..c_end).unwrap_or(&[]);

        match part.kind {
            keys::TYPE_STATE_MACHINE => {
                has_state_machine = true;
            }
            keys::TYPE_LINEAR_ANIMATION => {
                if let Some(name) = find_text(tables, consts, keys::PROP_ANIMATION_NAME) {
                    anim_names.push(name);
                }
            }
            keys::TYPE_STATE_MACHINE_NUMBER
            | keys::TYPE_STATE_MACHINE_TRIGGER
            | keys::TYPE_STATE_MACHINE_BOOL => {
                has_sm_inputs = true;
            }
            keys::TYPE_ANIMATION_STATE => {
                anim_state_count = anim_state_count.saturating_add(1);
            }
            keys::TYPE_STATE_MACHINE_LAYER => {
                layer_count = layer_count.saturating_add(1);
                if layer_count == 1 {
                    layer_name = find_text(tables, consts, keys::PROP_SM_COMPONENT_NAME);
                }
                if consts.iter().any(|c| {
                    matches!(
                        c.property,
                        keys::PROP_SM_LAYER_BLEND_MODE
                            | keys::PROP_SM_LAYER_MIX_VALUE
                            | keys::PROP_SM_LAYER_MIX_INPUT_ID
                    )
                }) {
                    has_blending = true;
                }
            }
            keys::TYPE_BLEND_STATE_DIRECT
            | keys::TYPE_BLEND_ANIMATION_1D
            | keys::TYPE_BLEND_STATE_1D_INPUT
            | keys::TYPE_BLEND_ANIMATION_DIRECT
            | keys::TYPE_BLEND_STATE_TRANSITION
            | keys::TYPE_BLEND_STATE_1D_VIEW_MODEL => {
                has_blending = true;
            }
            keys::TYPE_TRANSITION_TRIGGER_CONDITION
            | keys::TYPE_TRANSITION_NUMBER_CONDITION
            | keys::TYPE_TRANSITION_BOOL_CONDITION => {
                has_transition_conditions = true;
            }
            keys::TYPE_STATE_TRANSITION => {
                if find_uint(consts, keys::PROP_STATE_TRANSITION_DURATION).is_some_and(|d| d > 0)
                    || find_number(consts, keys::PROP_STATE_TRANSITION_DURATION)
                        .is_some_and(|d| d > 0.0)
                {
                    has_transition_duration = true;
                }
                if let Some(u) = find_uint(consts, keys::PROP_STATE_TRANSITION_EXIT_TIME)
                    && u > 0
                {
                    has_exit_time = true;
                    if u != 100 {
                        all_exit_times_100 = false;
                    }
                }
                if let Some(d) = find_number(consts, keys::PROP_STATE_TRANSITION_EXIT_TIME)
                    && d > 0.0
                {
                    has_exit_time = true;
                    if (d - 1.0).abs() > 1e-4 && (d - 100.0).abs() > 1e-4 {
                        all_exit_times_100 = false;
                    }
                }
            }
            _ => {}
        }
    }

    if !has_state_machine {
        return false;
    }

    // Compiler-generated `build_command_time_motion` one-shots lower `animation=` /
    // `-primer-enter-animation=` into a 1-layer `waiting -> playing -> restoring -> done`
    // state machine with `exit_time = 100%` and zero inputs/blends/conditions. Keep them
    // pure DOM rather than routing the component to a WASM animator island.
    let is_compiler_time_motion = layer_count == 1
        && !has_sm_inputs
        && !has_blending
        && !has_transition_duration
        && !has_transition_conditions
        && all_exit_times_100
        && layer_name.is_some_and(|ln| {
            let valid_layer = ln
                .strip_prefix("motion")
                .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()));
            if !valid_layer || anim_names.is_empty() {
                return false;
            }
            let wait_name = format!("{ln}.wait");
            let rest_name = format!("{ln}.rest");
            anim_names
                .iter()
                .all(|&n| n == ln || n == wait_name || n == rest_name || n == "motion.still" || n == "still")
        });
    if is_compiler_time_motion {
        return false;
    }

    layer_count > 1
        || has_sm_inputs
        || has_blending
        || has_transition_duration
        || has_transition_conditions
        || has_exit_time
        || anim_state_count > 1
}

fn emit_complex_animator_island(
    tables: &Tables,
    comp_id: ComponentId,
    idx: &ComponentIndex<'_>,
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> Option<String> {
    let complex_motions: Vec<&primer_plan::MotionRow> = tables
        .motions
        .iter()
        .filter(|m| m.component == comp_id && is_complex_state_machine_motion(tables, m))
        .collect();
    if complex_motions.is_empty() {
        return None;
    }

    let first_el = idx.root_elements.first().map(|(_, _, el_id)| *el_id);
    let css_class = first_el.and_then(|el_id| css.class_for_element(tables, el_id));
    let (width, height) = first_el
        .and_then(|el_id| tables.elements.get(el_id.index()))
        .map(|el| {
            let objects = element_objects(tables, el);
            let css_obj = objects
                .iter()
                .find(|o| o.kind == keys::TYPE_LAYOUT_CSS_STYLE && o.parent == Some(0));
            (
                css_obj.and_then(|o| find_number(object_constants(tables, o), keys::PROP_CSS_WIDTH)),
                css_obj.and_then(|o| find_number(object_constants(tables, o), keys::PROP_CSS_HEIGHT)),
            )
        })
        .unwrap_or((None, None));

    let island_id = format!("animator_{}", idx.comp_name);
    collector.wasm_island_nodes.push(WasmIslandNode {
        id: island_id.clone(),
        kind: "animator".to_owned(),
        component: idx.comp_name.to_owned(),
        script: None,
        asset: None,
        width,
        height,
    });

    let mut input_entries: Vec<String> = Vec::new();
    let mut seen_inputs: BTreeSet<String> = BTreeSet::new();
    for motion in &complex_motions {
        let mi_start = motion.inputs.start as usize;
        let mi_end = motion.inputs.end().unwrap_or(motion.inputs.start) as usize;
        for mi in tables.motion_inputs.get(mi_start..mi_end).unwrap_or(&[]) {
            if let Some(inp) = tables.inputs.get(mi.input.index()) {
                let name = tables.string(inp.input).unwrap_or("input").to_owned();
                if seen_inputs.insert(name.clone()) {
                    let val_expr = emit_expr(tables, inp.value, BodyScope::ComponentExpr, ctx);
                    input_entries.push(format!("{}: () => ({val_expr})", js_string(&name)));
                }
            }
        }
    }

    let mut props: Vec<String> = vec![
        format!("id: {}", js_string(&island_id)),
        "kind: \"animator\"".to_owned(),
        format!("component: {}", js_string(idx.comp_name)),
    ];
    if let Some(w) = width {
        props.push(format!("width: {}", js_number(f64::from(w))));
    }
    if let Some(h) = height {
        props.push(format!("height: {}", js_number(f64::from(h))));
    }
    if let Some(ref cls) = css_class {
        props.push(format!("class: {}", js_string(cls)));
    }
    if !input_entries.is_empty() {
        props.push(format!("inputs: {{ {} }}", input_entries.join(", ")));
    }
    if let Some(el_id) = first_el {
        let handlers = idx.handlers_for_element(el_id);
        if let Some(on_event) = emit_island_event_bridge(tables, &handlers, ctx) {
            props.push(on_event);
        }
    }

    let sym = ctx.use_rt("canvasIsland");
    Some(format!("{sym}({{ {} }})", props.join(", ")))
}

fn emit_island_event_bridge(
    tables: &Tables,
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> Option<String> {
    if handlers.is_empty() {
        return None;
    }
    let mut branches: Vec<String> = Vec::new();
    let mut seen_events: BTreeSet<&str> = BTreeSet::new();
    for &h_id in handlers {
        let Some(row) = tables.handlers.get(h_id.index()) else {
            continue;
        };
        let Some(ev_name) = tables.string(row.event) else {
            continue;
        };
        if !seen_events.insert(ev_name) {
            continue;
        }
        if let Some(cb) = emit_handler_callback(tables, handlers, ev_name, "Array.isArray(payload) ? payload : (payload === undefined ? [] : [payload])", ctx) {
            branches.push(format!("if (ev === {}) {{ ({cb})(payload); return; }}", js_string(ev_name)));
        }
    }
    if branches.is_empty() {
        return None;
    }
    Some(format!("onEvent: (ev, payload) => {{ {} }}", branches.join(" ")))
}

#[allow(clippy::too_many_arguments)]
fn emit_wasm_canvas_island(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    island_kind: &'static str,
    target_obj: &ElementObjectRow,
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let target_consts = object_constants(tables, target_obj);
    let asset_prop_key = match target_obj.kind {
        keys::TYPE_SCRIPTED_DRAWABLE => Some(keys::PROP_SCRIPTED_DRAWABLE_SCRIPT_ASSET_ID),
        keys::TYPE_SHADER_DRAWABLE => Some(keys::PROP_SHADER_DRAWABLE_ASSET_ID),
        keys::TYPE_SHADER_EFFECT => Some(keys::PROP_SHADER_EFFECT_ASSET_ID),
        keys::TYPE_SHADER_PAINT => Some(keys::PROP_SHADER_PAINT_ASSET_ID),
        keys::TYPE_MODEL3D => Some(keys::PROP_MODEL3D_ASSET_ID),
        keys::TYPE_SCENE3D => Some(keys::PROP_SCENE3D_SCRIPT_ASSET_ID),
        _ => None,
    };
    let primary_asset = asset_prop_key
        .and_then(|k| find_asset(tables, target_consts, k))
        .map(str::to_owned);
    if let Some(ref a) = primary_asset {
        collector.assets.insert(a.clone());
    }
    let script_asset = if island_kind == "canvas" || island_kind == "scene3d" {
        primary_asset.clone()
    } else {
        None
    };

    let css_obj = objects
        .iter()
        .find(|o| o.kind == keys::TYPE_LAYOUT_CSS_STYLE && o.parent == Some(0));
    let width = css_obj.and_then(|o| find_number(object_constants(tables, o), keys::PROP_CSS_WIDTH));
    let height = css_obj.and_then(|o| find_number(object_constants(tables, o), keys::PROP_CSS_HEIGHT));

    let island_id = el_name
        .map(str::to_owned)
        .unwrap_or_else(|| format!("island_{}", collector.wasm_island_nodes.len()));

    collector.wasm_island_nodes.push(WasmIslandNode {
        id: island_id.clone(),
        kind: island_kind.to_owned(),
        component: idx.comp_name.to_owned(),
        script: script_asset.clone(),
        asset: primary_asset.clone(),
        width,
        height,
    });

    // Collect reactive `InputRow`s targeting this island element.
    let mut input_entries: Vec<String> = Vec::new();
    let mut seen_inputs: BTreeSet<String> = BTreeSet::new();
    for inp in idx.inputs_for_element(el_id) {
        let name = tables.string(inp.input).unwrap_or("input").to_owned();
        if seen_inputs.insert(name.clone()) {
            let val_expr = emit_expr(tables, inp.value, BodyScope::ComponentExpr, ctx);
            input_entries.push(format!("{}: () => ({val_expr})", js_string(&name)));
        }
    }

    // Collect reactive element bindings for shader/model3d/canvas control attributes.
    for &b_id in bindings {
        let Some(b) = tables.bindings.get(b_id.index()) else {
            continue;
        };
        let key = tables.string(b.key).unwrap_or("");
        if key.is_empty() || seen_inputs.contains(key) {
            continue;
        }
        if matches!(
            key,
            "paused"
                | "time-scale"
                | "resolution-scale"
                | "enabled"
                | "max-sample-offset"
                | "opacity"
                | "yaw"
                | "pitch"
                | "distance"
                | "fov"
                | "orbit"
                | "auto-rotate"
                | "exposure"
                | "environment"
                | "tone-mapping"
                | "shadow"
                | "reduce-motion"
                | "clip"
                | "clip-time"
        ) {
            seen_inputs.insert(key.to_owned());
            let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
            let normalized = match key {
                "environment" => format!(
                    "(() => {{ const _v = ({expr}); return typeof _v === \"number\" ? ([\"studio\", \"warm\", \"cool\", \"dark\", \"sunset\", \"neon\"][_v] ?? \"studio\") : _v; }})()"
                ),
                "tone-mapping" => format!(
                    "(() => {{ const _v = ({expr}); return typeof _v === \"number\" ? ([\"agx\", \"aces\", \"linear\"][_v] ?? \"agx\") : _v; }})()"
                ),
                "shadow" => format!(
                    "(() => {{ const _v = ({expr}); return typeof _v === \"number\" ? ([\"none\", \"contact\", \"directional\"][_v] ?? \"none\") : _v; }})()"
                ),
                "reduce-motion" => format!(
                    "(() => {{ const _v = ({expr}); return typeof _v === \"number\" ? ([\"notify\", \"pause\"][_v] ?? \"notify\") : _v; }})()"
                ),
                _ => format!("({expr})"),
            };
            input_entries.push(format!("{}: () => {normalized}", js_string(key)));
        }
    }

    // Emit fixed/literal `<scene3d>` settings alongside reactive bindings,
    // with reactive bindings (collected above) taking precedence.
    if target_obj.kind == keys::TYPE_SCENE3D {
        if !seen_inputs.contains("paused")
            && let Some(v) = find_bool(target_consts, keys::PROP_SCENE3D_PAUSED)
        {
            seen_inputs.insert("paused".to_owned());
            input_entries.push(format!("{}: () => {v}", js_string("paused")));
        }
        if !seen_inputs.contains("time-scale")
            && let Some(v) = find_number(target_consts, keys::PROP_SCENE3D_TIME_SCALE)
        {
            seen_inputs.insert("time-scale".to_owned());
            input_entries.push(format!("{}: () => {}", js_string("time-scale"), js_number(f64::from(v))));
        }
        if !seen_inputs.contains("environment")
            && let Some(preset) = find_uint(target_consts, keys::PROP_SCENE3D_ENVIRONMENT)
        {
            let env_name = match preset {
                1 => "warm",
                2 => "cool",
                3 => "dark",
                4 => "sunset",
                5 => "neon",
                _ => "studio",
            };
            seen_inputs.insert("environment".to_owned());
            input_entries.push(format!("{}: () => {}", js_string("environment"), js_string(env_name)));
        }
        if !seen_inputs.contains("exposure")
            && let Some(v) = find_number(target_consts, keys::PROP_SCENE3D_EXPOSURE)
        {
            seen_inputs.insert("exposure".to_owned());
            input_entries.push(format!("{}: () => {}", js_string("exposure"), js_number(f64::from(v))));
        }
        if !seen_inputs.contains("tone-mapping")
            && let Some(tm) = find_uint(target_consts, keys::PROP_SCENE3D_TONE_MAPPING)
        {
            let tm_name = match tm {
                1 => "aces",
                2 => "linear",
                _ => "agx",
            };
            seen_inputs.insert("tone-mapping".to_owned());
            input_entries.push(format!("{}: () => {}", js_string("tone-mapping"), js_string(tm_name)));
        }
        if !seen_inputs.contains("shadow")
            && let Some(sh) = find_uint(target_consts, keys::PROP_SCENE3D_SHADOW)
        {
            let sh_name = match sh {
                1 => "contact",
                2 => "directional",
                _ => "none",
            };
            seen_inputs.insert("shadow".to_owned());
            input_entries.push(format!("{}: () => {}", js_string("shadow"), js_string(sh_name)));
        }
        if !seen_inputs.contains("resolution-scale")
            && let Some(v) = find_number(target_consts, keys::PROP_SCENE3D_RESOLUTION_SCALE)
        {
            seen_inputs.insert("resolution-scale".to_owned());
            input_entries.push(format!("{}: () => {}", js_string("resolution-scale"), js_number(f64::from(v))));
        }
        if !seen_inputs.contains("reduce-motion")
            && let Some(rm) = find_uint(target_consts, keys::PROP_SCENE3D_REDUCE_MOTION)
        {
            let rm_name = if rm == 1 { "pause" } else { "notify" };
            seen_inputs.insert("reduce-motion".to_owned());
            input_entries.push(format!("{}: () => {}", js_string("reduce-motion"), js_string(rm_name)));
        }
    }

    // Collect attached shader-effect / shader-paint assets and unnamed Luau-only
    // scene dependency assets (`scene:model`, `scene:material`, `scene:image`)
    // into the web manifest even when no named input entry exists for them (or
    // when two attached shaders share an input name).
    for (pos, obj) in objects.iter().enumerate() {
        let consts = object_constants(tables, obj);
        match obj.kind {
            keys::TYPE_SHADER_EFFECT if target_obj.kind != keys::TYPE_SHADER_EFFECT => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SHADER_EFFECT_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                    if seen_inputs.insert("shader-effect".to_owned()) {
                        input_entries.push(format!("{}: () => {}", js_string("shader-effect"), js_string(asset)));
                    }
                }
            }
            keys::TYPE_SHADER_PAINT if target_obj.kind != keys::TYPE_SHADER_PAINT => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SHADER_PAINT_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                    if seen_inputs.insert("shader-paint".to_owned()) {
                        input_entries.push(format!("{}: () => {}", js_string("shader-paint"), js_string(asset)));
                    }
                }
            }
            keys::TYPE_SCRIPT_INPUT_MODEL3D => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                }
            }
            keys::TYPE_SCRIPT_INPUT_MATERIAL3D => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                }
            }
            keys::TYPE_SCRIPT_INPUT_IMAGE => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SCRIPT_INPUT_IMAGE_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                }
            }
            keys::TYPE_SCRIPT_INPUT_VIDEO => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SCRIPT_INPUT_VIDEO_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                }
            }
            keys::TYPE_SHADER_INPUT_IMAGE => {
                if idx
                    .target_bindings
                    .contains_key(&(el_id, pos as u32, keys::PROP_SHADER_INPUT_IMAGE_ASSET_ID))
                {
                    for asset in &tables.assets {
                        if let SceneAsset::Picture { path, .. } = asset
                            && !path.is_empty()
                        {
                            collector.assets.insert(path.clone());
                        }
                    }
                } else if let Some(asset) = find_asset(tables, consts, keys::PROP_SHADER_INPUT_IMAGE_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                }
            }
            keys::TYPE_SHADER_INPUT_VIDEO => {
                if idx
                    .target_bindings
                    .contains_key(&(el_id, pos as u32, keys::PROP_SHADER_INPUT_VIDEO_ASSET_ID))
                {
                    for asset in &tables.assets {
                        if let SceneAsset::Video { path, .. } = asset
                            && !path.is_empty()
                        {
                            collector.assets.insert(path.clone());
                        }
                    }
                } else if let Some(asset) = find_asset(tables, consts, keys::PROP_SHADER_INPUT_VIDEO_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                }
            }
            _ => {}
        }
    }

    // Include static or binding-targeted `ScriptInput*` and `ShaderInput*` child inputs.
    for (pos, obj) in objects.iter().enumerate() {
        let consts = object_constants(tables, obj);
        let Some(name) = find_text(tables, consts, keys::PROP_COMPONENT_NAME) else {
            continue;
        };
        if name.is_empty() || seen_inputs.contains(name) {
            continue;
        }
        let value_prop = match obj.kind {
            keys::TYPE_SCRIPT_INPUT_NUMBER => Some(keys::PROP_CUSTOM_NUMBER_VALUE),
            keys::TYPE_SCRIPT_INPUT_BOOLEAN => Some(keys::PROP_CUSTOM_BOOL_VALUE),
            keys::TYPE_SCRIPT_INPUT_STRING => Some(keys::PROP_CUSTOM_STRING_VALUE),
            keys::TYPE_SCRIPT_INPUT_COLOR => Some(keys::PROP_CUSTOM_COLOR_VALUE),
            keys::TYPE_SCRIPT_INPUT_TRIGGER => Some(keys::PROP_CUSTOM_TRIGGER_VALUE),
            keys::TYPE_SHADER_INPUT_FLOAT => Some(keys::PROP_SHADER_INPUT_FLOAT_VALUE),
            keys::TYPE_SHADER_INPUT_BOOL => Some(keys::PROP_SHADER_INPUT_BOOL_VALUE),
            keys::TYPE_SHADER_INPUT_INT => Some(keys::PROP_SHADER_INPUT_INT_VALUE),
            keys::TYPE_SHADER_INPUT_COLOR => Some(keys::PROP_SHADER_INPUT_COLOR_VALUE),
            keys::TYPE_SCRIPT_INPUT_IMAGE => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SCRIPT_INPUT_IMAGE_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                    seen_inputs.insert(name.to_owned());
                    input_entries.push(format!("{}: () => {}", js_string(name), js_string(asset)));
                }
                None
            }
            keys::TYPE_SCRIPT_INPUT_VIDEO => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SCRIPT_INPUT_VIDEO_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                    seen_inputs.insert(name.to_owned());
                    input_entries.push(format!("{}: () => {}", js_string(name), js_string(asset)));
                }
                None
            }
            keys::TYPE_SCRIPT_INPUT_MODEL3D => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SCRIPT_INPUT_MODEL3D_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                    seen_inputs.insert(name.to_owned());
                    input_entries.push(format!("{}: () => {}", js_string(name), js_string(asset)));
                }
                None
            }
            keys::TYPE_SCRIPT_INPUT_MATERIAL3D => {
                if let Some(asset) = find_asset(tables, consts, keys::PROP_SCRIPT_INPUT_MATERIAL3D_ASSET_ID) {
                    collector.assets.insert(asset.to_owned());
                    seen_inputs.insert(name.to_owned());
                    input_entries.push(format!("{}: () => {}", js_string(name), js_string(asset)));
                }
                None
            }
            keys::TYPE_SHADER_INPUT_IMAGE => {
                if let Some(&b_id) = idx
                    .target_bindings
                    .get(&(el_id, pos as u32, keys::PROP_SHADER_INPUT_IMAGE_ASSET_ID))
                {
                    if let Some(b) = tables.bindings.get(b_id.index()) {
                        let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                        seen_inputs.insert(name.to_owned());
                        input_entries.push(format!("{}: () => ({expr})", js_string(name)));
                    }
                } else if let Some(asset) = find_asset(tables, consts, keys::PROP_SHADER_INPUT_IMAGE_ASSET_ID) {
                    seen_inputs.insert(name.to_owned());
                    input_entries.push(format!("{}: () => {}", js_string(name), js_string(asset)));
                }
                None
            }
            keys::TYPE_SHADER_INPUT_VIDEO => {
                if let Some(&b_id) = idx
                    .target_bindings
                    .get(&(el_id, pos as u32, keys::PROP_SHADER_INPUT_VIDEO_ASSET_ID))
                {
                    if let Some(b) = tables.bindings.get(b_id.index()) {
                        let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                        seen_inputs.insert(name.to_owned());
                        input_entries.push(format!("{}: () => ({expr})", js_string(name)));
                    }
                } else if let Some(asset) = find_asset(tables, consts, keys::PROP_SHADER_INPUT_VIDEO_ASSET_ID) {
                    seen_inputs.insert(name.to_owned());
                    input_entries.push(format!("{}: () => {}", js_string(name), js_string(asset)));
                }
                None
            }
            keys::TYPE_SHADER_INPUT_VEC2 => {
                let x = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC2_X, ctx);
                let y = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC2_Y, ctx);
                seen_inputs.insert(name.to_owned());
                input_entries.push(format!("{}: () => [{x}, {y}]", js_string(name)));
                None
            }
            keys::TYPE_SHADER_INPUT_VEC3 => {
                let x = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC3_X, ctx);
                let y = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC3_Y, ctx);
                let z = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC3_Z, ctx);
                seen_inputs.insert(name.to_owned());
                input_entries.push(format!("{}: () => [{x}, {y}, {z}]", js_string(name)));
                None
            }
            keys::TYPE_SHADER_INPUT_VEC4 => {
                let x = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC4_X, ctx);
                let y = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC4_Y, ctx);
                let z = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC4_Z, ctx);
                let w = emit_bound_or_const_f32(tables, idx, el_id, pos as u32, consts, keys::PROP_SHADER_INPUT_VEC4_W, ctx);
                seen_inputs.insert(name.to_owned());
                input_entries.push(format!("{}: () => [{x}, {y}, {z}, {w}]", js_string(name)));
                None
            }
            _ => None,
        };
        if let Some(prop_key) = value_prop {
            if let Some(&b_id) = idx.target_bindings.get(&(el_id, pos as u32, prop_key)) {
                if let Some(b) = tables.bindings.get(b_id.index()) {
                    let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                    seen_inputs.insert(name.to_owned());
                    input_entries.push(format!("{}: () => ({expr})", js_string(name)));
                    continue;
                }
            }
            match obj.kind {
                keys::TYPE_SCRIPT_INPUT_NUMBER | keys::TYPE_SHADER_INPUT_FLOAT | keys::TYPE_SHADER_INPUT_INT => {
                    if let Some(v) = find_number(consts, prop_key) {
                        seen_inputs.insert(name.to_owned());
                        input_entries.push(format!("{}: () => {}", js_string(name), js_number(f64::from(v))));
                    }
                }
                keys::TYPE_SCRIPT_INPUT_BOOLEAN | keys::TYPE_SHADER_INPUT_BOOL => {
                    if let Some(v) = find_bool(consts, prop_key) {
                        seen_inputs.insert(name.to_owned());
                        input_entries.push(format!("{}: () => {v}", js_string(name)));
                    }
                }
                keys::TYPE_SCRIPT_INPUT_STRING => {
                    if let Some(v) = find_text(tables, consts, prop_key) {
                        seen_inputs.insert(name.to_owned());
                        input_entries.push(format!("{}: () => {}", js_string(name), ctx.string_lit(v)));
                    }
                }
                keys::TYPE_SCRIPT_INPUT_COLOR | keys::TYPE_SHADER_INPUT_COLOR => {
                    if let Some(v) = find_color(consts, prop_key) {
                        seen_inputs.insert(name.to_owned());
                        input_entries.push(format!("{}: () => {}", js_string(name), js_string(&css_color(v))));
                    }
                }
                keys::TYPE_SCRIPT_INPUT_TRIGGER => {
                    if let Some(v) = find_uint(consts, prop_key) {
                        seen_inputs.insert(name.to_owned());
                        input_entries.push(format!("{}: () => {}", js_string(name), js_number(f64::from(v))));
                    }
                }
                _ => {}
            }
        }
    }

    let mut props: Vec<String> = vec![
        format!("id: {}", js_string(&island_id)),
        format!("kind: {}", js_string(island_kind)),
    ];
    if let Some(ref s) = script_asset {
        props.push(format!("script: {}", js_string(s)));
    }
    if let Some(ref a) = primary_asset {
        props.push(format!("asset: {}", js_string(a)));
    }
    if let Some(w) = width {
        props.push(format!("width: {}", js_number(f64::from(w))));
    }
    if let Some(h) = height {
        props.push(format!("height: {}", js_number(f64::from(h))));
    }
    if let Some(cls) = css_class {
        props.push(format!("class: {}", js_string(cls)));
    }
    if !input_entries.is_empty() {
        props.push(format!("inputs: {{ {} }}", input_entries.join(", ")));
    }
    if let Some(on_event) = emit_island_event_bridge(tables, handlers, ctx) {
        props.push(on_event);
    }

    let sym = ctx.use_rt("canvasIsland");
    format!("{sym}({{ {} }})", props.join(", "))
}

fn emit_bound_or_const_f32(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    pos: u32,
    consts: &[ConstantRow],
    prop_key: u16,
    ctx: &mut EmitCtx,
) -> String {
    if let Some(&b_id) = idx.target_bindings.get(&(el_id, pos, prop_key)) {
        if let Some(b) = tables.bindings.get(b_id.index()) {
            return format!("({})", emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx));
        }
    }
    let val = find_number(consts, prop_key).unwrap_or(0.0);
    js_number(f64::from(val))
}

#[allow(clippy::too_many_arguments)]
fn emit_input_control(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    island: &IslandRow,
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> String {
    let input_type = match island.input_kind {
        1 => "email",
        2 => "password",
        3 => "search",
        4 => "tel",
        5 => "url",
        6 => "number",
        _ => "text",
    };

    let mut props: Vec<String> = Vec::new();
    props.push(format!("class: {}", js_string(&join_classes("pr-input", css_class))));
    props.push(format!("type: {}", js_string(input_type)));
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    if island.maxlength > 0 && island.maxlength < 16383 {
        props.push(format!("maxlength: {}", island.maxlength));
    }
    if island.autofocus {
        props.push("autofocus: true".to_owned());
    }
    if let Some(ac) = primer_plan::field::InputAutocomplete::from_number(island.autocomplete)
        && ac != primer_plan::field::InputAutocomplete::Unspecified
    {
        props.push(format!("autocomplete: {}", js_string(ac.as_str())));
    }
    if let Some(rk) = primer_plan::field::InputReturnKey::from_number(island.return_key)
        && rk != primer_plan::field::InputReturnKey::Default
    {
        let hint = match rk {
            primer_plan::field::InputReturnKey::Default => "",
            primer_plan::field::InputReturnKey::Done => "done",
            primer_plan::field::InputReturnKey::Next => "next",
            primer_plan::field::InputReturnKey::Go => "go",
            primer_plan::field::InputReturnKey::Search => "search",
            primer_plan::field::InputReturnKey::Send => "send",
            primer_plan::field::InputReturnKey::Continue => "next",
        };
        if !hint.is_empty() {
            props.push(format!("enterkeyhint: {}", js_string(hint)));
        }
    }

    if let Some(val_expr) = find_binding_expr(tables, bindings, &[words::VALUE, words::CONTROL_VALUE], ctx) {
        props.push(format!("value: () => ({val_expr})"));
    } else if let Some(ti) = objects.iter().find(|o| o.kind == keys::TYPE_TEXT_INPUT) {
        if let Some(initial) = find_text(tables, object_constants(tables, ti), keys::PROP_TEXT_INPUT_TEXT) {
            if !initial.is_empty() {
                props.push(format!("value: {}", ctx.string_lit(initial)));
            }
        }
    }

    if let Some(ph_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_PLACEHOLDER], ctx) {
        props.push(format!("placeholder: () => ({ph_expr})"));
    } else if let Some(ph_text) = find_static_placeholder(tables, objects) {
        props.push(format!("placeholder: {}", ctx.string_lit(ph_text)));
    }

    if let Some(dis_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_DISABLED, primer_plan::DISABLED_KEY], ctx) {
        props.push(format!("disabled: () => Boolean({dis_expr})"));
    }
    if let Some(lbl_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_LABEL], ctx) {
        props.push(format!("\"aria-label\": () => ({lbl_expr})"));
    }
    if let Some(change_cb) = emit_handler_callback(tables, handlers, words::CHANGE, "[String(e.target.value ?? \"\")]", ctx) {
        props.push(format!("onInput: (e) => ({change_cb})(e)"));
    }
    let submit_cb = emit_handler_callback(tables, handlers, words::SUBMIT, "[]", ctx);
    let keydown_cb = emit_handler_callback(tables, handlers, "keydown", "[String(e.key ?? \"\")]", ctx);
    match (submit_cb, keydown_cb) {
        (Some(sub), Some(kd)) => {
            props.push(format!(
                "onKeydown: (e) => {{ if (e.key === \"Enter\") ({sub})(e); ({kd})(e); }}"
            ));
        }
        (Some(sub), None) => {
            props.push(format!(
                "onKeydown: (e) => {{ if (e.key === \"Enter\") ({sub})(e); }}"
            ));
        }
        (None, Some(kd)) => {
            props.push(format!("onKeydown: (e) => ({kd})(e)"));
        }
        (None, None) => {}
    }
    let app_styles = collect_app_only_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !app_styles.is_empty() {
        props.push(format!("style: {{ {} }}", app_styles.join(", ")));
    }
    push_focus_and_blur_props(tables, bindings, handlers, &mut props, ctx);
    push_app_element_props_inner(tables, idx, el_id, objects, handlers, true, &mut props, ctx);

    let h_sym = ctx.use_rt("h");
    format!("{h_sym}(\"input\", {{ {} }})", props.join(", "))
}

#[allow(clippy::too_many_arguments)]
fn emit_toggle_control(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> String {
    let mut props: Vec<String> = vec![
        format!("class: {}", js_string(&join_classes("pr-toggle", css_class))),
        "type: \"checkbox\"".to_owned(),
        "role: \"switch\"".to_owned(),
    ];
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    if let Some(chk_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_CHECKED], ctx) {
        props.push(format!("checked: () => Boolean({chk_expr})"));
    }
    if let Some(dis_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_DISABLED, primer_plan::DISABLED_KEY], ctx) {
        props.push(format!("disabled: () => Boolean({dis_expr})"));
    }
    if let Some(lbl_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_LABEL], ctx) {
        props.push(format!("\"aria-label\": () => ({lbl_expr})"));
    }
    if let Some(change_cb) = emit_handler_callback(tables, handlers, words::CHANGE, "[Boolean(e.target.checked)]", ctx) {
        props.push(format!("onChange: (e) => ({change_cb})(e)"));
    }
    let app_styles = collect_app_only_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !app_styles.is_empty() {
        props.push(format!("style: {{ {} }}", app_styles.join(", ")));
    }
    push_focus_and_blur_props(tables, bindings, handlers, &mut props, ctx);
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);
    let h_sym = ctx.use_rt("h");
    format!("{h_sym}(\"input\", {{ {} }})", props.join(", "))
}

#[allow(clippy::too_many_arguments)]
fn emit_slider_control(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> String {
    let mut props: Vec<String> = vec![
        format!("class: {}", js_string(&join_classes("pr-slider", css_class))),
        "type: \"range\"".to_owned(),
    ];
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    if let Some(min_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_MIN], ctx) {
        props.push(format!("min: () => String({min_expr})"));
    }
    if let Some(max_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_MAX], ctx) {
        props.push(format!("max: () => String({max_expr})"));
    }
    if let Some(step_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_STEP], ctx) {
        props.push(format!("step: () => String({step_expr})"));
    }
    if let Some(val_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_VALUE, words::VALUE], ctx) {
        props.push(format!("value: () => String({val_expr})"));
    }
    if let Some(dis_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_DISABLED, primer_plan::DISABLED_KEY], ctx) {
        props.push(format!("disabled: () => Boolean({dis_expr})"));
    }
    if let Some(lbl_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_LABEL], ctx) {
        props.push(format!("\"aria-label\": () => ({lbl_expr})"));
    }
    if let Some(change_cb) = emit_handler_callback(tables, handlers, words::CHANGE, "[Number(e.target.value)]", ctx) {
        props.push(format!("onInput: (e) => ({change_cb})(e)"));
    }
    let app_styles = collect_app_only_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !app_styles.is_empty() {
        props.push(format!("style: {{ {} }}", app_styles.join(", ")));
    }
    push_focus_and_blur_props(tables, bindings, handlers, &mut props, ctx);
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);
    let h_sym = ctx.use_rt("h");
    format!("{h_sym}(\"input\", {{ {} }})", props.join(", "))
}

#[allow(clippy::too_many_arguments)]
fn emit_progress_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> String {
    let mut props: Vec<String> = vec![
        format!("class: {}", js_string(&join_classes("pr-progress", css_class))),
        "role: \"progressbar\"".to_owned(),
        "\"aria-valuemin\": \"0\"".to_owned(),
        "\"aria-valuemax\": \"100\"".to_owned(),
    ];
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    let sem_obj = objects.iter().find(|o| o.kind == keys::TYPE_SEMANTIC_DATA);
    if let Some(lbl_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_LABEL, "label"], ctx) {
        props.push(format!("\"aria-label\": () => ({lbl_expr})"));
    } else if let Some(sem) = sem_obj {
        if let Some(lbl) = find_text(tables, object_constants(tables, sem), keys::PROP_SEMANTIC_LABEL) {
            if !lbl.is_empty() {
                props.push(format!("\"aria-label\": {}", ctx.string_lit(lbl)));
            }
        }
    }
    let fill_expr = find_binding_expr(tables, bindings, &[words::CONTROL_PROGRESS_FILL], ctx);
    if let Some(ref fill) = fill_expr {
        props.push(format!("\"aria-valuenow\": () => String({fill})"));
    }
    if let Some(val_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_PROGRESS_VALUE], ctx) {
        props.push(format!("\"aria-valuetext\": () => String({val_expr})"));
    }
    let app_styles = collect_app_only_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !app_styles.is_empty() {
        props.push(format!("style: {{ {} }}", app_styles.join(", ")));
    }
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);
    let h_sym = ctx.use_rt("h");
    let fill_node = if let Some(ref fill) = fill_expr {
        format!(
            "{h_sym}(\"div\", {{ class: \"pr-progress-fill\", style: {{ width: () => (Number({fill}) + \"%\") }} }})"
        )
    } else {
        format!("{h_sym}(\"div\", {{ class: \"pr-progress-fill\" }})")
    };
    format!("{h_sym}(\"div\", {{ {} }}, {fill_node})", props.join(", "))
}

#[allow(clippy::too_many_arguments)]
fn emit_select_control(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let mut props: Vec<String> = vec![
        format!("class: {}", js_string(&join_classes("pr-select", css_class))),
    ];
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    if let Some(val_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_VALUE, words::VALUE], ctx) {
        props.push(format!("value: () => ({val_expr})"));
    }
    if let Some(dis_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_DISABLED, primer_plan::DISABLED_KEY], ctx) {
        props.push(format!("disabled: () => Boolean({dis_expr})"));
    }
    if let Some(lbl_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_LABEL], ctx) {
        props.push(format!("\"aria-label\": () => ({lbl_expr})"));
    }
    if let Some(change_cb) = emit_handler_callback(tables, handlers, words::CHANGE, "[String(e.target.value ?? \"\")]", ctx) {
        props.push(format!("onChange: (e) => ({change_cb})(e)"));
    }
    let app_styles = collect_app_only_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !app_styles.is_empty() {
        props.push(format!("style: {{ {} }}", app_styles.join(", ")));
    }
    push_focus_and_blur_props(tables, bindings, handlers, &mut props, ctx);
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);

    let options = collect_child_elements_and_regions(tables, idx, el_id, css, collector, ctx);
    let h_sym = ctx.use_rt("h");
    if options.is_empty() {
        format!("{h_sym}(\"select\", {{ {} }})", props.join(", "))
    } else {
        format!("{h_sym}(\"select\", {{ {} }}, {})", props.join(", "), options.join(", "))
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_option_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    el_name: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> String {
    let mut props: Vec<String> = Vec::new();
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
    }
    if let Some(val_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_OPTION_VALUE], ctx) {
        props.push(format!("value: () => String({val_expr})"));
    }
    if let Some(dis_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_OPTION_DISABLED], ctx) {
        props.push(format!("disabled: () => Boolean({dis_expr})"));
    }
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);
    let label = if let Some(lbl_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_OPTION_LABEL], ctx) {
        let text_sym = ctx.use_rt("text");
        format!("{text_sym}(() => ({lbl_expr}))")
    } else {
        let static_text = objects
            .iter()
            .filter(|o| o.kind == keys::TYPE_TEXT_VALUE_RUN)
            .filter_map(|o| find_text(tables, object_constants(tables, o), keys::PROP_TEXT_RUN_TEXT))
            .collect::<String>();
        ctx.string_lit(&static_text)
    };
    let h_sym = ctx.use_rt("h");
    format!("{h_sym}(\"option\", {{ {} }}, {label})", props.join(", "))
}

#[allow(clippy::too_many_arguments)]
fn emit_button_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let mut props = build_common_props_vec(tables, idx, el_id, objects, el_name, "pr-btn", css_class, bindings, handlers, ctx);
    props.push("type: \"button\"".to_owned());
    let children = collect_element_children(tables, idx, el_id, objects, css, collector, ctx);
    let h_sym = ctx.use_rt("h");
    if children.is_empty() {
        format!("{h_sym}(\"button\", {{ {} }})", props.join(", "))
    } else {
        format!("{h_sym}(\"button\", {{ {} }}, {})", props.join(", "), children.join(", "))
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_image_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    img_obj: &ElementObjectRow,
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let consts = object_constants(tables, img_obj);
    let static_src = find_asset(tables, consts, keys::PROP_IMAGE_ASSET_ID);
    let all_imgs: Vec<(u32, &ElementObjectRow)> = objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.kind == keys::TYPE_IMAGE)
        .map(|(i, o)| (i as u32, o))
        .collect();
    if all_imgs.len() > 1 {
        for &(_, obj) in &all_imgs {
            if let Some(asset) = find_asset(tables, object_constants(tables, obj), keys::PROP_IMAGE_ASSET_ID) {
                collector.assets.insert(asset.to_owned());
            }
        }
    } else if let Some(asset) = static_src {
        collector.assets.insert(asset.to_owned());
    }
    let fit = match find_uint(consts, keys::PROP_IMAGE_FIT) {
        Some(1) => "contain",
        Some(2) => "cover",
        Some(7) => "fill",
        _ => "cover",
    };

    let mut img_styles = vec![format!("\"object-fit\": {}", js_string(fit))];
    img_styles.extend(collect_app_only_dynamic_style_entries(tables, idx, objects, bindings, ctx));
    let mut props: Vec<String> = vec![
        format!("class: {}", js_string(&join_classes("pr-img", css_class))),
        format!("style: {{ {} }}", img_styles.join(", ")),
    ];
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    let img_pos = objects
        .iter()
        .position(|o| core::ptr::eq(o, img_obj))
        .unwrap_or(0) as u32;
    if all_imgs.len() > 1 {
        // Multi-choice picture (`CheckedPicture::Choices`): each `ImageBase` sits
        // inside a `choice_box` whose sibling `LayoutCssStyleBase` carries a
        // `PROP_CSS_DISPLAY` binding (`DISPLAY_NONE == 3` when inactive).
        let mut branches: Vec<(Option<String>, &str)> = Vec::with_capacity(all_imgs.len());
        for &(_, obj) in &all_imgs {
            let Some(src) = find_asset(tables, object_constants(tables, obj), keys::PROP_IMAGE_ASSET_ID) else {
                continue;
            };
            let parent = obj.parent;
            let disp_expr = objects.iter().enumerate().find_map(|(pos, sib)| {
                if sib.kind == keys::TYPE_LAYOUT_CSS_STYLE && sib.parent == parent {
                    let b_id = idx.target_bindings.get(&(el_id, pos as u32, keys::PROP_CSS_DISPLAY))?;
                    let b = tables.bindings.get(b_id.index())?;
                    Some(emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx))
                } else {
                    None
                }
            });
            branches.push((disp_expr, src));
        }
        if let Some((_, fallback_src)) = branches.last() {
            let mut expr = ctx.string_lit(fallback_src);
            for (cond, src) in branches[..branches.len().saturating_sub(1)].iter().rev() {
                if let Some(disp) = cond {
                    // `picture_choice_binding` emits a boolean indicating whether the choice is hidden.
                    expr = format!("((!({disp})) ? {} : ({expr}))", ctx.string_lit(src));
                }
            }
            props.push(format!("src: () => ({expr})"));
        }
    } else if let Some(&b_id) = idx.target_bindings.get(&(el_id, img_pos, keys::PROP_IMAGE_ASSET_ID)) {
        // Runtime-bound image (`CheckedPicture::Runtime`): register every
        // bundled picture asset candidate in the plan so `manifest.assets`
        // includes any packaged/local picture the expression can select.
        for asset in &tables.assets {
            if let primer_plan::SceneAsset::Picture { path, .. } = asset
                && !path.is_empty()
            {
                collector.assets.insert(path.clone());
            }
        }
        if let Some(b) = tables.bindings.get(b_id.index()) {
            let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
            props.push(format!("src: () => ({expr})"));
        }
    } else if let Some(src) = static_src {
        props.push(format!("src: {}", ctx.string_lit(src)));
    }
    if let Some(alt_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_LABEL, "label"], ctx) {
        props.push(format!("alt: () => ({alt_expr})"));
    } else {
        props.push("alt: \"\"".to_owned());
    }
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);
    let h_sym = ctx.use_rt("h");
    format!("{h_sym}(\"img\", {{ {} }})", props.join(", "))
}

#[allow(clippy::too_many_arguments)]
fn emit_video_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    vid_obj: &ElementObjectRow,
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let consts = object_constants(tables, vid_obj);
    let vid_pos = objects
        .iter()
        .position(|o| core::ptr::eq(o, vid_obj))
        .unwrap_or(0) as u32;
    let mut props: Vec<String> = vec![
        format!("class: {}", js_string(&join_classes("pr-video", css_class))),
        "playsinline: true".to_owned(),
    ];
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    if let Some(&b_id) = idx.target_bindings.get(&(el_id, vid_pos, keys::PROP_IMAGE_ASSET_ID)) {
        if let Some(b) = tables.bindings.get(b_id.index()) {
            let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
            props.push(format!("src: () => ({expr})"));
        }
    } else if let Some(src) = find_asset(tables, consts, keys::PROP_IMAGE_ASSET_ID) {
        collector.assets.insert(src.to_owned());
        props.push(format!("src: {}", ctx.string_lit(src)));
    }
    if let Some(&b_id) = idx.target_bindings.get(&(el_id, vid_pos, keys::PROP_VIDEO_POSTER_ASSET_ID)) {
        if let Some(b) = tables.bindings.get(b_id.index()) {
            let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
            props.push(format!("poster: () => ({expr})"));
        }
    } else if let Some(poster) = find_asset(tables, consts, keys::PROP_VIDEO_POSTER_ASSET_ID) {
        collector.assets.insert(poster.to_owned());
        props.push(format!("poster: {}", ctx.string_lit(poster)));
    }
    if find_bool(consts, keys::PROP_VIDEO_AUTOPLAY) == Some(true)
        || find_uint(consts, keys::PROP_VIDEO_AUTOPLAY) == Some(1)
    {
        props.push("autoplay: true".to_owned());
    }
    if find_bool(consts, keys::PROP_VIDEO_LOOP) == Some(true) {
        props.push("loop: true".to_owned());
    }
    if find_bool(consts, keys::PROP_VIDEO_MUTED) == Some(true) {
        props.push("muted: true".to_owned());
    }
    if let Some(p_expr) = find_binding_expr(tables, bindings, &["paused"], ctx) {
        props.push(format!("paused: () => Boolean({p_expr})"));
    }
    if let Some(m_expr) = find_binding_expr(tables, bindings, &["muted"], ctx) {
        props.push(format!("muted: () => Boolean({m_expr})"));
    }
    for (ev, js_prop, payload) in [
        (words::VIDEO_ENDED, "onEnded", "[]"),
        (words::VIDEO_PAUSE, "onPause", "[]"),
        (words::VIDEO_PLAYING, "onPlaying", "[]"),
        (words::VIDEO_TIMEUPDATE, "onTimeupdate", "[Number(e.target.currentTime ?? 0)]"),
        (words::VIDEO_DURATIONCHANGE, "onDurationchange", "[Number(e.target.duration ?? 0)]"),
    ] {
        if let Some(cb) = emit_handler_callback(tables, handlers, ev, payload, ctx) {
            props.push(format!("{js_prop}: (e) => ({cb})(e)"));
        }
    }
    let app_styles = collect_app_only_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !app_styles.is_empty() {
        props.push(format!("style: {{ {} }}", app_styles.join(", ")));
    }
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);
    let h_sym = ctx.use_rt("h");
    format!("{h_sym}(\"video\", {{ {} }})", props.join(", "))
}

#[allow(clippy::too_many_arguments)]
fn emit_svg_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> String {
    let mut view_box_attr = "0 0 24 24".to_owned();
    let mut preserve_aspect_ratio: Option<String> = None;
    for obj in objects {
        if obj.kind != keys::TYPE_NODE {
            continue;
        }
        let nc = object_constants(tables, obj);
        if let (Some(vb_w), Some(vb_h)) = (
            find_number(nc, keys::PROP_SVG_VIEWBOX_W),
            find_number(nc, keys::PROP_SVG_VIEWBOX_H),
        ) && vb_w > 0.0
            && vb_h > 0.0
        {
            let vb_x = find_number(nc, keys::PROP_SVG_VIEWBOX_X).unwrap_or(0.0);
            let vb_y = find_number(nc, keys::PROP_SVG_VIEWBOX_Y).unwrap_or(0.0);
            view_box_attr = format!(
                "{} {} {} {}",
                js_number(f64::from(vb_x)),
                js_number(f64::from(vb_y)),
                js_number(f64::from(vb_w)),
                js_number(f64::from(vb_h)),
            );
            let fit_mode = find_uint(nc, keys::PROP_SVG_FIT_MODE).unwrap_or(keys::SVG_FIT_MODE_MEET);
            if fit_mode == keys::SVG_FIT_MODE_FILL {
                preserve_aspect_ratio = Some("none".to_owned());
            } else {
                let align_x = find_number(nc, keys::PROP_SVG_ALIGN_X).unwrap_or(0.5);
                let align_y = find_number(nc, keys::PROP_SVG_ALIGN_Y).unwrap_or(0.5);
                let ax = if align_x <= 0.25 {
                    "xMin"
                } else if align_x >= 0.75 {
                    "xMax"
                } else {
                    "xMid"
                };
                let ay = if align_y <= 0.25 {
                    "YMin"
                } else if align_y >= 0.75 {
                    "YMax"
                } else {
                    "YMid"
                };
                let ms = if fit_mode == keys::SVG_FIT_MODE_SLICE { "slice" } else { "meet" };
                let par = format!("{ax}{ay} {ms}");
                if par != "xMidYMid meet" {
                    preserve_aspect_ratio = Some(par);
                }
            }
            break;
        }
    }
    let mut props: Vec<String> = vec![
        format!("class: {}", js_string(&join_classes("pr-svg", css_class))),
        format!("viewBox: {}", js_string(&view_box_attr)),
    ];
    if let Some(par) = preserve_aspect_ratio {
        props.push(format!("preserveAspectRatio: {}", js_string(&par)));
    }
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    let style_entries = collect_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !style_entries.is_empty() {
        props.push(format!("style: {{ {} }}", style_entries.join(", ")));
    }
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);
    let h_sym = ctx.use_rt("h");
    let mut paths: Vec<String> = Vec::new();
    for (pos, obj) in objects.iter().enumerate() {
        if obj.kind != keys::TYPE_POINTS_PATH {
            continue;
        }
        let mut d = String::new();
        let mut first = true;
        for v in objects {
            if v.parent == Some(pos as u32)
                && (v.kind == keys::TYPE_STRAIGHT_VERTEX || v.kind == keys::TYPE_CUBIC_DETACHED_VERTEX)
            {
                let vc = object_constants(tables, v);
                let x = find_number(vc, keys::PROP_VERTEX_X).unwrap_or(0.0);
                let y = find_number(vc, keys::PROP_VERTEX_Y).unwrap_or(0.0);
                let cmd = if first { "M" } else { "L" };
                first = false;
                let _ = write!(d, "{cmd}{} {} ", js_number(f64::from(x)), js_number(f64::from(y)));
            }
        }
        if find_bool(object_constants(tables, obj), keys::PROP_POINTS_IS_CLOSED) == Some(true) && !d.is_empty() {
            d.push('Z');
        }
        if !d.is_empty() {
            let d_lit = ctx.string_lit(d.trim());
            paths.push(format!("{h_sym}(\"path\", {{ d: {d_lit}, fill: \"currentColor\" }})"));
        }
    }
    if paths.is_empty() {
        format!("{h_sym}(\"svg\", {{ {} }})", props.join(", "))
    } else {
        format!("{h_sym}(\"svg\", {{ {} }}, {})", props.join(", "), paths.join(", "))
    }
}

fn emit_children_only(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let children = collect_child_elements_and_regions(tables, idx, el_id, css, collector, ctx);
    if children.is_empty() {
        "null".to_owned()
    } else if children.len() == 1 {
        children.into_iter().next().unwrap_or_else(|| "null".to_owned())
    } else {
        format!("[{}]", children.join(", "))
    }
}

#[allow(clippy::too_many_arguments)]
fn collect_element_children(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> Vec<String> {
    let mut children: Vec<String> = Vec::new();

    // Text runs inside this element (`TextValueRunBase`)
    for (pos, obj) in objects.iter().enumerate() {
        if obj.kind != keys::TYPE_TEXT_VALUE_RUN {
            continue;
        }
        if let Some(&b_id) = idx.target_bindings.get(&(el_id, pos as u32, keys::PROP_TEXT_RUN_TEXT)) {
            if let Some(b) = tables.bindings.get(b_id.index()) {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                let text_sym = ctx.use_rt("text");
                children.push(format!("{text_sym}(() => ({expr}))"));
                continue;
            }
        }
        let consts = object_constants(tables, obj);
        if let Some(static_text) = find_text(tables, consts, keys::PROP_TEXT_RUN_TEXT) {
            if !static_text.is_empty() {
                let text_sym = ctx.use_rt("text");
                let lit = ctx.string_lit(static_text);
                children.push(format!("{text_sym}({lit})"));
            }
        }
    }

    children.extend(collect_child_elements_and_regions(tables, idx, el_id, css, collector, ctx));
    children
}

#[derive(Clone, Copy, Debug)]
enum ChildItem {
    Element(ElementId),
    Region(RegionId),
}

/// Orders static child elements and seated regions faithfully by `seat.after`
/// and `seat.order`: regions with `after == None` sit before the first static
/// element; regions with `after == Some(oid)` sit immediately after the static
/// element owning `oid`.
fn order_elements_and_regions(
    idx: &ComponentIndex<'_>,
    static_els: &[ElementId],
    regions: &[(Option<ObjectId>, u32, RegionId)],
) -> Vec<ChildItem> {
    let mut leading: Vec<(u32, RegionId)> = Vec::new();
    let mut after_el: BTreeMap<ElementId, Vec<(u32, RegionId)>> = BTreeMap::new();
    let mut unanchored: Vec<(u32, RegionId)> = Vec::new();
    let static_set: BTreeSet<ElementId> = static_els.iter().copied().collect();

    for &(after, order, rid) in regions {
        match after {
            None => leading.push((order, rid)),
            Some(oid) => {
                if let Some(&owner_el) = idx.obj_to_el.get(&oid) {
                    if static_set.contains(&owner_el) {
                        after_el.entry(owner_el).or_default().push((order, rid));
                    } else {
                        unanchored.push((order, rid));
                    }
                } else {
                    unanchored.push((order, rid));
                }
            }
        }
    }
    leading.sort_by_key(|(order, rid)| (*order, rid.0));
    unanchored.sort_by_key(|(order, rid)| (*order, rid.0));
    for bucket in after_el.values_mut() {
        bucket.sort_by_key(|(order, rid)| (*order, rid.0));
    }

    let mut out = Vec::with_capacity(static_els.len().saturating_add(regions.len()));
    for (_, rid) in leading {
        out.push(ChildItem::Region(rid));
    }
    for &el_id in static_els {
        out.push(ChildItem::Element(el_id));
        if let Some(bucket) = after_el.get(&el_id) {
            for &(_, rid) in bucket {
                out.push(ChildItem::Region(rid));
            }
        }
    }
    for (_, rid) in unanchored {
        out.push(ChildItem::Region(rid));
    }
    out
}

fn collect_child_elements_and_regions(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> Vec<String> {
    let static_els = idx.el_children.get(&el_id).map(Vec::as_slice).unwrap_or(&[]);
    let child_regs = idx.el_regions.get(&el_id).map(Vec::as_slice).unwrap_or(&[]);
    order_elements_and_regions(idx, static_els, child_regs)
        .into_iter()
        .map(|item| match item {
            ChildItem::Element(child_el) => emit_element(tables, idx, child_el, css, collector, ctx),
            ChildItem::Region(rid) => emit_region(tables, idx, rid, css, collector, ctx),
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn build_common_props_vec(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    el_name: Option<&str>,
    base_cls: &str,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> Vec<String> {
    let mut props: Vec<String> = Vec::new();
    let cls = join_classes(base_cls, css_class);
    props.push(format!("class: {}", js_string(&cls)));

    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }

    // Reactive or static disabled / aria-label / checked
    let sem_obj = objects.iter().find(|o| o.kind == keys::TYPE_SEMANTIC_DATA);
    if let Some(dis_expr) = find_binding_expr(tables, bindings, &[primer_plan::DISABLED_KEY, words::CONTROL_DISABLED], ctx) {
        props.push(format!("disabled: () => Boolean({dis_expr})"));
    } else if let Some(sem) = sem_obj {
        if find_bool(object_constants(tables, sem), keys::PROP_SEMANTIC_IS_DISABLED) == Some(true) {
            props.push("disabled: true".to_owned());
        }
    }
    if let Some(lbl_expr) = find_binding_expr(tables, bindings, &[words::CONTROL_LABEL, "label"], ctx) {
        props.push(format!("\"aria-label\": () => ({lbl_expr})"));
    } else if let Some(sem) = sem_obj {
        if let Some(lbl) = find_text(tables, object_constants(tables, sem), keys::PROP_SEMANTIC_LABEL) {
            if !lbl.is_empty() {
                props.push(format!("\"aria-label\": {}", ctx.string_lit(lbl)));
            }
        }
    }
    if let Some(chk_expr) = find_binding_expr(tables, bindings, &["checked", words::CONTROL_CHECKED], ctx) {
        props.push(format!("\"aria-checked\": () => (Boolean({chk_expr}) ? \"true\" : \"false\")"));
    }

    // Dynamic inline style overrides (including app-profile reactive styles & CSS custom properties).
    let style_entries = collect_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !style_entries.is_empty() {
        props.push(format!("style: {{ {} }}", style_entries.join(", ")));
    }

    // Tap / press handler -> onClick
    if let Some(tap_cb) = emit_handler_callback(tables, handlers, primer_plan::TAP_EVENT, "[]", ctx) {
        props.push(format!("onClick: (e) => ({tap_cb})(e)"));
    }

    push_focus_and_blur_props(tables, bindings, handlers, &mut props, ctx);

    // App-profile overlays, `data-*` attributes, hatch marker, desktop events,
    // haptic tracks, and presentation/exit motion attributes.
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);

    props
}

fn push_focus_and_blur_props(
    tables: &Tables,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    props: &mut Vec<String>,
    ctx: &mut EmitCtx,
) {
    if let Some(focus_expr) = find_binding_expr(tables, bindings, &[primer_plan::FOCUS_KEY], ctx) {
        props.push(format!("focus: () => Boolean({focus_expr})"));
    }
    if let Some(blur_cb) = emit_handler_callback(tables, handlers, primer_plan::BLUR_EVENT, "[]", ctx) {
        props.push(format!("onBlur: (e) => ({blur_cb})(e)"));
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_overlay_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    ov: &primer_plan::OverlayRow,
    anc_var: &str,
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    css: &mut CssEmitter,
    collector: &mut ViewManifestCollector,
    ctx: &mut EmitCtx,
) -> String {
    let mut props: Vec<String> = Vec::new();
    props.push(format!("class: {}", js_string(&join_classes("pr-overlay", css_class))));
    if let Some(name) = el_name {
        props.push(format!("id: {}", emit_id_expr(idx, name)));
        props.push(format!("\"data-pr-id\": {}", js_string(name)));
    }
    props.push(format!("anchor: {anc_var}"));
    props.push(format!("placement: {}", js_string(ov.placement.as_str())));
    props.push(format!("offset: {}", js_number(f64::from(ov.offset))));
    props.push(format!("flip: {}", ov.flip));
    props.push(format!("trapFocus: {}", ov.trap_focus));
    if let Some(tap_cb) = emit_handler_callback(tables, handlers, primer_plan::TAP_EVENT, "[]", ctx) {
        props.push(format!("onClick: (e) => ({tap_cb})(e)"));
    }
    if let Some(dismiss_cb) = emit_handler_callback(tables, handlers, primer_plan::DISMISS_EVENT, "[]", ctx) {
        props.push(format!("onDismiss: (e) => ({dismiss_cb})(e)"));
    }
    let style_entries = collect_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !style_entries.is_empty() {
        props.push(format!("style: {{ {} }}", style_entries.join(", ")));
    }
    push_app_element_props(tables, idx, el_id, objects, handlers, &mut props, ctx);

    let children = collect_element_children(tables, idx, el_id, objects, css, collector, ctx);
    let overlay_sym = ctx.use_rt("overlay");
    if children.is_empty() {
        format!("{overlay_sym}({{ {} }})", props.join(", "))
    } else {
        format!("{overlay_sym}({{ {} }}, {})", props.join(", "), children.join(", "))
    }
}

fn push_presentation_motion_props(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    props: &mut Vec<String>,
    ctx: &mut EmitCtx,
) {
    if let Some(shared) = tables
        .shared_elements
        .iter()
        .find(|row| row.target == primer_plan::SharedElementTarget::Element(el_id))
    {
        match shared.key {
            primer_plan::SharedElementKey::Static(sid) => {
                if let Some(key_str) = tables.string(sid)
                    && !key_str.is_empty()
                {
                    props.push(format!("\"data-shared-element\": {}", js_string(key_str)));
                }
            }
            primer_plan::SharedElementKey::Binding(bid) => {
                if let Some(b) = tables.bindings.get(bid.index()) {
                    let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                    props.push(format!(
                        "\"data-shared-element\": () => {{ const _se = String({expr}); return _se.length > 0 ? _se : null; }}"
                    ));
                }
            }
        }
    }

    if let Some((exit_idx, exit)) = tables
        .exit_animations
        .iter()
        .enumerate()
        .find(|(_, row)| row.element == el_id)
    {
        let start = exit.objects.start as usize;
        let end = exit.objects.end().unwrap_or(exit.objects.start) as usize;
        let mut duration_ms = 250u32;
        if let Some(objs) = tables.exit_objects.get(start..end)
            && let Some(anim) = objs.get(exit.definition as usize)
        {
            let c_start = anim.constants.start as usize;
            let c_end = anim.constants.end().unwrap_or(anim.constants.start) as usize;
            if let Some(consts) = tables.exit_constants.get(c_start..c_end) {
                let fps = find_uint(consts, keys::PROP_ANIMATION_FPS).unwrap_or(60).max(1);
                let duration = find_uint(consts, keys::PROP_ANIMATION_DURATION).unwrap_or(15);
                let speed = find_number(consts, keys::PROP_ANIMATION_SPEED).unwrap_or(1.0);
                let enable_work_area =
                    find_bool(consts, keys::PROP_ANIMATION_ENABLE_WORK_AREA).unwrap_or(false);
                let work_start = find_uint(consts, keys::PROP_ANIMATION_WORK_START).unwrap_or(0);
                let work_end =
                    find_uint(consts, keys::PROP_ANIMATION_WORK_END).unwrap_or(duration);
                let span_frames = if enable_work_area {
                    work_end.saturating_sub(work_start)
                } else {
                    duration
                };
                duration_ms = if speed.is_finite() && speed.abs() > 1e-6 {
                    ((f64::from(span_frames) / f64::from(fps)) * 1000.0
                        / f64::from(speed.abs()))
                        .round()
                        .clamp(0.0, f64::from(u32::MAX)) as u32
                } else {
                    0
                };
            }
        }
        props.push(format!("\"data-pr-exit-kf\": {}", js_string(&format!("pr-kf-x{exit_idx}"))));
        props.push(format!("\"data-pr-exit-ms\": {}", js_string(&duration_ms.to_string())));
    }

    let push_pres_follow_attrs = |props: &mut Vec<String>, entries: &[(String, f32, f32)], kf_attr: &str, range_attr: &str| {
        if entries.is_empty() {
            return;
        }
        let kfs: Vec<&str> = entries.iter().map(|(kf, _, _)| kf.as_str()).collect();
        props.push(format!("\"{kf_attr}\": {}", js_string(&kfs.join(","))));
        if entries.iter().any(|(_, s, e)| s.abs() > 1e-6 || (*e - 1.0).abs() > 1e-6) {
            let ranges: Vec<String> = entries
                .iter()
                .map(|(_, s, e)| {
                    format!(
                        "{} {}",
                        js_number(f32_to_clean_f64(*s)),
                        js_number(f32_to_clean_f64(*e))
                    )
                })
                .collect();
            props.push(format!("\"{range_attr}\": {}", js_string(&ranges.join(","))));
        }
    };
    if let Some(entries) = idx.pres_follows.get(&(el_id, keys::FOLLOW_AXIS_PRESENTATION)) {
        push_pres_follow_attrs(props, entries, "data-pr-pres-kf", "data-pr-pres-range");
    }
    if let Some(entries) = idx.pres_follows.get(&(el_id, keys::FOLLOW_AXIS_PRESENTATION_COVER)) {
        push_pres_follow_attrs(props, entries, "data-pr-pres-cover-kf", "data-pr-pres-cover-range");
    }
}

/// Extracts DOM-admitted `KeyFrameHaptic` tracks owned by `el_id` from
/// `Tables::motions`, decoupled from CSS `@keyframes` emission and reduced-motion
/// collapse so haptic-only blocks and delayed pulses run on `nux-web-rt`'s
/// independent JS haptic clock after mount or hydration adoption succeeds.
fn push_haptic_track_props(tables: &Tables, el_id: ElementId, props: &mut Vec<String>) {
    struct AnimMeta<'a> {
        part_pos: u32,
        name: &'a str,
        fps: u32,
        duration: u32,
        speed: f32,
        loop_mode: u32,
        enable_work_area: bool,
        work_start: u32,
        work_end: u32,
        pulses: Vec<(f64, u32, f64)>,
    }

    let mut tracks_js: Vec<String> = Vec::new();
    for (motion_idx, motion) in tables.motions.iter().enumerate() {
        if is_complex_state_machine_motion(tables, motion) {
            continue;
        }
        let t_start = motion.targets.start as usize;
        let t_end = motion.targets.end().unwrap_or(motion.targets.start) as usize;
        let Some(targets) = tables.motion_targets.get(t_start..t_end) else {
            continue;
        };
        let has_el_target = targets.iter().any(|t| {
            matches!(t.target, primer_plan::MotionTarget::Made { element, .. } if element == el_id)
        });
        if !has_el_target {
            continue;
        }
        let p_start = motion.parts.start as usize;
        let p_end = motion.parts.end().unwrap_or(motion.parts.start) as usize;
        let Some(parts) = tables.motion_parts.get(p_start..p_end) else {
            continue;
        };

        let mut wait_delays: BTreeMap<&str, f64> = BTreeMap::new();
        let mut state_speeds: BTreeMap<u32, f32> = BTreeMap::new();
        let mut anims: Vec<AnimMeta<'_>> = Vec::new();
        let mut current_anim_idx: Option<usize> = None;
        let mut current_target_matches = false;

        for (part_idx, part) in parts.iter().enumerate() {
            let part_pos = u32::try_from(part_idx).unwrap_or(u32::MAX);
            let c_start = part.constants.start as usize;
            let c_end = part.constants.end().unwrap_or(part.constants.start) as usize;
            let consts = tables.motion_constants.get(c_start..c_end).unwrap_or(&[]);
            match part.kind {
                keys::TYPE_LINEAR_ANIMATION => {
                    let name = find_text(tables, consts, keys::PROP_ANIMATION_NAME).unwrap_or("");
                    let fps = find_uint(consts, keys::PROP_ANIMATION_FPS).unwrap_or(60).max(1);
                    let duration = find_uint(consts, keys::PROP_ANIMATION_DURATION).unwrap_or(0);
                    let speed = find_number(consts, keys::PROP_ANIMATION_SPEED).unwrap_or(1.0);
                    let loop_mode = find_uint(consts, keys::PROP_ANIMATION_LOOP).unwrap_or(0);
                    let enable_work_area =
                        find_bool(consts, keys::PROP_ANIMATION_ENABLE_WORK_AREA).unwrap_or(false);
                    let work_start = find_uint(consts, keys::PROP_ANIMATION_WORK_START).unwrap_or(0);
                    let work_end =
                        find_uint(consts, keys::PROP_ANIMATION_WORK_END).unwrap_or(duration);
                    if let Some(base) = name.strip_suffix(".wait") {
                        let delay_ms = (f64::from(duration) / f64::from(fps)) * 1000.0;
                        if delay_ms > 0.0 {
                            wait_delays.insert(base, delay_ms);
                        }
                    }
                    let idx = anims.len();
                    anims.push(AnimMeta {
                        part_pos,
                        name,
                        fps,
                        duration,
                        speed,
                        loop_mode,
                        enable_work_area,
                        work_start,
                        work_end,
                        pulses: Vec::new(),
                    });
                    current_anim_idx = Some(idx);
                    current_target_matches = false;
                }
                keys::TYPE_ANIMATION_STATE => {
                    let anim_pos = consts
                        .iter()
                        .find_map(|c| {
                            (c.property == keys::PROP_ANIMATION_STATE_ANIMATION_ID)
                                .then_some(match c.value {
                                    EngineValue::Object(pos) => Some(pos),
                                    _ => None,
                                })
                                .flatten()
                        })
                        .or_else(|| find_uint(consts, keys::PROP_ANIMATION_STATE_ANIMATION_ID));
                    if let Some(anim_pos) = anim_pos
                        && let Some(speed) = find_number(consts, keys::PROP_ADVANCEABLE_STATE_SPEED)
                    {
                        state_speeds.insert(anim_pos, speed);
                    }
                }
                keys::TYPE_KEYED_OBJECT => {
                    let slot = find_uint(consts, keys::PROP_KEYED_OBJECT_ID);
                    current_target_matches = slot
                        .and_then(|s| targets.get(s as usize))
                        .is_some_and(|t| {
                            matches!(t.target, primer_plan::MotionTarget::Made { element, .. } if element == el_id)
                        });
                }
                keys::TYPE_KEYFRAME_HAPTIC if current_target_matches => {
                    if let Some(anim_idx) = current_anim_idx
                        && let Some(anim) = anims.get_mut(anim_idx)
                    {
                        let frame = find_uint(consts, keys::PROP_KEYFRAME_FRAME)
                            .map(f64::from)
                            .or_else(|| {
                                find_number(consts, keys::PROP_KEYFRAME_FRAME).map(f64::from)
                            })
                            .unwrap_or(0.0);
                        let duration_ms =
                            find_uint(consts, keys::PROP_KEYFRAME_HAPTIC_DURATION_MS).unwrap_or(30);
                        let intensity = f32_to_clean_f64(
                            find_number(consts, keys::PROP_KEYFRAME_HAPTIC_INTENSITY)
                                .unwrap_or(0.5)
                                .clamp(0.0, 1.0),
                        );
                        anim.pulses.push((frame, duration_ms, intensity));
                    }
                }
                _ => {}
            }
        }

        for (anim_sub_idx, anim) in anims.into_iter().enumerate() {
            if anim.pulses.is_empty() {
                continue;
            }
            let start_frame = if anim.enable_work_area { anim.work_start } else { 0 };
            let end_frame = if anim.enable_work_area { anim.work_end } else { anim.duration };
            let start_f = f64::from(start_frame);
            let end_f = f64::from(end_frame);
            let fps_f = f64::from(anim.fps.max(1));
            let state_speed = state_speeds.get(&anim.part_pos).copied().unwrap_or(1.0);
            let effective_speed = anim.speed * state_speed;
            let delay_ms = wait_delays.get(anim.name).copied().unwrap_or(0.0);
            let (duration_ms, loop_str, mut resolved): (f64, &str, Vec<(f64, u32, f64)>) =
                if !effective_speed.is_finite() || effective_speed.abs() <= 1e-6 {
                    // Frozen playback (`speed=0`): never scale by 1e6; only pulses sitting at
                    // `start_frame` fire on fresh entry, matching `nux-engine`'s zero-speed rule.
                    let at_start = anim
                        .pulses
                        .into_iter()
                        .filter(|(frame, _, _)| (*frame - start_f).abs() <= 1e-4)
                        .map(|(_, dur, intensity)| (0.0, dur, intensity))
                        .collect();
                    (0.0, "once", at_start)
                } else {
                    let abs_speed = f64::from(effective_speed.abs());
                    let reverse = effective_speed < 0.0;
                    let dur_ms = ((end_f - start_f).max(0.0) / fps_f) * 1000.0 / abs_speed;
                    let mode_str = match anim.loop_mode {
                        1 => "loop",
                        2 => "alternate",
                        _ => "once",
                    };
                    let pulses = anim
                        .pulses
                        .into_iter()
                        .filter(|(frame, _, _)| *frame >= start_f - 1e-4 && *frame <= end_f + 1e-4)
                        .map(|(frame, dur, intensity)| {
                            let delta_frames = if reverse {
                                (end_f - frame).max(0.0)
                            } else {
                                (frame - start_f).max(0.0)
                            };
                            let at_ms = (delta_frames / fps_f) * 1000.0 / abs_speed;
                            (at_ms, dur, intensity)
                        })
                        .collect();
                    (dur_ms, mode_str, pulses)
                };
            if resolved.is_empty() {
                continue;
            }
            resolved.sort_by(|a, b| a.0.total_cmp(&b.0));
            let pulses_js: Vec<String> = resolved
                .into_iter()
                .map(|(at_ms, dur, intensity)| {
                    format!(
                        "{{ atMs: {}, durationMs: {dur}, intensity: {} }}",
                        js_number(at_ms),
                        js_number(intensity),
                    )
                })
                .collect();
            let track_id = if anim_sub_idx == 0 {
                format!("m{motion_idx}")
            } else {
                format!("m{motion_idx}_{anim_sub_idx}")
            };
            tracks_js.push(format!(
                "{{ id: {}, delayMs: {}, durationMs: {}, loop: {}, pulses: [{}] }}",
                js_string(&track_id),
                js_number(delay_ms),
                js_number(duration_ms),
                js_string(loop_str),
                pulses_js.join(", "),
            ));
        }
    }

    if !tracks_js.is_empty() {
        props.push(format!("hapticTracks: [{}]", tracks_js.join(", ")));
    }
    push_exit_haptic_track_props(tables, el_id, props);
    push_presentation_haptic_track_props(tables, el_id, props);
}

/// Extracts DOM-admitted exit `KeyFrameHaptic` tracks owned by `el_id` from
/// `Tables::exit_animations` (matching either a leaving root `row.element == el_id`
/// or a descendant `ExitTargetRow` inside a grouped exit).
fn push_exit_haptic_track_props(tables: &Tables, el_id: ElementId, props: &mut Vec<String>) {
    let mut tracks_js: Vec<String> = Vec::new();
    for (exit_idx, exit) in tables.exit_animations.iter().enumerate() {
        let t_start = exit.targets.start as usize;
        let t_end = exit.targets.end().unwrap_or(exit.targets.start) as usize;
        let Some(targets) = tables.exit_targets.get(t_start..t_end) else {
            continue;
        };
        if !targets.iter().any(|t| t.element == el_id) {
            continue;
        }
        let o_start = exit.objects.start as usize;
        let o_end = exit.objects.end().unwrap_or(exit.objects.start) as usize;
        let Some(objs) = tables.exit_objects.get(o_start..o_end) else {
            continue;
        };
        let Some(anim_obj) = objs.get(exit.definition as usize) else {
            continue;
        };
        let a_start = anim_obj.constants.start as usize;
        let a_end = anim_obj.constants.end().unwrap_or(anim_obj.constants.start) as usize;
        let anim_consts = tables.exit_constants.get(a_start..a_end).unwrap_or(&[]);
        let fps = find_uint(anim_consts, keys::PROP_ANIMATION_FPS).unwrap_or(60).max(1);
        let duration = find_uint(anim_consts, keys::PROP_ANIMATION_DURATION).unwrap_or(0);
        let speed = find_number(anim_consts, keys::PROP_ANIMATION_SPEED).unwrap_or(1.0);
        let enable_work_area =
            find_bool(anim_consts, keys::PROP_ANIMATION_ENABLE_WORK_AREA).unwrap_or(false);
        let work_start = find_uint(anim_consts, keys::PROP_ANIMATION_WORK_START).unwrap_or(0);
        let work_end = find_uint(anim_consts, keys::PROP_ANIMATION_WORK_END).unwrap_or(duration);

        let mut pulses: Vec<(f64, u32, f64)> = Vec::new();
        let mut current_target_matches = false;
        for obj in objs {
            let c_start = obj.constants.start as usize;
            let c_end = obj.constants.end().unwrap_or(obj.constants.start) as usize;
            let consts = tables.exit_constants.get(c_start..c_end).unwrap_or(&[]);
            match obj.kind {
                keys::TYPE_KEYED_OBJECT => {
                    let slot = find_uint(consts, keys::PROP_KEYED_OBJECT_ID);
                    current_target_matches = slot
                        .and_then(|s| targets.get(s as usize))
                        .is_some_and(|t| t.element == el_id);
                }
                keys::TYPE_KEYFRAME_HAPTIC if current_target_matches => {
                    let frame = find_uint(consts, keys::PROP_KEYFRAME_FRAME)
                        .map(f64::from)
                        .or_else(|| find_number(consts, keys::PROP_KEYFRAME_FRAME).map(f64::from))
                        .unwrap_or(0.0);
                    let duration_ms =
                        find_uint(consts, keys::PROP_KEYFRAME_HAPTIC_DURATION_MS).unwrap_or(30);
                    let intensity = f32_to_clean_f64(
                        find_number(consts, keys::PROP_KEYFRAME_HAPTIC_INTENSITY)
                            .unwrap_or(0.5)
                            .clamp(0.0, 1.0),
                    );
                    pulses.push((frame, duration_ms, intensity));
                }
                _ => {}
            }
        }
        if pulses.is_empty() {
            continue;
        }
        let start_frame = if enable_work_area { work_start } else { 0 };
        let end_frame = if enable_work_area { work_end } else { duration };
        let start_f = f64::from(start_frame);
        let end_f = f64::from(end_frame);
        let fps_f = f64::from(fps.max(1));
        let (duration_ms, mut resolved): (f64, Vec<(f64, u32, f64)>) =
            if !speed.is_finite() || speed.abs() <= 1e-6 {
                let at_start = pulses
                    .into_iter()
                    .filter(|(frame, _, _)| (*frame - start_f).abs() <= 1e-4)
                    .map(|(_, dur, intensity)| (0.0, dur, intensity))
                    .collect();
                (0.0, at_start)
            } else {
                let abs_speed = f64::from(speed.abs());
                let reverse = speed < 0.0;
                let dur_ms = ((end_f - start_f).max(0.0) / fps_f) * 1000.0 / abs_speed;
                let mapped = pulses
                    .into_iter()
                    .filter(|(frame, _, _)| *frame >= start_f - 1e-4 && *frame <= end_f + 1e-4)
                    .map(|(frame, dur, intensity)| {
                        let delta_frames = if reverse {
                            (end_f - frame).max(0.0)
                        } else {
                            (frame - start_f).max(0.0)
                        };
                        let at_ms = (delta_frames / fps_f) * 1000.0 / abs_speed;
                        (at_ms, dur, intensity)
                    })
                    .collect();
                (dur_ms, mapped)
            };
        if resolved.is_empty() {
            continue;
        }
        resolved.sort_by(|a, b| a.0.total_cmp(&b.0));
        let pulses_js: Vec<String> = resolved
            .into_iter()
            .map(|(at_ms, dur, intensity)| {
                format!(
                    "{{ atMs: {}, durationMs: {dur}, intensity: {} }}",
                    js_number(at_ms),
                    js_number(intensity),
                )
            })
            .collect();
        tracks_js.push(format!(
            "{{ id: {}, delayMs: 0, durationMs: {}, loop: \"once\", pulses: [{}] }}",
            js_string(&format!("x{exit_idx}")),
            js_number(duration_ms),
            pulses_js.join(", "),
        ));
    }

    if !tracks_js.is_empty() {
        props.push(format!("exitHapticTracks: [{}]", tracks_js.join(", ")));
    }
}

/// Extracts DOM-admitted `-primer-presentation` follow `KeyFrameHaptic` tracks
/// owned by `el_id` from `Tables::follows`.
fn push_presentation_haptic_track_props(tables: &Tables, el_id: ElementId, props: &mut Vec<String>) {
    let mut tracks_js: Vec<String> = Vec::new();
    for (follow_idx, follow) in tables.follows.iter().enumerate() {
        if !matches!(follow.source, primer_plan::FollowRef::Presentation) {
            continue;
        }
        let t_start = follow.targets.start as usize;
        let t_end = follow.targets.end().unwrap_or(follow.targets.start) as usize;
        let Some(targets) = tables.follow_targets.get(t_start..t_end) else {
            continue;
        };
        let has_el_target = targets.iter().any(|t| {
            matches!(t.target, primer_plan::FollowRef::Made { element, .. } if element == el_id)
        });
        if !has_el_target {
            continue;
        }
        let p_start = follow.parts.start as usize;
        let p_end = follow.parts.end().unwrap_or(follow.parts.start) as usize;
        let Some(parts) = tables.follow_parts.get(p_start..p_end) else {
            continue;
        };

        let mut fps = 60u32;
        let mut duration = 0u32;
        let mut enable_work_area = false;
        let mut work_start = 0u32;
        let mut work_end: Option<u32> = None;
        let mut range_start = 0.0f32;
        let mut range_end = 1.0f32;
        let mut is_cover = false;
        let mut pulses: Vec<(f64, u32, f64)> = Vec::new();
        let mut current_target_matches = false;

        for part in parts {
            let c_start = part.constants.start as usize;
            let c_end = part.constants.end().unwrap_or(part.constants.start) as usize;
            let consts = tables.follow_constants.get(c_start..c_end).unwrap_or(&[]);
            match part.kind {
                keys::TYPE_LINEAR_ANIMATION => {
                    fps = find_uint(consts, keys::PROP_ANIMATION_FPS).unwrap_or(60).max(1);
                    duration = find_uint(consts, keys::PROP_ANIMATION_DURATION).unwrap_or(0);
                    enable_work_area =
                        find_bool(consts, keys::PROP_ANIMATION_ENABLE_WORK_AREA).unwrap_or(false);
                    work_start = find_uint(consts, keys::PROP_ANIMATION_WORK_START).unwrap_or(0);
                    work_end = find_uint(consts, keys::PROP_ANIMATION_WORK_END);
                    current_target_matches = false;
                }
                keys::TYPE_ANIMATION_FOLLOW => {
                    if let Some(axis) = find_uint(consts, keys::PROP_FOLLOW_AXIS) {
                        is_cover = axis == keys::FOLLOW_AXIS_PRESENTATION_COVER;
                    }
                    if let Some(s) = find_number(consts, keys::PROP_FOLLOW_RANGE_START) {
                        range_start = s;
                    }
                    if let Some(e) = find_number(consts, keys::PROP_FOLLOW_RANGE_END) {
                        range_end = e;
                    }
                }
                keys::TYPE_KEYED_OBJECT => {
                    let slot = find_uint(consts, keys::PROP_KEYED_OBJECT_ID);
                    current_target_matches = slot
                        .and_then(|s| targets.get(s as usize))
                        .is_some_and(|t| {
                            matches!(t.target, primer_plan::FollowRef::Made { element, .. } if element == el_id)
                        });
                }
                keys::TYPE_KEYFRAME_HAPTIC if current_target_matches => {
                    let frame = find_uint(consts, keys::PROP_KEYFRAME_FRAME)
                        .map(f64::from)
                        .or_else(|| find_number(consts, keys::PROP_KEYFRAME_FRAME).map(f64::from))
                        .unwrap_or(0.0);
                    let duration_ms =
                        find_uint(consts, keys::PROP_KEYFRAME_HAPTIC_DURATION_MS).unwrap_or(30);
                    let intensity = f32_to_clean_f64(
                        find_number(consts, keys::PROP_KEYFRAME_HAPTIC_INTENSITY)
                            .unwrap_or(0.5)
                            .clamp(0.0, 1.0),
                    );
                    pulses.push((frame, duration_ms, intensity));
                }
                _ => {}
            }
        }

        if pulses.is_empty() {
            continue;
        }
        let fps_f = f64::from(fps.max(1));
        let start_frame = if enable_work_area { work_start } else { 0 };
        let end_frame = if enable_work_area {
            work_end.unwrap_or(duration).max(start_frame)
        } else {
            duration
        };
        let start_sec = f64::from(start_frame) / fps_f;
        let end_sec = f64::from(end_frame) / fps_f;
        let duration_sec = f64::from(end_frame.saturating_sub(start_frame)) / fps_f;

        let mut resolved: Vec<(f64, u32, f64)> = pulses
            .into_iter()
            .map(|(frame, dur, intensity)| (frame / fps_f, dur, intensity))
            .filter(|(at_sec, _, _)| *at_sec >= start_sec - 1e-4 && *at_sec <= end_sec + 1e-4)
            .collect();
        if resolved.is_empty() {
            continue;
        }
        resolved.sort_by(|a, b| a.0.total_cmp(&b.0));
        let pulses_js: Vec<String> = resolved
            .into_iter()
            .map(|(at_sec, dur, intensity)| {
                format!(
                    "{{ atSec: {}, durationMs: {dur}, intensity: {} }}",
                    js_number(at_sec),
                    js_number(intensity),
                )
            })
            .collect();
        let cover_field = if is_cover { " cover: true," } else { "" };
        tracks_js.push(format!(
            "{{ id: {},{cover_field} rangeStart: {}, rangeEnd: {}, startSec: {}, durationSec: {}, pulses: [{}] }}",
            js_string(&format!("f{follow_idx}")),
            js_number(f32_to_clean_f64(range_start)),
            js_number(f32_to_clean_f64(range_end)),
            js_number(start_sec),
            js_number(duration_sec),
            pulses_js.join(", "),
        ));
    }

    if !tracks_js.is_empty() {
        props.push(format!("presentationHapticTracks: [{}]", tracks_js.join(", ")));
    }
}

fn emit_id_expr(idx: &ComponentIndex<'_>, raw_id: &str) -> String {
    if idx.scoped_overlay_ids.contains(raw_id) {
        format!("({} + _ovSfx)", js_string(raw_id))
    } else {
        js_string(raw_id)
    }
}

fn has_inset_shadow(tables: &Tables, objects: &[ElementObjectRow]) -> bool {
    objects.iter().any(|o| {
        o.kind == keys::TYPE_BOX_SHADOW
            && find_bool(object_constants(tables, o), keys::PROP_BOX_SHADOW_INSET) == Some(true)
    })
}

fn is_app_desktop_event(ev_name: &str) -> bool {
    matches!(ev_name, "hover" | "contextmenu" | "dblclick" | "keydown" | "keyup")
}

fn is_host_module_event(ev_name: &str) -> bool {
    matches!(ev_name, "selection" | "change" | "ready" | "fault" | "message")
}

fn layout_css_consts<'a>(tables: &'a Tables, objects: &[ElementObjectRow]) -> &'a [ConstantRow] {
    objects
        .iter()
        .find(|o| o.kind == keys::TYPE_LAYOUT_CSS_STYLE && o.parent == Some(0))
        .map(|o| object_constants(tables, o))
        .unwrap_or(&[])
}

fn detect_host_module_tag<'a>(tables: &'a Tables, objects: &[ElementObjectRow]) -> Option<&'a str> {
    objects
        .iter()
        .find(|o| o.kind == keys::TYPE_HOST_MODULE)
        .and_then(|o| find_text(tables, object_constants(tables, o), keys::PROP_HOST_MODULE_TAG))
}

fn has_popover_or_command_trigger(tables: &Tables, objects: &[ElementObjectRow]) -> bool {
    let css_consts = layout_css_consts(tables, objects);
    find_text(tables, css_consts, keys::PROP_POPOVER_TARGET).is_some()
        || find_text(tables, css_consts, keys::PROP_COMMAND_FOR).is_some()
}

struct DataAttrEntry<'a> {
    name: &'a str,
    html_val_js: String,
    typed_getter_js: String,
}

fn collect_data_attrs<'a>(
    tables: &'a Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    ctx: &mut EmitCtx,
) -> Vec<DataAttrEntry<'a>> {
    let mut out = Vec::new();
    for (pos, obj) in objects.iter().enumerate() {
        if obj.kind != keys::TYPE_DATA_ATTR {
            continue;
        }
        let consts = object_constants(tables, obj);
        let Some(name) = find_text(tables, consts, keys::PROP_DATA_ATTR_NAME) else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let kind_tag = find_uint(consts, keys::PROP_DATA_ATTR_KIND).unwrap_or(keys::DATA_ATTR_KIND_STRING);
        let pos_u32 = u32::try_from(pos).unwrap_or(0);

        if let Some(&b_id) = idx.target_bindings.get(&(el_id, pos_u32, keys::PROP_DATA_ATTR_VALUE)) {
            if let Some(b) = tables.bindings.get(b_id.index()) {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                let (html_val_js, typed_getter_js) = match kind_tag {
                    keys::DATA_ATTR_KIND_NUMBER => (
                        format!("() => String({expr})"),
                        format!("() => Number({expr})"),
                    ),
                    keys::DATA_ATTR_KIND_BOOL => (
                        format!("() => (Boolean({expr}) ? \"true\" : \"false\")"),
                        format!("() => Boolean({expr})"),
                    ),
                    keys::DATA_ATTR_KIND_VALUE => (
                        "\"\"".to_owned(),
                        format!("() => ({expr})"),
                    ),
                    _ => (
                        format!("() => String({expr})"),
                        format!("() => String({expr})"),
                    ),
                };
                out.push(DataAttrEntry { name, html_val_js, typed_getter_js });
                continue;
            }
        }

        // Static constant value.
        let val_const = consts
            .iter()
            .rev()
            .find(|c| c.property == keys::PROP_DATA_ATTR_VALUE)
            .map(|c| &c.value);
        let (html_val_js, typed_getter_js) = match val_const {
            Some(EngineValue::Text(str_id)) => {
                let s = tables.string(*str_id).unwrap_or("");
                let lit = ctx.string_lit(s);
                if kind_tag == keys::DATA_ATTR_KIND_NUMBER {
                    let typed = match s.parse::<f64>() {
                        Ok(n) if n.is_finite() => format!("() => {}", js_number(n)),
                        _ => format!("() => Number({lit})"),
                    };
                    (lit, typed)
                } else {
                    (lit.clone(), format!("() => {lit}"))
                }
            }
            Some(EngineValue::Number(n)) => {
                let num_s = js_number(f64::from(*n));
                (ctx.string_lit(&num_s), format!("() => {num_s}"))
            }
            Some(EngineValue::Bool(b)) => {
                let b_word = if *b { "true" } else { "false" };
                (js_string(b_word), format!("() => {b_word}"))
            }
            _ => ("\"\"".to_owned(), "() => \"\"".to_owned()),
        };
        out.push(DataAttrEntry { name, html_val_js, typed_getter_js });
    }
    out
}

fn collect_dynamic_style_entries(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    objects: &[ElementObjectRow],
    bindings: &[BindingId],
    ctx: &mut EmitCtx,
) -> Vec<String> {
    collect_dynamic_style_entries_filtered(tables, idx, objects, bindings, false, ctx)
}

fn collect_app_only_dynamic_style_entries(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    objects: &[ElementObjectRow],
    bindings: &[BindingId],
    ctx: &mut EmitCtx,
) -> Vec<String> {
    collect_dynamic_style_entries_filtered(tables, idx, objects, bindings, true, ctx)
}

fn collect_dynamic_style_entries_filtered(
    tables: &Tables,
    _idx: &ComponentIndex<'_>,
    objects: &[ElementObjectRow],
    bindings: &[BindingId],
    app_only: bool,
    ctx: &mut EmitCtx,
) -> Vec<String> {
    let has_pseudo_opacity = has_binding_key(tables, bindings, "hover-opacity")
        || has_binding_key(tables, bindings, "active-opacity");
    let shadow_inset = has_inset_shadow(tables, objects);
    let has_explicit_border_style = objects.iter().any(|o| {
        o.kind == keys::TYPE_BOX_BORDER
            && find_uint(object_constants(tables, o), keys::PROP_BOX_BORDER_STYLE).is_some()
    });
    let mut style_entries: Vec<String> = Vec::new();
    for &b_id in bindings {
        let Some(b) = tables.bindings.get(b_id.index()) else {
            continue;
        };
        let key = tables.string(b.key).unwrap_or("");
        match key {
            "opacity" if !app_only => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("opacity: () => String({expr})"));
                if has_pseudo_opacity {
                    style_entries.push(format!("\"--pr-base-opacity\": () => String({expr})"));
                }
            }
            "background-color" if !app_only => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("\"background-color\": () => ({expr})"));
            }
            "color" if !app_only => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("color: () => ({expr})"));
            }
            "border-color" if !app_only => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("\"border-color\": () => ({expr})"));
            }
            "visibility" if !app_only => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("visibility: () => ({expr})"));
            }
            "width"
            | "height"
            | "min-width"
            | "max-width"
            | "min-height"
            | "max-height"
            | "flex-basis"
                if !app_only =>
            {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "{}: () => {{ const _v = ({expr}); if (typeof _v === \"number\") return Math.max(0, _v) + \"px\"; const _s = String(_v); return /^-?\\d+(?:\\.\\d+)?$/.test(_s) ? Math.max(0, Number(_s)) + \"px\" : _s; }}",
                    js_string(key)
                ));
            }
            "aspect-ratio" | "flex" | "flex-grow" | "flex-shrink" if !app_only => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("{}: () => String({expr})", js_string(key)));
            }
            "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "{}: () => {{ const _v = ({expr}); if (typeof _v === \"number\") return Math.max(0, _v) + \"px\"; const _s = String(_v); return /^-?\\d+(?:\\.\\d+)?$/.test(_s) ? Math.max(0, Number(_s)) + \"px\" : _s; }}",
                    js_string(key)
                ));
            }
            "border-width"
            | "border-top-width"
            | "border-right-width"
            | "border-bottom-width"
            | "border-left-width" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "{}: () => {{ const _v = ({expr}); if (typeof _v === \"number\") return Math.max(0, _v) + \"px\"; const _s = String(_v); return /^-?\\d+(?:\\.\\d+)?$/.test(_s) ? Math.max(0, Number(_s)) + \"px\" : _s; }}",
                    js_string(key)
                ));
                if !has_explicit_border_style {
                    let style_prop = match key {
                        "border-top-width" => "border-top-style",
                        "border-right-width" => "border-right-style",
                        "border-bottom-width" => "border-bottom-style",
                        "border-left-width" => "border-left-style",
                        _ => "border-style",
                    };
                    style_entries.push(format!(
                        "{}: () => {{ const _v = ({expr}); const _n = typeof _v === \"number\" ? _v : parseFloat(String(_v)); return Number.isFinite(_n) && _n > 0 ? \"solid\" : \"none\"; }}",
                        js_string(style_prop)
                    ));
                }
            }
            "margin-top"
            | "margin-right"
            | "margin-bottom"
            | "margin-left"
            | "top"
            | "right"
            | "bottom"
            | "left" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "{}: () => {{ const _v = ({expr}); if (typeof _v === \"number\") return _v + \"px\"; const _s = String(_v); return /^-?\\d+(?:\\.\\d+)?$/.test(_s) ? _s + \"px\" : _s; }}",
                    js_string(key)
                ));
            }
            "box-shadow" if !app_only || shadow_inset => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                let inset_prefix = if shadow_inset { "inset " } else { "" };
                style_entries.push(format!(
                    "\"box-shadow\": () => {{ const _s = String({expr}); if (!_s || _s === \"none\") return \"none\"; const _p = _s.split(\" \"); return _p.length >= 5 ? {inset_prefix:?} + _p[0] + \"px \" + _p[1] + \"px \" + _p[2] + \"px \" + _p[3] + \"px \" + _p.slice(4).join(\" \") : _s; }}"
                ));
            }
            "z-index"
            | "flex-wrap"
            | "align-content"
            | "overflow-x"
            | "overflow-y"
            | "font-variant-numeric" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("{}: () => String({expr})", js_string(key)));
            }
            "cursor" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("cursor: () => String({expr})"));
            }
            "row-gap" | "column-gap" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "{}: () => {{ const _s = String({expr}); return /^-?\\d+(?:\\.\\d+)?$/.test(_s) ? _s + \"px\" : _s; }}",
                    js_string(key)
                ));
            }
            "filter" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("filter: () => String({expr})"));
            }
            "backdrop-filter" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                let bf_fn = format!("() => String({expr})");
                style_entries.push(format!("\"backdrop-filter\": {bf_fn}"));
                style_entries.push(format!("\"-webkit-backdrop-filter\": {bf_fn}"));
            }
            "hover-background-color" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("\"--pr-hover-bg\": () => ({expr})"));
            }
            "hover-opacity" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "\"--pr-hover-opacity\": () => {{ const _o = Number({expr}); return _o >= 0 ? String(_o) : \"\"; }}"
                ));
            }
            "hover-color" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "\"--pr-hover-color\": () => {{ const _c = ({expr}); return _c && _c !== \"#00000000\" ? _c : \"\"; }}"
                ));
            }
            "hover-border-color" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("\"--pr-hover-border\": () => ({expr})"));
            }
            "active-background-color" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!("\"--pr-active-bg\": () => ({expr})"));
            }
            "active-opacity" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "\"--pr-active-opacity\": () => {{ const _o = Number({expr}); return _o >= 0 ? String(_o) : \"\"; }}"
                ));
            }
            "active-press-scale" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "\"--pr-active-scale\": () => {{ const _s = Number({expr}); return _s > 0 ? String(_s) : \"\"; }}"
                ));
            }
            "focus-ring-color" => {
                let expr = emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx);
                style_entries.push(format!(
                    "\"--pr-focus-outline\": () => {{ const _c = ({expr}); return _c && _c !== \"#00000000\" ? \"2px solid \" + _c : \"\"; }}"
                ));
            }
            _ => {}
        }
    }
    style_entries
}

#[allow(clippy::too_many_arguments)]
fn push_app_element_props(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    handlers: &[HandlerId],
    props: &mut Vec<String>,
    ctx: &mut EmitCtx,
) {
    push_app_element_props_inner(tables, idx, el_id, objects, handlers, false, props, ctx);
}

#[allow(clippy::too_many_arguments)]
fn push_app_element_props_inner(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    handlers: &[HandlerId],
    skip_keydown: bool,
    props: &mut Vec<String>,
    ctx: &mut EmitCtx,
) {
    push_haptic_track_props(tables, el_id, props);
    {
        let css_consts = layout_css_consts(tables, objects);
        if let Some(mode) = find_text(tables, css_consts, keys::PROP_POPOVER_MODE) {
            props.push(format!("popover: {}", js_string(mode)));
        }
        let popover_target = find_text(tables, css_consts, keys::PROP_POPOVER_TARGET);
        let command_for = find_text(tables, css_consts, keys::PROP_COMMAND_FOR);
        let command_name = find_text(tables, css_consts, keys::PROP_COMMAND_NAME);
        if let Some(target) = popover_target {
            props.push(format!("popovertarget: {}", emit_id_expr(idx, target)));
            if command_for == Some(target) {
                if let Some(action) = match command_name {
                    Some("show-popover") => Some("show"),
                    Some("hide-popover") => Some("hide"),
                    _ => None,
                } {
                    props.push(format!("popovertargetaction: {}", js_string(action)));
                }
            }
        }
        if let Some(target) = command_for {
            props.push(format!("commandfor: {}", emit_id_expr(idx, target)));
        }
        if let Some(cmd) = command_name {
            props.push(format!("command: {}", js_string(cmd)));
        }
        if let Some(hatch_name) = find_text(tables, css_consts, keys::PROP_HATCH_NAME) {
            props.push(format!("\"data-pr-hatch\": {}", js_string(hatch_name)));
        }

        for entry in collect_data_attrs(tables, idx, el_id, objects, ctx) {
            if entry.name.starts_with("data-") {
                props.push(format!("{}: {}", js_string(entry.name), entry.html_val_js));
            }
        }

        push_element_source_attrs(idx, el_id, props);
        push_app_desktop_event_props(tables, handlers, skip_keydown, props, ctx);
    }
    if let Some(anc_var) = idx.anchor_var_for_element(el_id) {
        props.push(format!("anchorName: {anc_var}"));
    }
    push_presentation_motion_props(tables, idx, el_id, props, ctx);
}

fn push_element_source_attrs(
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    props: &mut Vec<String>,
) {
    if idx.element_sources.is_empty() {
        return;
    }
    let Some(&ordinal) = idx.el_ordinals.get(&el_id) else {
        return;
    };
    let Some(meta) = idx.element_sources.get(&(idx.comp_id.0, ordinal)) else {
        return;
    };
    if !meta.src.is_empty() && !props.iter().any(|p| p.starts_with("\"data-pr-src\":")) {
        props.push(format!("\"data-pr-src\": {}", js_string(&meta.src)));
    }
    if !meta.tag.is_empty() && !props.iter().any(|p| p.starts_with("\"data-pr-tag\":")) {
        props.push(format!("\"data-pr-tag\": {}", js_string(&meta.tag)));
    }
    if let Some(ref component) = meta.component
        && !component.is_empty()
        && !props.iter().any(|p| p.starts_with("\"data-pr-component\":"))
    {
        props.push(format!("\"data-pr-component\": {}", js_string(component)));
    }
}

fn push_app_desktop_event_props(
    tables: &Tables,
    handlers: &[HandlerId],
    skip_keydown: bool,
    props: &mut Vec<String>,
    ctx: &mut EmitCtx,
) {
    if let Some(enter_cb) = emit_handler_callback(tables, handlers, "hover", "[true]", ctx) {
        props.push(format!(
            "onPointerenter: (e) => {{ if (e.pointerType !== \"touch\") ({enter_cb})(e); }}"
        ));
    }
    if let Some(leave_cb) = emit_handler_callback(tables, handlers, "hover", "[false]", ctx) {
        props.push(format!(
            "onPointerleave: (e) => {{ if (e.pointerType !== \"touch\") ({leave_cb})(e); }}"
        ));
    }
    if let Some(ctx_cb) = emit_handler_callback(tables, handlers, "contextmenu", "[]", ctx) {
        props.push(format!("onContextmenu: (e) => {{ e.preventDefault(); ({ctx_cb})(e); }}"));
    }
    if let Some(dbl_cb) = emit_handler_callback(tables, handlers, "dblclick", "[]", ctx) {
        props.push(format!("onDblclick: (e) => ({dbl_cb})(e)"));
    }
    if !skip_keydown {
        if let Some(kd_cb) = emit_handler_callback(tables, handlers, "keydown", "[String(e.key ?? \"\")]", ctx) {
            props.push(format!("onKeydown: (e) => ({kd_cb})(e)"));
        }
    }
    if let Some(ku_cb) = emit_handler_callback(tables, handlers, "keyup", "[String(e.key ?? \"\")]", ctx) {
        props.push(format!("onKeyup: (e) => ({ku_cb})(e)"));
    }
}

fn maybe_wrap_app_wrappers(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    mut expr: String,
    ctx: &mut EmitCtx,
) -> String {
    let css_consts = layout_css_consts(tables, objects);
    if let (Some(target_id), Some(cmd_name)) = (
        find_text(tables, css_consts, keys::PROP_COMMAND_FOR),
        find_text(tables, css_consts, keys::PROP_COMMAND_NAME),
    ) {
        let cmd_sym = ctx.use_rt("bindCommand");
        expr = format!(
            "{cmd_sym}({expr}, {}, {})",
            emit_id_expr(idx, target_id),
            js_string(cmd_name)
        );
    }
    if let Some(hatch_name) = find_text(tables, css_consts, keys::PROP_HATCH_NAME) {
        let hatch_sym = ctx.use_rt("hatch");
        let data_entries: Vec<String> = collect_data_attrs(tables, idx, el_id, objects, ctx)
            .into_iter()
            .filter_map(|entry| {
                let key = entry.name.strip_prefix("data-")?;
                Some(format!("{}: {}", js_string(key), entry.typed_getter_js))
            })
            .collect();
        expr = format!(
            "{hatch_sym}({expr}, {}, {{ {} }}, host)",
            js_string(hatch_name),
            data_entries.join(", ")
        );
    }
    expr
}

#[allow(clippy::too_many_arguments)]
fn emit_host_module_element(
    tables: &Tables,
    idx: &ComponentIndex<'_>,
    el_id: ElementId,
    objects: &[ElementObjectRow],
    module_tag: &str,
    el_name: Option<&str>,
    css_class: Option<&str>,
    bindings: &[BindingId],
    handlers: &[HandlerId],
    ctx: &mut EmitCtx,
) -> String {
    let mut opts: Vec<String> = Vec::new();
    let cls = join_classes("pr-box pr-module", css_class);
    opts.push(format!("class: {}", js_string(&cls)));
    if let Some(name) = el_name {
        opts.push(format!("id: {}", emit_id_expr(idx, name)));
    }

    let style_entries = collect_dynamic_style_entries(tables, idx, objects, bindings, ctx);
    if !style_entries.is_empty() {
        opts.push(format!("style: {{ {} }}", style_entries.join(", ")));
    }

    let data_attrs = collect_data_attrs(tables, idx, el_id, objects, ctx);
    let mut dom_attrs: Vec<String> = Vec::new();
    let css_consts = layout_css_consts(tables, objects);
    if let Some(hatch_name) = find_text(tables, css_consts, keys::PROP_HATCH_NAME) {
        dom_attrs.push(format!("\"data-pr-hatch\": {}", js_string(hatch_name)));
    }
    for entry in &data_attrs {
        if entry.name.starts_with("data-") {
            dom_attrs.push(format!("{}: {}", js_string(entry.name), entry.html_val_js));
        }
    }
    push_element_source_attrs(idx, el_id, &mut dom_attrs);
    if let Some(tap_cb) = emit_handler_callback(tables, handlers, primer_plan::TAP_EVENT, "[]", ctx) {
        dom_attrs.push(format!("onClick: (e) => ({tap_cb})(e)"));
    }
    push_app_desktop_event_props(tables, handlers, false, &mut dom_attrs, ctx);
    push_haptic_track_props(tables, el_id, &mut dom_attrs);
    push_presentation_motion_props(tables, idx, el_id, &mut dom_attrs, ctx);
    if !dom_attrs.is_empty() {
        opts.push(format!("attrs: {{ {} }}", dom_attrs.join(", ")));
    }

    if !data_attrs.is_empty() {
        let prop_entries: Vec<String> = data_attrs
            .iter()
            .map(|entry| format!("{}: {}", js_string(entry.name), entry.typed_getter_js))
            .collect();
        opts.push(format!("props: {{ {} }}", prop_entries.join(", ")));
    }

    let mut mod_handlers: Vec<String> = Vec::new();
    let mut emitted_mod_events: std::collections::HashSet<&str> =
        std::collections::HashSet::new();
    for &h_id in handlers {
        let Some(ev_name) = tables
            .handlers
            .get(h_id.index())
            .and_then(|row| tables.string(row.event))
        else {
            continue;
        };
        if matches!(
            ev_name,
            primer_plan::TAP_EVENT | "hover" | "contextmenu" | "dblclick" | "keydown" | "keyup"
        ) || !emitted_mod_events.insert(ev_name)
        {
            continue;
        }
        if let Some(cb) = emit_handler_callback(
            tables,
            handlers,
            ev_name,
            "Array.isArray(e) ? e : (e === undefined ? [] : [e])",
            ctx,
        ) {
            mod_handlers.push(format!("{}: (e) => ({cb})(e)", js_string(ev_name)));
        }
    }
    if !mod_handlers.is_empty() {
        opts.push(format!("handlers: {{ {} }}", mod_handlers.join(", ")));
    }

    opts.push("host".to_owned());
    let sym = ctx.use_rt("hostModule");
    format!("{sym}({}, {{ {} }})", js_string(module_tag), opts.join(", "))
}

fn emit_handler_callback(
    tables: &Tables,
    handlers: &[HandlerId],
    event_name: &str,
    event_params_js: &str,
    ctx: &mut EmitCtx,
) -> Option<String> {
    let h_id = handlers.iter().copied().find(|h| {
        tables
            .handlers
            .get(h.index())
            .and_then(|row| tables.string(row.event))
            == Some(event_name)
    })?;
    let row: &HandlerRow = tables.handlers.get(h_id.index())?;
    let mut arg_exprs: Vec<String> = Vec::new();
    if let Some(args) = tables.arguments_of(h_id) {
        for arg in args {
            arg_exprs.push(emit_expr(tables, arg.body, BodyScope::ComponentExpr, ctx));
        }
    }
    let target = match row.does {
        Does::Action(pos) => format!("ownActions[{pos}]"),
        Does::Prop(pos) => format!("props[{pos}]"),
    };
    Some(format!(
        "(e) => {{ const params = {event_params_js}; {target}?.({}); }}",
        arg_exprs.join(", ")
    ))
}

fn has_binding_key(tables: &Tables, bindings: &[BindingId], wanted: &str) -> bool {
    bindings
        .iter()
        .any(|b_id| tables.bindings.get(b_id.index()).and_then(|b| tables.string(b.key)) == Some(wanted))
}

fn find_binding_expr(
    tables: &Tables,
    bindings: &[BindingId],
    keys_wanted: &[&str],
    ctx: &mut EmitCtx,
) -> Option<String> {
    for wanted in keys_wanted {
        for &b_id in bindings {
            let Some(b): Option<&BindingRow> = tables.bindings.get(b_id.index()) else {
                continue;
            };
            if tables.string(b.key) == Some(*wanted) {
                return Some(emit_expr(tables, b.value, BodyScope::ComponentExpr, ctx));
            }
        }
    }
    None
}

fn find_static_placeholder<'a>(tables: &'a Tables, objects: &[ElementObjectRow]) -> Option<&'a str> {
    let mut in_placeholder = false;
    for obj in objects {
        let consts = object_constants(tables, obj);
        if obj.kind == keys::TYPE_LAYOUT_COMPONENT && find_text(tables, consts, keys::PROP_COMPONENT_NAME) == Some("placeholder") {
            in_placeholder = true;
            continue;
        }
        if in_placeholder && obj.kind == keys::TYPE_TEXT_VALUE_RUN {
            if let Some(t) = find_text(tables, consts, keys::PROP_TEXT_RUN_TEXT) {
                if !t.is_empty() {
                    return Some(t);
                }
            }
        }
    }
    None
}

fn infer_layout_class(tables: &Tables, objects: &[ElementObjectRow], is_empty: bool) -> &'static str {
    let css_obj = objects
        .iter()
        .find(|o| o.kind == keys::TYPE_LAYOUT_CSS_STYLE && o.parent == Some(0));
    let Some(css_obj) = css_obj else {
        return "pr-col";
    };
    let consts = object_constants(tables, css_obj);
    if is_empty && find_number(consts, keys::PROP_CSS_FLEX_GROW).is_some_and(|g| g > 0.0) {
        return "pr-spacer";
    }
    if find_uint(consts, keys::PROP_CSS_POSITION) == Some(1) {
        return "pr-stack";
    }
    match find_uint(consts, keys::PROP_CSS_FLEX_DIRECTION) {
        Some(0 | 1) => "pr-row",
        _ => "pr-col",
    }
}

fn join_classes(base: &str, extra: Option<&str>) -> String {
    match extra {
        Some(e) if !e.is_empty() => format!("{base} {e}"),
        _ => base.to_owned(),
    }
}

fn element_objects<'a>(tables: &'a Tables, element: &ElementRow) -> &'a [ElementObjectRow] {
    let start = element.objects.start as usize;
    let end = element.objects.end().unwrap_or(element.objects.start) as usize;
    tables.element_objects.get(start..end).unwrap_or(&[])
}

fn object_constants<'a>(tables: &'a Tables, obj: &ElementObjectRow) -> &'a [ConstantRow] {
    let start = obj.constants.start as usize;
    let end = obj.constants.end().unwrap_or(obj.constants.start) as usize;
    tables.constants.get(start..end).unwrap_or(&[])
}

#[allow(dead_code)]
fn _keep_color_import_used(c: u32) -> String {
    css_color(c)
}
