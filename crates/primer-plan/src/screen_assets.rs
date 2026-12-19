//! Conservative per-screen asset dependency reachability (preserving original
//! global ordinals into [`Plan::assets`]) and entry server-answer dependency
//! classification.

use std::collections::{HashMap, HashSet, VecDeque};

use crate::flow::{ArmRoute, EngineValue, Fill, On, Shows};
use crate::ids::{
    ActionId, ComponentId, ElementId, EntryId, ReadId, RowId, Rows, StackRouteId, StrId, TaskId,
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
    /// Resolves a route name (in `routes` or `stack_routes`) to its first
    /// matching [`ComponentId`].
    pub fn route_component(&self, route: &str) -> Option<ComponentId> {
        self.route_components(route).into_iter().next()
    }

    /// Resolves a route name (in `routes` or `stack_routes`) to every matching
    /// [`ComponentId`] in declaration order, caching per-`StrId` comparisons
    /// for strict linear-time behavior.
    pub fn route_components(&self, route: &str) -> Vec<ComponentId> {
        let t = self.tables();
        let mut seen = vec![false; t.components.len()];
        let mut name_match: Vec<Option<bool>> = vec![None; t.strings.len()];
        let mut out = Vec::new();
        let mut matches_name = |name: StrId| -> bool {
            if let Some(slot) = name_match.get_mut(name.index()) {
                if let Some(cached) = *slot {
                    return cached;
                }
                let matched = t.string(name) == Some(route);
                *slot = Some(matched);
                matched
            } else {
                false
            }
        };
        for row in &t.routes {
            if matches_name(row.name)
                && let Some(flag) = seen.get_mut(row.component.index())
                && !*flag
            {
                *flag = true;
                out.push(row.component);
            }
        }
        for row in &t.stack_routes {
            if matches_name(row.name)
                && let Some(flag) = seen.get_mut(row.component.index())
                && !*flag
            {
                *flag = true;
                out.push(row.component);
            }
        }
        out
    }

    /// Returns the sorted, deduplicated **original global asset ordinals**
    /// (`0..self.assets().len()`) required by `component` and its nested
    /// component closure.
    ///
    /// When `include_in_scene_routes` is `true`, also includes components of
    /// routes whose [`crate::Presentation::in_scene`] is `true` (`Fade`,
    /// `None`, `Custom`), because those transitions mount rows inside the same
    /// native player.
    pub fn scene_screen_assets(&self, component: ComponentId, include_in_scene_routes: bool) -> Vec<usize> {
        self.scene_screen_assets_for_components(&[component], include_in_scene_routes)
    }

    /// Union of [`Plan::scene_screen_assets`] across all seed `components`.
    ///
    /// Conservative, fail-closed, and strictly linear-time:
    /// - Empty or out-of-range `components`, or legacy `.riv` plans with no
    ///   command-built element table, fall back to every asset ordinal.
    /// - Duplicate asset-name buckets are consumed at most once (`remove`),
    ///   and each `Face` table is expanded at most once (`visited_faces`).
    /// - Dynamic `ImageAsset` / `VideoAsset` bindings mark all pictures/videos.
    /// - Any reachable `Script` marks all shaders and audio clips.
    pub fn scene_screen_assets_for_components(
        &self,
        components: &[ComponentId],
        include_in_scene_routes: bool,
    ) -> Vec<usize> {
        let t = self.tables();
        let assets = self.assets();
        if assets.is_empty() {
            return Vec::new();
        }
        // Fail closed for empty/out-of-range seeds or legacy `.riv` plans with no
        // command-built element table.
        if components.is_empty()
            || components.iter().any(|c| c.index() >= t.components.len())
            || t.elements.is_empty()
        {
            return (0..assets.len()).collect();
        }

        // Index global asset ordinals by name once; buckets are consumed via `.remove()`
        // so duplicate asset names are marked in O(A) total even under N repeated refs.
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

        for &comp in components {
            enqueue(comp, &mut visited, &mut queue);
        }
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
        let mut visited_strs = vec![false; t.strings.len()];
        let mut mark_by_name = |name: &str, needed: &mut [bool]| {
            if let Some(ordinals) = ordinals_by_name.remove(name) {
                for ordinal in ordinals {
                    if let Some(flag) = needed.get_mut(ordinal) {
                        *flag = true;
                    }
                }
            }
        };

        let mut record_asset_str = |str_id: StrId,
                                    visited: &mut [bool],
                                    queue: &mut VecDeque<ComponentId>,
                                    needed: &mut [bool]| {
            if let Some(seen) = visited_strs.get_mut(str_id.index()) {
                if *seen {
                    return;
                }
                *seen = true;
            }
            let Some(name) = t.string(str_id) else {
                return;
            };
            if let Some(raw_id) = name.strip_prefix(COMPONENT_ASSET_PREFIX)
                && let Ok(parsed) = raw_id.parse::<u32>()
            {
                enqueue(ComponentId(parsed), visited, queue);
            }
            mark_by_name(name, needed);
        };

        while let Some(comp_id) = queue.pop_front() {
            let Some(comp) = t.components.get(comp_id.index()) else {
                continue;
            };
            // Mixed scene-file + command-built views (e.g. `compile_with_scene_components_in_file`)
            // hold static scene objects in the `.riv` file without command-built `instance_content`.
            // Fall back conservatively to all assets whenever a reachable component is not wholly
            // command-built.
            if comp.objects > 0 && self.instance_content(comp_id).is_empty() {
                return (0..assets.len()).collect();
            }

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

        // Single linear pass over binding targets for all reachable components; each face
        // table is expanded at most once across both target tables.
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

        let mut visited_faces = vec![false; t.faces.len()];
        let mut mark_all_pictures = false;
        let mut mark_all_videos = false;
        for target in &t.binding_targets {
            if !reachable_binding.get(target.binding.index()).copied().unwrap_or(false) {
                continue;
            }
            apply_binding_kind(
                target.kind,
                t,
                &mut visited_faces,
                &mut visited_strs,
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
                &mut visited_faces,
                &mut visited_strs,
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
    /// answers (fact-triggered entries, facts, `assigned()` experiments,
    /// eagerly evaluated derives, server resources, server reads automatically
    /// asked by `Stepping::look`, server externs, client mutation `then`
    /// continuations, entry exit conditions, or entry-eligible tasks).
    ///
    /// Conservative, fail-closed, and strictly linear-time / O(1) stack depth:
    /// every code body, derive, read, action, and route is scanned at most once.
    pub fn entry_requires_server_answers(&self, entry: EntryId) -> bool {
        let t = self.tables();
        let Some(row) = t.entries.get(entry.index()) else {
            return true;
        };
        if row.starts == Place::Server
            || matches!(row.on, On::Becomes(_) | On::BecomesNot(_))
        {
            return true;
        }

        // Precompute which mutations have any server extern sender once: O(S).
        let mut mutation_has_server_sender = vec![false; t.mutations.len()];
        for &(ext, mutation) in self.sent_into_pairs() {
            let is_server = t
                .externs
                .get(ext.index())
                .is_none_or(|ext_row| ext_row.place != Place::Client);
            if is_server && let Some(slot) = mutation_has_server_sender.get_mut(mutation.index()) {
                *slot = true;
            }
        }

        let mut worklist: Vec<Code> = Vec::new();
        let mut visited_codes: HashSet<(u32, u32)> = HashSet::new();
        let mut visited_derives = vec![false; t.derives.len()];
        let mut visited_reads = vec![false; t.reads.len()];
        let mut visited_actions = vec![false; t.actions.len()];
        let mut visited_routes = vec![false; t.routes.len()];
        let mut visited_stack_routes = vec![false; t.stack_routes.len()];
        let mut visited_all_stack_routes = false;

        let push_code = |code: Code, worklist: &mut Vec<Code>, visited_codes: &mut HashSet<(u32, u32)>| {
            if visited_codes.insert((code.start, code.len)) {
                worklist.push(code);
            }
        };

        let enqueue_action = |action: ActionId,
                              worklist: &mut Vec<Code>,
                              visited_codes: &mut HashSet<(u32, u32)>,
                              visited_actions: &mut [bool]|
         -> bool {
            let Some(slot) = visited_actions.get_mut(action.index()) else {
                return false;
            };
            if *slot {
                return true;
            }
            *slot = true;
            let Some(action_row) = t.actions.get(action.index()) else {
                return false;
            };
            push_code(action_row.body, worklist, visited_codes);
            true
        };

        let enqueue_stack_route = |route_id: StackRouteId,
                                   visited_stack_routes: &mut [bool],
                                   worklist: &mut Vec<Code>,
                                   visited_codes: &mut HashSet<(u32, u32)>,
                                   visited_actions: &mut [bool]|
         -> bool {
            let mut cur = Some(route_id);
            while let Some(sr_id) = cur {
                let Some(slot) = visited_stack_routes.get_mut(sr_id.index()) else {
                    return false;
                };
                if *slot {
                    break;
                }
                *slot = true;
                let Some(sr) = t.stack_routes.get(sr_id.index()) else {
                    return false;
                };
                for prop in rows_slice(sr.props, &t.stack_props) {
                    if let Fill::Value(prop_code) = prop.fill {
                        push_code(prop_code, worklist, visited_codes);
                    }
                }
                if let Some(end_action) = sr.presentationend
                    && !enqueue_action(end_action, worklist, visited_codes, visited_actions)
                {
                    return false;
                }
                cur = sr.parent;
            }
            true
        };

        // `Record::make` and `state::recompute_rows` eagerly evaluate every derive
        // during startup, even if not referenced by the entry action directly.
        for (derive_idx, derive_row) in t.derives.iter().enumerate() {
            if let Some(slot) = visited_derives.get_mut(derive_idx) {
                *slot = true;
            }
            push_code(derive_row.body, &mut worklist, &mut visited_codes);
        }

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
                    push_code(when, &mut worklist, &mut visited_codes);
                }
                push_code(read_row.arguments, &mut worklist, &mut visited_codes);
            }
        }

        if let Some(cond) = row.if_ {
            push_code(cond, &mut worklist, &mut visited_codes);
        }
        if !enqueue_action(row.action, &mut worklist, &mut visited_codes, &mut visited_actions) {
            return true;
        }
        if let Some(else_action) = row.else_
            && !enqueue_action(else_action, &mut worklist, &mut visited_codes, &mut visited_actions)
        {
            return true;
        }
        for exit in rows_slice(row.exits, &t.exits) {
            push_code(exit.condition, &mut worklist, &mut visited_codes);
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
            push_code(task.when, &mut worklist, &mut visited_codes);
            if let Some(key) = task.key {
                push_code(key, &mut worklist, &mut visited_codes);
            }
            if let Schedule::AfterMoment(moment_code) = task.schedule {
                push_code(moment_code, &mut worklist, &mut visited_codes);
            }
            if !enqueue_action(task.action, &mut worklist, &mut visited_codes, &mut visited_actions) {
                return true;
            }
        }

        while let Some(code) = worklist.pop() {
            let Some(instrs) = t.body(code) else {
                return true;
            };
            let mut jump_targets = vec![false; instrs.len()];
            for &instr in instrs {
                if let Instr::Jump(target) | Instr::JumpIfFalse(target) | Instr::JumpIfNone(target) = instr
                    && let Ok(idx) = usize::try_from(target)
                    && let Some(flag) = jump_targets.get_mut(idx)
                {
                    *flag = true;
                }
            }
            let mut unresolved_stack_grow = false;
            for (pc, &instr) in instrs.iter().enumerate() {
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
                            push_code(derive_row.body, &mut worklist, &mut visited_codes);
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
                                    push_code(when, &mut worklist, &mut visited_codes);
                                }
                                push_code(read_row.arguments, &mut worklist, &mut visited_codes);
                            }
                        }
                    }
                    Instr::Send(ext) => match t.externs.get(ext.index()) {
                        Some(ext_row) if ext_row.place == Place::Client => {}
                        _ => return true,
                    },
                    Instr::SendInto { ext, mutation } => {
                        match t.externs.get(ext.index()) {
                            Some(ext_row) if ext_row.place == Place::Client => {}
                            _ => return true,
                        }
                        // Client mutations run their `then` continuation action on reply
                        // (`Stepping::reply`), which may read server facts before presenting.
                        let Some(mut_row) = t.mutations.get(mutation.index()) else {
                            return true;
                        };
                        if let Some(then_action) = mut_row.then
                            && !enqueue_action(
                                then_action,
                                &mut worklist,
                                &mut visited_codes,
                                &mut visited_actions,
                            )
                        {
                            return true;
                        }
                    }
                    Instr::Mutation(mutation)
                    | Instr::MutationPending(mutation)
                    | Instr::MutationFailed(mutation)
                    | Instr::MutationFailure { mutation, .. }
                    | Instr::ClearMutation(mutation) => {
                        if mutation_has_server_sender.get(mutation.index()).copied().unwrap_or(true) {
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
                                        push_code(prop_code, &mut worklist, &mut visited_codes);
                                    }
                                }
                            }
                        }
                    }
                    Instr::Router(
                        RouterOp::Push | RouterOp::Replace | RouterOp::Go | RouterOp::Open,
                    ) => {
                        // A router push/replace/go/open whose immediately preceding instruction
                        // (with no branch landing directly on this op) is a literal `Path`
                        // statically resolves to that exact route; any dynamic/branched
                        // location operand conservatively falls back to all stack routes.
                        let direct_route = pc
                            .checked_sub(1)
                            .filter(|_| !jump_targets.get(pc).copied().unwrap_or(true))
                            .and_then(|prev| instrs.get(prev))
                            .and_then(|prev| match prev {
                                Instr::Router(RouterOp::Path { route, .. }) => Some(*route),
                                _ => None,
                            });
                        if let Some(route) = direct_route {
                            if !enqueue_stack_route(
                                route,
                                &mut visited_stack_routes,
                                &mut worklist,
                                &mut visited_codes,
                                &mut visited_actions,
                            ) {
                                return true;
                            }
                        } else {
                            unresolved_stack_grow = true;
                        }
                    }
                    _ => {}
                }
            }
            if unresolved_stack_grow && !visited_all_stack_routes {
                visited_all_stack_routes = true;
                for idx in 0..t.stack_routes.len() {
                    let Ok(id_u32) = u32::try_from(idx) else {
                        return true;
                    };
                    if !enqueue_stack_route(
                        StackRouteId(id_u32),
                        &mut visited_stack_routes,
                        &mut worklist,
                        &mut visited_codes,
                        &mut visited_actions,
                    ) {
                        return true;
                    }
                }
            }
        }

        false
    }
}

fn apply_binding_kind(
    kind: ValueKind,
    t: &Tables,
    visited_faces: &mut [bool],
    visited_strs: &mut [bool],
    mark_all_pictures: &mut bool,
    mark_all_videos: &mut bool,
    mark_name: &mut impl FnMut(&str),
) {
    match kind {
        ValueKind::Face(face_idx) => {
            if let Ok(idx) = usize::try_from(face_idx)
                && let Some(seen) = visited_faces.get_mut(idx)
                && !*seen
            {
                *seen = true;
                if let Some(face) = t.faces.get(idx) {
                    for slot in rows_slice(face.slots, &t.face_slots) {
                        if let Some(str_seen) = visited_strs.get_mut(slot.asset.index()) {
                            if *str_seen {
                                continue;
                            }
                            *str_seen = true;
                        }
                        if let Some(name) = t.string(slot.asset) {
                            mark_name(name);
                        }
                    }
                }
            }
        }
        ValueKind::ImageAsset => *mark_all_pictures = true,
        ValueKind::VideoAsset => *mark_all_videos = true,
        _ => {}
    }
}
