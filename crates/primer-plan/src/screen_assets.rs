//! Conservative per-screen asset dependency reachability (preserving original
//! global ordinals into [`Plan::assets`]) and entry server-answer dependency
//! classification.

use std::collections::VecDeque;

use crate::flow::{ArmRoute, EngineValue, Fill, Shows};
use crate::ids::{ActionId, ComponentId, DeriveId, EntryId, RowId, Rows, StrId};
use crate::instr::{Code, Instr};
use crate::known::{FactRef, Schedule};
use crate::load::Plan;
use crate::property::ValueKind;
use crate::scene::SceneAsset;
use crate::tables::{Place, Tables};

const PLATFORM_FONT_NAME: &str = "System";
const PLATFORM_ITALIC_NAME: &str = "System Italic";
const COMPONENT_ASSET_PREFIX: &str = "nux:component:";

fn rows_slice<I: RowId, T>(rows: Rows<I>, all: &[T]) -> &[T] {
    let start = usize::try_from(rows.start).unwrap_or(usize::MAX);
    let end = rows.end().and_then(|v| usize::try_from(v).ok()).unwrap_or(usize::MAX);
    all.get(start..end).unwrap_or(&[])
}

fn asset_name(asset: &SceneAsset) -> &str {
    match asset {
        SceneAsset::PlatformFont { italic: false } => PLATFORM_FONT_NAME,
        SceneAsset::PlatformFont { italic: true } => PLATFORM_ITALIC_NAME,
        SceneAsset::Font { path }
        | SceneAsset::Picture { path, .. }
        | SceneAsset::Video { path, .. }
        | SceneAsset::Script { path }
        | SceneAsset::Shader { path }
        | SceneAsset::Model3d { path }
        | SceneAsset::Audio { path } => path.as_str(),
    }
}

impl Plan {
    /// Resolves a route name (in `routes` or `stack_routes`) to its [`ComponentId`].
    pub fn route_component(&self, route: &str) -> Option<ComponentId> {
        let t = self.tables();
        if let Some(row) = t.routes.iter().find(|r| t.string(r.name) == Some(route)) {
            return Some(row.component);
        }
        t.stack_routes
            .iter()
            .find(|r| t.string(r.name) == Some(route))
            .map(|r| r.component)
    }

