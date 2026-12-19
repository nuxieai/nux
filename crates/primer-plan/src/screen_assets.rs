//! Conservative per-screen asset dependency reachability (preserving original
//! global ordinals into [`Plan::assets`]) and entry server-answer dependency
//! classification.

use std::collections::{HashMap, VecDeque};

use crate::flow::{ArmRoute, EngineValue, Fill, On, Shows};
use crate::ids::{
    ActionId, ComponentId, ElementId, EntryId, ReadId, RowId, Rows, StrId, TaskId,
};
use crate::instr::{Code, Instr, RouterOp};
use crate::known::{FactRef, Schedule, TaskRow};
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

/// Mirrors `nux-machine::tasks::own_row`: a task that owns a dedicated
/// `On::Rest(Some(task))` entry runs only in records started by that entry.
fn task_own_entry(t: &Tables, task: TaskId, row: &TaskRow) -> Option<EntryId> {
    let entry = row.starts?;
    matches!(t.entries.get(entry.index())?.on, On::Rest(Some(named)) if named == task)
        .then_some(entry)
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

        // Index global asset ordinals by name once: O(A).
        let mut ordinals_by_name: HashMap<&str, Vec<usize>> = HashMap::with_capacity(assets.len());
        for (ordinal, asset) in assets.iter().enumerate() {
            ordinals_by_name.entry(asset_name(asset)).or_default().push(ordinal);
        }

        // Pre-bucket follows and motions by component once: O(F + M).
        let mut follows_by_comp: Vec<Vec<usize>> = vec![Vec::new(); t.components.len()];
        for (idx, follow) in t.follows.iter().enumerate() {
            if let Some(bucket) = follows_by_comp.get_mut(follow.component.index()) {
                bucket.push(idx);
            }
        }
        let mut motions_by_comp: Vec<Vec<usize>> = vec![Vec::new(); t.components.len()];
        for (idx, motion) in t.motions.iter().enumerate() {
            if let Some(bucket) = motions_by_comp.get_mut(motion.component.index()) {
                bucket.push(idx);
            }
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
            if let Some(ordinals) = ordinals_by_name.get(name) {
                for &ordinal in ordinals {
                    if let Some(flag) = needed.get_mut(ordinal) {
                        *flag = true;
                    }
                }
            }
        };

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

            // Elements & exit animations belonging to this component via sorted binary search + O(1) exit index.
            let elem_start = t.elements.partition_point(|e| e.component < comp_id);
            let elem_end = t.elements.partition_point(|e| e.component <= comp_id);
            if let Some(comp_elems) = t.elements.get(elem_start..elem_end) {
                for (offset, elem) in comp_elems.iter().enumerate() {
                    for obj in rows_slice(elem.objects, &t.element_objects) {
                        for constant in rows_slice(obj.constants, &t.constants) {
                            if let EngineValue::Asset(str_id) = constant.value {
                                record_asset_str(str_id, &mut visited, &mut queue, &mut needed);
                            }
                        }
                    }
                    if let Some(elem_idx) = elem_start.checked_add(offset)
                        && let Ok(elem_u32) = u32::try_from(elem_idx)
                        && let Some(exit_id) = self.element_exit(ElementId(elem_u32))
                        && let Some(exit) = t.exit_animations.get(exit_id.index())
                    {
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
            if let Some(follow_indices) = follows_by_comp.get(comp_id.index()) {
                for &idx in follow_indices {
                    if let Some(follow) = t.follows.get(idx) {
                        for part in rows_slice(follow.parts, &t.follow_parts) {
                            for constant in rows_slice(part.constants, &t.follow_constants) {
                                if let EngineValue::Asset(str_id) = constant.value {
                                    record_asset_str(str_id, &mut visited, &mut queue, &mut needed);
                                }
                            }
                        }
                    }
                }
            }
            if let Some(motion_indices) = motions_by_comp.get(comp_id.index()) {
                for &idx in motion_indices {
                    if let Some(motion) = t.motions.get(idx) {
                        for part in rows_slice(motion.parts, &t.motion_parts) {
                            for constant in rows_slice(part.constants, &t.motion_constants) {
                                if let EngineValue::Asset(str_id) = constant.value {
                                    record_asset_str(str_id, &mut visited, &mut queue, &mut needed);
                                }
                            }
                        }
                    }
                }
            }
        }

        // Single linear pass over binding targets for all reachable components: O(B + BT + ST).
        let mut reachable_binding = vec![false; t.bindings.len()];
        for (comp_idx, &was_visited) in visited.iter().enumerate() {
            if !was_visited {
                continue;
            }
            let Some(comp) = t.components.get(comp_idx) else {
                continue;
            };
            let b_start = usize::try_from(comp.bindings.start).unwrap_or(usize::MAX);
            let b_end = comp
                .bindings
                .end()
                .and_then(|v| usize::try_from(v).ok())
                .unwrap_or(usize::MAX);
            if let Some(slice) = reachable_binding.get_mut(b_start..b_end) {
                slice.fill(true);
            }
        }

        let mut mark_all_pictures = false;
        let mut mark_all_videos = false;
        for target in &t.binding_targets {
            if !reachable_binding.get(target.binding.index()).copied().unwrap_or(false) {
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
            if !reachable_binding.get(target.binding.index()).copied().unwrap_or(false) {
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
    /// reads automatically asked by `Stepping::look`, server externs, entry
    /// exit conditions, or entry-eligible tasks that read them).
    ///
    /// Conservative, fail-closed, and strictly iterative (bounded O(N) time and
    /// O(1) call-stack depth regardless of derive/read chain length).
    pub fn entry_requires_server_answers(&self, entry: EntryId) -> bool {
        let t = self.tables();
        let Some(row) = t.entries.get(entry.index()) else {
            return true;
        };
        if row.starts == Place::Server {
            return true;
        }

        let mut worklist: Vec<Code> = Vec::new();
        let mut visited_derives = vec![false; t.derives.len()];
        let mut visited_reads = vec![false; t.reads.len()];
        let mut visited_routes = vec![false; t.routes.len()];
        let mut visited_stack_props = false;

        let enqueue_action = |action: ActionId, worklist: &mut Vec<Code>| -> bool {
            let Some(action_row) = t.actions.get(action.index()) else {
                return false;
            };
            worklist.push(action_row.body);
            true
        };

        // `Stepping::look` evaluates every declared read's `when` and `arguments`
        // during the startup pass and automatically asks any pending server read.
        for (read_idx, read_row) in t.reads.iter().enumerate() {
            let Ok(read_u32) = u32::try_from(read_idx) else {
                return true;
            };
            let read_id = ReadId(read_u32);
            match t.read_source(read_id) {
                Some(ext) if ext.place == Place::Client => {}
                _ => return true,
            }
            if let Some(slot) = visited_reads.get_mut(read_idx)
                && !*slot
            {
                *slot = true;
                if let Some(when) = read_row.when {
                    worklist.push(when);
                }
                worklist.push(read_row.arguments);
            }
        }

        if let Some(cond) = row.if_ {
            worklist.push(cond);
        }
        if !enqueue_action(row.action, &mut worklist) {
            return true;
        }
        if let Some(else_action) = row.else_
            && !enqueue_action(else_action, &mut worklist)
        {
            return true;
        }
        for exit in rows_slice(row.exits, &t.exits) {
            worklist.push(exit.condition);
        }

        // Tasks settle in the same start step (`nux-machine/src/step.rs`), except
        // tasks that own a different `On::Rest(Some(task))` entry (`tasks.rs:403`).
        for (task_idx, task) in t.tasks.iter().enumerate() {
            let Ok(task_u32) = u32::try_from(task_idx) else {
                return true;
            };
            if task_own_entry(t, TaskId(task_u32), task).is_some_and(|owner| owner != entry) {
                continue;
            }
            worklist.push(task.when);
            if let Some(key) = task.key {
                worklist.push(key);
            }
            if let Schedule::AfterMoment(moment_code) = task.schedule {
                worklist.push(moment_code);
            }
            if !enqueue_action(task.action, &mut worklist) {
                return true;
            }
        }

        while let Some(code) = worklist.pop() {
            let Some(instrs) = t.body(code) else {
                return true;
            };
            for &instr in instrs {
                match instr {
                    Instr::Fact(_) | Instr::SinceFact(FactRef::Host(_)) => return true,
                    Instr::SinceFact(FactRef::Derive(derive)) | Instr::Derive(derive) => {
                        let Some(slot) = visited_derives.get_mut(derive.index()) else {
                            return true;
                        };
                        if !*slot {
                            *slot = true;
                            let Some(derive_row) = t.derives.get(derive.index()) else {
                                return true;
                            };
                            worklist.push(derive_row.body);
                        }
                    }
                    Instr::Resource(res) | Instr::ResourceState { resource: res, .. } => {
                        match t.resources.get(res.index()) {
                            Some(res_row) if res_row.from == Place::Client => {}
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
                        if let Some(slot) = visited_reads.get_mut(read.index())
                            && !*slot
                        {
                            *slot = true;
                            if let Some(read_row) = t.read(read) {
                                if let Some(when) = read_row.when {
                                    worklist.push(when);
                                }
                                worklist.push(read_row.arguments);
                            }
                        }
                    }
                    Instr::Send(ext) | Instr::SendInto { ext, .. } => {
                        match t.externs.get(ext.index()) {
                            Some(ext_row) if ext_row.place == Place::Client => {}
                            _ => return true,
                        }
                    }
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
                        let Some(slot) = visited_routes.get_mut(route.index()) else {
                            return true;
                        };
                        if !*slot {
                            *slot = true;
                            if let Some(route_row) = t.routes.get(route.index()) {
                                for prop in rows_slice(route_row.props, &t.route_props) {
                                    if let Fill::Value(prop_code) = prop.fill {
                                        worklist.push(prop_code);
                                    }
                                }
                            }
                        }
                    }
                    Instr::Router(
                        RouterOp::Push | RouterOp::Replace | RouterOp::Go | RouterOp::Open,
                    ) if !visited_stack_props => {
                        visited_stack_props = true;
                        for prop in &t.stack_props {
                            if let Fill::Value(prop_code) = prop.fill {
                                worklist.push(prop_code);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }

        false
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