    /// Returns the sorted, deduplicated **original global asset ordinals**
    /// (`0..self.assets().len()`) required by `component` and its nested
    /// component closure.
    ///
    /// When `include_in_scene_routes` is `true`, also includes components of
    /// routes whose [`crate::Presentation::in_scene`] is `true` (`Fade`,
    /// `None`, `Custom`), because those transitions mount rows inside the same
    /// native player.
    ///
    /// Conservative & fail-closed:
    /// - Out-of-range `component` falls back to every asset ordinal.
    /// - Dynamic `ImageAsset` / `VideoAsset` bindings mark all pictures/videos.
    /// - Any reachable `Script` marks all shaders and audio clips (since Luau
    ///   scripts can address shaders/audio dynamically at runtime).
    pub fn scene_screen_assets(&self, component: ComponentId, include_in_scene_routes: bool) -> Vec<usize> {
        let t = self.tables();
        let assets = self.assets();
        if assets.is_empty() {
            return Vec::new();
        }
        // Fail closed for out-of-range components or legacy `.riv` plans with no
        // command-built element table.
        if component.index() >= t.components.len() || t.elements.is_empty() {
            return (0..assets.len()).collect();
        }

        let mut visited = vec![false; t.components.len()];
        let mut queue = VecDeque::new();
        let enqueue = |comp: ComponentId, visited: &mut [bool], queue: &mut VecDeque<ComponentId>| {
            if let Some(slot) = visited.get_mut(comp.index())
                && !*slot
            {
                *slot = true;
                queue.push_back(comp);
            }
        };

        enqueue(component, &mut visited, &mut queue);
        if include_in_scene_routes {
            for route in &t.routes {
                if route.presentation.in_scene() {
                    enqueue(route.component, &mut visited, &mut queue);
                }
            }
            for route in &t.stack_routes {
                if route.presentation.in_scene() {
                    enqueue(route.component, &mut visited, &mut queue);
                }
            }
        }

        let mut needed = vec![false; assets.len()];
        let mark_by_name = |name: &str, needed: &mut [bool]| {
            for (ordinal, asset) in assets.iter().enumerate() {
                if asset_name(asset) == name
                    && let Some(flag) = needed.get_mut(ordinal)
                {
                    *flag = true;
                }
            }
        };
        let mut mark_all_pictures = false;
        let mut mark_all_videos = false;

        let record_asset_str = |str_id: StrId,
                                    visited: &mut [bool],
                                    queue: &mut VecDeque<ComponentId>,
                                    needed: &mut [bool]| {
            let Some(name) = t.string(str_id) else {
                return;
            };
            if let Some(raw_id) = name.strip_prefix(COMPONENT_ASSET_PREFIX)
                && let Ok(parsed) = raw_id.parse::<u32>()
            {
                enqueue(ComponentId(parsed), visited, queue);
                return;
            }
            mark_by_name(name, needed);
        };

        while let Some(comp_id) = queue.pop_front() {
            let Some(comp) = t.components.get(comp_id.index()) else {
                continue;
            };

            // Regions -> arms: child components, slot fills, and site constants.
            for region in rows_slice(comp.regions, &t.regions) {
                for arm in rows_slice(region.arms, &t.arms) {
                    if arm.route == ArmRoute::File {
                        return (0..assets.len()).collect();
                    }
                    if let Shows::Component { component: child, .. } = arm.shows {
                        enqueue(child, &mut visited, &mut queue);
                    }
                    if let Some(slot_fill) = arm.slot {
                        enqueue(slot_fill.component, &mut visited, &mut queue);
                    }
                    for site_const in rows_slice(arm.site, &t.site_constants) {
                        if let EngineValue::Asset(str_id) = site_const.value {
                            record_asset_str(str_id, &mut visited, &mut queue, &mut needed);
                        }
                    }
                }
            }

            // Elements & exit animations belonging to this component.
            for (elem_idx, elem) in t.elements.iter().enumerate() {
                if elem.component != comp_id {
                    continue;
                }
                for obj in rows_slice(elem.objects, &t.element_objects) {
                    for constant in rows_slice(obj.constants, &t.constants) {
                        if let EngineValue::Asset(str_id) = constant.value {
                            record_asset_str(str_id, &mut visited, &mut queue, &mut needed);
                        }
                    }
                }
                if let Ok(elem_u32) = u32::try_from(elem_idx) {
                    for exit in &t.exit_animations {
                        if exit.element.0 != elem_u32 {
                            continue;
                        }
                        for obj in rows_slice(exit.objects, &t.exit_objects) {
                            for constant in rows_slice(obj.constants, &t.exit_constants) {
                                if let EngineValue::Asset(str_id) = constant.value {
                                    record_asset_str(str_id, &mut visited, &mut queue, &mut needed);
                                }
                            }
                        }
                    }
                }
            }

            // Follow and motion constant tables belonging to this component.
            for follow in &t.follows {
                if follow.component != comp_id {
                    continue;
                }
                for part in rows_slice(follow.parts, &t.follow_parts) {
                    for constant in rows_slice(part.constants, &t.follow_constants) {
                        if let EngineValue::Asset(str_id) = constant.value {
                            record_asset_str(str_id, &mut visited, &mut queue, &mut needed);
                        }
                    }
                }
            }
            for motion in &t.motions {
                if motion.component != comp_id {
                    continue;
                }
                for part in rows_slice(motion.parts, &t.motion_parts) {
                    for constant in rows_slice(part.constants, &t.motion_constants) {
                        if let EngineValue::Asset(str_id) = constant.value {
                            record_asset_str(str_id, &mut visited, &mut queue, &mut needed);
                        }
                    }
                }
            }

            // Bindings (element targets + site targets): faces and dynamic media.
            let b_start = comp.bindings.start;
            let b_end = comp.bindings.end().unwrap_or(u32::MAX);
            for target in &t.binding_targets {
                if target.binding.0 < b_start || target.binding.0 >= b_end {
                    continue;
                }
                apply_binding_kind(
                    target.kind,
                    t,
                    &mut mark_all_pictures,
                    &mut mark_all_videos,
                    &mut |name| mark_by_name(name, &mut needed),
                );
            }
            for target in &t.site_targets {
                if target.binding.0 < b_start || target.binding.0 >= b_end {
                    continue;
                }
                apply_binding_kind(
                    target.kind,
                    t,
                    &mut mark_all_pictures,
                    &mut mark_all_videos,
                    &mut |name| mark_by_name(name, &mut needed),
                );
            }
        }

        let has_script = needed
            .iter()
            .enumerate()
            .any(|(i, &used)| used && matches!(assets.get(i), Some(SceneAsset::Script { .. })));

        for (ordinal, asset) in assets.iter().enumerate() {
            let should_mark = match asset {
                SceneAsset::Picture { .. } => mark_all_pictures,
                SceneAsset::Video { .. } => mark_all_videos,
                SceneAsset::Shader { .. } | SceneAsset::Audio { .. } => has_script,
                _ => false,
            };
            if should_mark && let Some(flag) = needed.get_mut(ordinal) {
                *flag = true;
            }
        }

        needed
            .into_iter()
            .enumerate()
            .filter_map(|(ordinal, used)| used.then_some(ordinal))
            .collect()
    }

    /// Returns `true` when starting `entry` may depend on server-evaluated
    /// answers (facts, `assigned()` experiments, server resources, server
    /// reads, server externs, or startup-eligible tasks that read them).
    ///
    /// Conservative & fail-closed: returns `true` for out-of-range entries,
    /// `Place::Server` starts, or whenever any entry condition, entry action,
    /// fallback `else_` action, transitive `Derive`, or task body reads server
    /// state.
    pub fn entry_requires_server_answers(&self, entry: EntryId) -> bool {
        let t = self.tables();
        let Some(row) = t.entries.get(entry.index()) else {
            return true;
        };
        if row.starts == Place::Server {
            return true;
        }
        let mut visited_derives = vec![false; t.derives.len()];
        if let Some(cond) = row.if_
            && self.code_requires_server_answers(cond, &mut visited_derives)
        {
            return true;
        }
        if self.action_requires_server_answers(row.action, &mut visited_derives) {
            return true;
        }
        if let Some(else_action) = row.else_
            && self.action_requires_server_answers(else_action, &mut visited_derives)
        {
            return true;
        }
        for exit in rows_slice(row.exits, &t.exits) {
            if self.code_requires_server_answers(exit.condition, &mut visited_derives) {
                return true;
            }
        }
        // Tasks settle in the same start step (`nux-machine/src/step.rs`), so
        // any task whose condition, key, schedule, or action reads server state
        // keeps the start server-gated.
        for task in &t.tasks {
            if self.code_requires_server_answers(task.when, &mut visited_derives) {
                return true;
            }
            if let Some(key) = task.key
                && self.code_requires_server_answers(key, &mut visited_derives)
            {
                return true;
            }
            if let Schedule::AfterMoment(moment_code) = task.schedule
                && self.code_requires_server_answers(moment_code, &mut visited_derives)
            {
                return true;
            }
            if self.action_requires_server_answers(task.action, &mut visited_derives) {
                return true;
            }
        }
        false
    }

    fn action_requires_server_answers(&self, action: ActionId, visited_derives: &mut [bool]) -> bool {
        let Some(row) = self.tables().actions.get(action.index()) else {
            return true;
        };
        self.code_requires_server_answers(row.body, visited_derives)
    }

    fn code_requires_server_answers(&self, code: Code, visited_derives: &mut [bool]) -> bool {
        let t = self.tables();
        let Some(instrs) = t.body(code) else {
            return true;
        };
        for &instr in instrs {
            match instr {
                Instr::Fact(_) | Instr::SinceFact(FactRef::Host(_)) => return true,
                Instr::SinceFact(FactRef::Derive(derive)) | Instr::Derive(derive) => {
                    if self.derive_requires_server_answers(derive, visited_derives) {
                        return true;
                    }
                }
                Instr::Resource(res) | Instr::ResourceState { resource: res, .. } => {
                    match t.resources.get(res.index()) {
                        Some(row) if row.from == Place::Client => {}
                        _ => return true,
                    }
                }
                Instr::ReadValue(read)
                | Instr::ReadPending(read)
                | Instr::ReadFailed(read)
                | Instr::ReadFailure { read, .. }
                | Instr::ReadCurrent(read)
                | Instr::Refresh(read) => {
                    match t.read_source(read) {
                        Some(ext) if ext.place == Place::Client => {}
                        _ => return true,
                    }
                    if let Some(read_row) = t.read(read) {
                        if let Some(when) = read_row.when
                            && self.code_requires_server_answers(when, visited_derives)
                        {
                            return true;
                        }
                        if self.code_requires_server_answers(read_row.arguments, visited_derives) {
                            return true;
                        }
                    }
                }
                Instr::Send(ext) | Instr::SendInto { ext, .. } => match t.externs.get(ext.index()) {
                    Some(row) if row.place == Place::Client => {}
                    _ => return true,
                },
                Instr::Mutation(mutation)
                | Instr::MutationPending(mutation)
                | Instr::MutationFailed(mutation)
                | Instr::MutationFailure { mutation, .. }
                | Instr::ClearMutation(mutation) => {
                    let has_server_sender = t.externs.iter().enumerate().any(|(ext_idx, ext)| {
                        ext.place == Place::Server
                            && u32::try_from(ext_idx)
                                .ok()
                                .is_some_and(|id| self.sends_into(crate::ids::ExternId(id), mutation))
                    });
                    if has_server_sender {
                        return true;
                    }
                }
                Instr::Go { route, .. } => {
                    if let Some(route_row) = t.routes.get(route.index()) {
                        for prop in rows_slice(route_row.props, &t.route_props) {
                            if let Fill::Value(prop_code) = prop.fill
                                && self.code_requires_server_answers(prop_code, visited_derives)
                            {
                                return true;
                            }
                        }
                    }
                }
                Instr::Router(_) => {
                    for prop in &t.stack_props {
                        if let Fill::Value(prop_code) = prop.fill
                            && self.code_requires_server_answers(prop_code, visited_derives)
                        {
                            return true;
                        }
                    }
                }
                _ => {}
            }
        }
        false
    }

    fn derive_requires_server_answers(&self, derive: DeriveId, visited_derives: &mut [bool]) -> bool {
        let Some(slot) = visited_derives.get_mut(derive.index()) else {
            return true;
        };
        if *slot {
            return false;
        }
        *slot = true;
        let Some(row) = self.tables().derives.get(derive.index()) else {
            return true;
        };
        self.code_requires_server_answers(row.body, visited_derives)
    }
}

fn apply_binding_kind(
    kind: ValueKind,
    t: &Tables,
    mark_all_pictures: &mut bool,
    mark_all_videos: &mut bool,
    mark_name: &mut impl FnMut(&str),
) {
    match kind {
        ValueKind::Face(face_idx) => {
            if let Ok(idx) = usize::try_from(face_idx)
                && let Some(face) = t.faces.get(idx)
            {
                for slot in rows_slice(face.slots, &t.face_slots) {
                    if let Some(name) = t.string(slot.asset) {
                        mark_name(name);
                    }
                }
            }
        }
        ValueKind::ImageAsset => *mark_all_pictures = true,
        ValueKind::VideoAsset => *mark_all_videos = true,
        _ => {}
    }
}
