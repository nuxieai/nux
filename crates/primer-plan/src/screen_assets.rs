//! Conservative per-screen asset dependency reachability (preserving original
//! global ordinals into [`Plan::assets`]) and entry server-answer dependency
//! classification.

use std::collections::{BTreeMap, VecDeque};

#[inline]
fn code_key(code: Code) -> u64 {
    u64::from(code.start).wrapping_shl(32) | u64::from(code.len)
}

use crate::compact_map::EncodedMap;

use crate::flow::{ArmRoute, EngineValue, Fill, On, Shows};
use crate::ids::{
    ActionId, ComponentId, ElementId, EntryId, MutationId, ReadId, RowId, Rows, SlotId, StackRouteId, StrId, TaskId,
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

        // Index global asset ordinals by name once via a sorted flat slice;
        // skipping already-marked runs preserves O(A) total marking work even
        // under N repeated refs without monomorphizing HashMap<&str, Vec<usize>>.
        let mut ordinals_by_name: Vec<(&str, usize)> = assets
            .iter()
            .enumerate()
            .map(|(ordinal, asset)| (asset_name(asset), ordinal))
            .collect();
        crate::compact_sort::sort_unstable_by_key(&mut ordinals_by_name, |&(name, _)| name);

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
        let mark_by_name = |name: &str, needed: &mut [bool]| {
            let start = ordinals_by_name.partition_point(|&(k, _)| k < name);
            if let Some(tail) = ordinals_by_name.get(start..) {
                for &(k, ordinal) in tail {
                    if k != name {
                        break;
                    }
                    if let Some(flag) = needed.get_mut(ordinal) {
                        if *flag {
                            break;
                        }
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
}

/// Conservative static server-dependency summary for a single start [`EntryId`],
/// computed in a single iterative O(N) pass ([`Plan::entry_server_dependencies`]).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EntryServerDependencies {
    /// `true` whenever starting `entry` may depend on server-evaluated answers
    /// or server state (matches [`Plan::entry_requires_server_answers`]).
    pub requires_server_answers: bool,
    /// Sorted, deduplicated server-backed [`ReadId`]s (`source.place != Place::Client`)
    /// evaluated during startup of `entry` (every declared server read in
    /// `tables.reads` automatically checked by `Stepping::look`, plus any
    /// server read referenced by reachable instructions).
    pub server_reads: Vec<ReadId>,
    /// Conditional reads (`read.when.is_some()`, client or server) whose
    /// `arguments` body transitively references a non-read server dependency
    /// (such as `count(...)`). Kept separate from `has_non_read_server_dependency`
    /// so proven-inactive conditional reads do not force a live server answer.
    pub conditional_reads_with_non_read_deps: Vec<ReadId>,
    /// `true` when starting `entry` depends on server state other than `ReadId`
    /// held answers outside conditional read arguments (e.g., `Place::Server`
    /// start, `On::Becomes`/`On::BecomesNot`, server `Fact` such as `count(...)`,
    /// server `Resource`, or server `Extern` send/mutation).
    pub has_non_read_server_dependency: bool,
    /// `true` when starting `entry` can reach an awaited server mutation
    /// (`Instr::SendInto` targeting a `Place::Server` extern), so pre-admission
    /// and standalone checks remain fail-closed even when the plan declares
    /// zero server reads.
    pub has_server_mutation: bool,
    /// `true` when a clock-dependent synchronous startup action, exit, or task
    /// guard (`Now`/`Since`/`SinceFact` or non-overridden `next HH:MM` clock
    /// resource, directly or via derives/reads) can affect a server read,
    /// conditional server-fact read, or clock-dependent fault.
    pub has_clock_dependent_startup_action: bool,
    /// Reads relevant to server dependencies whose `arguments` (but NOT `when`)
    /// depend on the clock (directly or via clock-tainted startup writes). They
    /// only block readiness when the read is actually active at startup.
    pub clock_arg_reads: Vec<ReadId>,
    /// Per-task mask (`tables.tasks.len()`): `true` iff firing the task can
    /// directly or transitively activate, invalidate, or refresh a server read
    /// or conditional server-fact read, or reach another such task (including
    /// via mutating a `MutationId` read by one).
    pub server_affecting_tasks: Vec<bool>,
    /// Server-read-affecting `Schedule::AfterMoment` tasks whose moment is NOT
    /// guaranteed strictly future by a non-overridden `next HH:MM` clock
    /// resource. Observed during fresh-start dry-runs so arming/firing before
    /// disarming fails closed without rejecting `when false` schedules.
    pub watch_after_moment_tasks: Vec<TaskId>,
    /// `true` when the entry or a reachable code/table reference was malformed
    /// or out of range (fail-closed).
    pub malformed: bool,
    /// Conservative startup write/mutation/refresh masks used solely for the
    /// parameterized-entry fallback when `entry.action` takes event parameters
    /// and cannot be dry-run without field values.
    startup_written_slots: Vec<bool>,
    startup_mutated_mutations: Vec<bool>,
    startup_refreshed_reads: Vec<bool>,
    clock_dependent_resources: Vec<bool>,
}

impl EntryServerDependencies {
    fn malformed() -> Self {
        Self {
            requires_server_answers: true,
            malformed: true,
            ..Self::default()
        }
    }

    fn requires_only() -> Self {
        Self {
            requires_server_answers: true,
            ..Self::default()
        }
    }
}

impl Plan {
    /// Returns `true` when starting `entry` may depend on server-evaluated
    /// answers (fact-triggered entries, facts, `assigned()` experiments,
    /// eagerly evaluated derives, server resources, server reads automatically
    /// asked by `Stepping::look`, server externs, client mutation `then`
    /// continuations, entry exit conditions, or entry-eligible tasks).
    ///
    /// Conservative, fail-closed, and strictly linear-time / O(1) stack depth:
    /// every code body, derive, read, action, and route is scanned at most once,
    /// preserving immediate early exits for `Place::Server` entries, server
    /// reads, and the first detected server dependency.
    pub fn entry_requires_server_answers(&self, entry: EntryId) -> bool {
        self.analyze_entry_server_dependencies(entry, true, &[], &[])
            .requires_server_answers
    }

    /// Computes the full server-dependency summary for starting `entry` in a
    /// single conservative, fail-closed, strictly linear-time / O(1) stack-depth
    /// worklist walk.
    ///
    /// Unlike [`Plan::entry_requires_server_answers`], this completes the walk so
    /// [`EntryServerDependencies::server_reads`], conditional read argument
    /// dependencies, and synchronous startup action effects are populated even
    /// when `entry` also has non-read server dependencies (such as
    /// `Place::Server`, `count(...)` facts, or told server sends like
    /// `exposed(...)`).
    pub fn entry_server_dependencies(&self, entry: EntryId) -> EntryServerDependencies {
        self.analyze_entry_server_dependencies(entry, false, &[], &[])
    }

    /// Same as [`Plan::entry_server_dependencies`], allowing callers to pass
    /// per-resource masks for host clock semantics:
    /// - `clock_dependent_resources[res]`: `true` when `Resource(res)` /
    ///   `ResourceState { resource: res, .. }` changes with `now` (e.g., a
    ///   non-overridden `next HH:MM` resource with a clock installed).
    /// - `future_time_of_day_resources[res]`: `true` when a direct
    ///   `Schedule::AfterMoment(Resource(res))` is guaranteed strictly future
    ///   (or `none`) on a fresh start (non-overridden `next HH:MM` resource).
    pub fn entry_server_dependencies_with_clock_resources(
        &self,
        entry: EntryId,
        clock_dependent_resources: &[bool],
        future_time_of_day_resources: &[bool],
    ) -> EntryServerDependencies {
        self.analyze_entry_server_dependencies(
            entry,
            false,
            clock_dependent_resources,
            future_time_of_day_resources,
        )
    }

    /// Conservative parameterized-entry fallback: returns `true` when conditional
    /// read `read`'s `when` guard transitively references any slot written,
    /// mutation mutated, read refreshed, clock instruction, clock-dependent
    /// resource, or derived-fact stamp (`SinceFact(Derive)`) that can change
    /// during startup of `deps`, or when `read` has no `when` or any table/code
    /// reference is malformed.
    pub fn read_when_may_change_at_start(&self, read: ReadId, deps: &EntryServerDependencies) -> bool {
        let Some(when_code) = self.tables().read(read).and_then(|r| r.when) else {
            return true;
        };
        self.code_reads_mutated_state(
            when_code,
            Some(read),
            &deps.startup_written_slots,
            &deps.startup_mutated_mutations,
            &deps.startup_refreshed_reads,
            &deps.clock_dependent_resources,
        )
    }

    /// Conservative parameterized-entry fallback: returns `true` when active
    /// read `read` is statically refreshed by a synchronous startup action of
    /// `deps`, or its `arguments` transitively reference any slot written,
    /// mutation mutated, read refreshed, clock instruction, clock-dependent
    /// resource, or derived-fact stamp that can change during startup of `deps`.
    pub fn read_arguments_or_refresh_may_invalidate_at_start(
        &self,
        read: ReadId,
        deps: &EntryServerDependencies,
    ) -> bool {
        if deps.startup_refreshed_reads.get(read.index()).copied().unwrap_or(true) {
            return true;
        }
        let Some(read_row) = self.tables().read(read) else {
            return true;
        };
        self.code_reads_mutated_state(
            read_row.arguments,
            Some(read),
            &deps.startup_written_slots,
            &deps.startup_mutated_mutations,
            &deps.startup_refreshed_reads,
            &deps.clock_dependent_resources,
        )
    }

    fn code_reads_mutated_state(
        &self,
        root_code: Code,
        skip_read: Option<ReadId>,
        written_slots: &[bool],
        mutated_mutations: &[bool],
        refreshed_reads: &[bool],
        clock_dependent_resources: &[bool],
    ) -> bool {
        let t = self.tables();
        let mut worklist = vec![root_code];
        let mut visited_codes: BTreeMap<u64, u32> = BTreeMap::new();
        visited_codes.insert(code_key(root_code), 0);
        let mut visited_derives = vec![false; t.derives.len()];
        let mut visited_reads = vec![false; t.reads.len()];
        if let Some(read) = skip_read
            && let Some(slot) = visited_reads.get_mut(read.index())
        {
            *slot = true;
        }

        while let Some(code) = worklist.pop() {
            let Some(instrs) = t.body(code) else {
                return true;
            };
            for &instr in instrs {
                match instr {
                    // `Record::make` leaves derive stamps unset while step 1's
                    // `Stepping::rework` stamps true derived facts; also reject
                    // clock-dependent expressions in the parameterized fallback.
                    Instr::Now | Instr::Since | Instr::SinceFact(_) => return true,
                    Instr::Resource(res) | Instr::ResourceState { resource: res, .. } => {
                        if clock_dependent_resources.get(res.index()).copied().unwrap_or(false) {
                            return true;
                        }
                    }
                    Instr::Slot(slot_id) => {
                        if written_slots.get(slot_id.index()).copied().unwrap_or(true) {
                            return true;
                        }
                    }
                    Instr::Mutation(m)
                    | Instr::MutationPending(m)
                    | Instr::MutationFailed(m)
                    | Instr::MutationFailure { mutation: m, .. }
                    | Instr::ClearMutation(m) => {
                        if mutated_mutations.get(m.index()).copied().unwrap_or(true) {
                            return true;
                        }
                    }
                    Instr::Derive(derive) => {
                        let Some(seen) = visited_derives.get_mut(derive.index()) else {
                            return true;
                        };
                        if !*seen {
                            *seen = true;
                            let Some(derive_row) = t.derives.get(derive.index()) else {
                                return true;
                            };
                            if visited_codes.insert(code_key(derive_row.body), 0).is_none() {
                                worklist.push(derive_row.body);
                            }
                        }
                    }
                    Instr::ReadValue(other)
                    | Instr::ReadPending(other)
                    | Instr::ReadFailed(other)
                    | Instr::ReadFailure { read: other, .. }
                    | Instr::ReadCurrent(other) => {
                        if refreshed_reads.get(other.index()).copied().unwrap_or(true) {
                            return true;
                        }
                        let Some(seen) = visited_reads.get_mut(other.index()) else {
                            return true;
                        };
                        if !*seen {
                            *seen = true;
                            let Some(other_row) = t.read(other) else {
                                return true;
                            };
                            if let Some(other_when) = other_row.when
                                && visited_codes.insert(code_key(other_when), 0).is_none()
                            {
                                worklist.push(other_when);
                            }
                            if visited_codes.insert(code_key(other_row.arguments), 0).is_none() {
                                worklist.push(other_row.arguments);
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
        false
    }

    /// Returns `(has_non_read_dep, malformed)` for `root_code` (used to isolate
    /// non-read server dependencies inside conditional read `arguments` from
    /// entry-wide non-read dependencies).
    fn code_non_read_server_deps(
        &self,
        root_code: Code,
        mutation_has_server_sender: &[bool],
        mutation_has_malformed_sender: &[bool],
    ) -> (bool, bool) {
        let t = self.tables();
        let mut worklist = vec![root_code];
        let mut visited_codes: BTreeMap<u64, u32> = BTreeMap::new();
        visited_codes.insert(code_key(root_code), 0);
        let mut visited_derives = vec![false; t.derives.len()];
        let mut visited_reads = vec![false; t.reads.len()];
        let mut has_non_read = false;
        let mut malformed = false;

        while let Some(code) = worklist.pop() {
            let Some(instrs) = t.body(code) else {
                malformed = true;
                continue;
            };
            for &instr in instrs {
                match instr {
                    Instr::Fact(_) | Instr::SinceFact(FactRef::Host(_)) => has_non_read = true,
                    Instr::SinceFact(FactRef::Derive(derive)) | Instr::Derive(derive) => {
                        let Some(seen) = visited_derives.get_mut(derive.index()) else {
                            malformed = true;
                            continue;
                        };
                        if !*seen {
                            *seen = true;
                            let Some(derive_row) = t.derives.get(derive.index()) else {
                                malformed = true;
                                continue;
                            };
                            if visited_codes.insert(code_key(derive_row.body), 0).is_none() {
                                worklist.push(derive_row.body);
                            }
                        }
                    }
                    Instr::Resource(res) | Instr::ResourceState { resource: res, .. } => {
                        match t.resources.get(res.index()) {
                            Some(res_row) if res_row.from == Place::Client => {}
                            Some(_) => has_non_read = true,
                            None => malformed = true,
                        }
                    }
                    Instr::ReadValue(other)
                    | Instr::ReadPending(other)
                    | Instr::ReadFailed(other)
                    | Instr::ReadFailure { read: other, .. }
                    | Instr::ReadCurrent(other) => {
                        let Some(seen) = visited_reads.get_mut(other.index()) else {
                            malformed = true;
                            continue;
                        };
                        if !*seen {
                            *seen = true;
                            let Some(other_row) = t.read(other) else {
                                malformed = true;
                                continue;
                            };
                            if let Some(other_when) = other_row.when
                                && visited_codes.insert(code_key(other_when), 0).is_none()
                            {
                                worklist.push(other_when);
                            }
                            if other_row.when.is_none()
                                && visited_codes.insert(code_key(other_row.arguments), 0).is_none()
                            {
                                worklist.push(other_row.arguments);
                            }
                        }
                    }
                    Instr::Mutation(mutation)
                    | Instr::MutationPending(mutation)
                    | Instr::MutationFailed(mutation)
                    | Instr::MutationFailure { mutation, .. } => {
                        if mutation_has_malformed_sender.get(mutation.index()).copied().unwrap_or(true) {
                            malformed = true;
                        } else if mutation_has_server_sender.get(mutation.index()).copied().unwrap_or(false) {
                            has_non_read = true;
                        }
                    }
                    _ => {}
                }
            }
        }
        (has_non_read, malformed)
    }

    fn analyze_entry_server_dependencies(
        &self,
        entry: EntryId,
        stop_early: bool,
        clock_dependent_resources: &[bool],
        future_time_of_day_resources: &[bool],
    ) -> EntryServerDependencies {
        let t = self.tables();
        let Some(row) = t.entries.get(entry.index()) else {
            return EntryServerDependencies::malformed();
        };
        let mut has_non_read =
            row.starts == Place::Server || matches!(row.on, On::Becomes(_) | On::BecomesNot(_));
        if stop_early && has_non_read {
            return EntryServerDependencies::requires_only();
        }
        let mut has_server_mutation = false;
        let mut malformed = false;
        let mut server_read_mask = vec![false; t.reads.len()];

        // `Stepping::look` evaluates every declared read's `when` and (when
        // active) `arguments` during the startup pass and automatically asks
        // any pending server read. Check server-read presence before seeding
        // derives/mutations so `stop_early` exits in O(R).
        let mut worklist: Vec<Code> = Vec::new();
        let mut visited_codes: BTreeMap<u64, u32> = BTreeMap::new();
        let mut visited_reads = vec![false; t.reads.len()];

        let push_code = |code: Code, worklist: &mut Vec<Code>, visited_codes: &mut BTreeMap<u64, u32>| {
            if visited_codes.insert(code_key(code), 0).is_none() {
                worklist.push(code);
            }
        };

        for (read_idx, read_row) in t.reads.iter().enumerate() {
            let Ok(read_u32) = u32::try_from(read_idx) else {
                if stop_early {
                    return EntryServerDependencies::requires_only();
                }
                malformed = true;
                continue;
            };
            let read_id = ReadId(read_u32);
            match t.read_source(read_id) {
                Some(ext) if ext.place == Place::Client => {}
                Some(_) => {
                    if stop_early {
                        return EntryServerDependencies::requires_only();
                    }
                    if let Some(slot) = server_read_mask.get_mut(read_idx) {
                        *slot = true;
                    } else {
                        malformed = true;
                    }
                }
                None => {
                    if stop_early {
                        return EntryServerDependencies::requires_only();
                    }
                    malformed = true;
                }
            }
            if let Some(slot) = visited_reads.get_mut(read_idx)
                && !*slot
            {
                *slot = true;
                if let Some(when) = read_row.when {
                    push_code(when, &mut worklist, &mut visited_codes);
                    // In static `stop_early` mode, conservatively scan conditional read
                    // arguments; in full mode, isolate conditional read arguments per
                    // read so proven-inactive reads do not pollute `has_non_read`.
                    if stop_early {
                        push_code(read_row.arguments, &mut worklist, &mut visited_codes);
                    }
                } else {
                    push_code(read_row.arguments, &mut worklist, &mut visited_codes);
                }
            }
        }

        // Precompute which mutations have any server or malformed extern sender once: O(S).
        let mut mutation_has_server_sender = vec![false; t.mutations.len()];
        let mut mutation_has_malformed_sender = vec![false; t.mutations.len()];
        for &(ext, mutation) in self.sent_into_pairs() {
            match t.externs.get(ext.index()) {
                Some(ext_row) if ext_row.place == Place::Client => {}
                Some(_) => {
                    if let Some(slot) = mutation_has_server_sender.get_mut(mutation.index()) {
                        *slot = true;
                    }
                }
                None => {
                    if let Some(slot) = mutation_has_malformed_sender.get_mut(mutation.index()) {
                        *slot = true;
                    }
                }
            }
        }

        let mut visited_derives = vec![false; t.derives.len()];
        let mut visited_actions = vec![false; t.actions.len()];
        let mut visited_routes = vec![false; t.routes.len()];
        let mut visited_stack_routes = vec![false; t.stack_routes.len()];
        let mut visited_all_stack_routes = false;

        let enqueue_action = |action: ActionId,
                              worklist: &mut Vec<Code>,
                              visited_codes: &mut BTreeMap<u64, u32>,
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
                                   visited_codes: &mut BTreeMap<u64, u32>,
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

        // Synchronous startup sources: `(Option<TaskId>, ActionId, is_non_future_after_moment)`.
        let mut sync_startup_sources: Vec<(Option<TaskId>, ActionId, bool)> = Vec::new();
        let mut eligible_tasks: Vec<TaskId> = Vec::new();

        if let Some(cond) = row.if_ {
            push_code(cond, &mut worklist, &mut visited_codes);
        }
        if !stop_early {
            sync_startup_sources.push((None, row.action, false));
        }
        if !enqueue_action(row.action, &mut worklist, &mut visited_codes, &mut visited_actions) {
            if stop_early {
                return EntryServerDependencies::requires_only();
            }
            malformed = true;
        }
        if let Some(else_action) = row.else_ {
            if !stop_early {
                sync_startup_sources.push((None, else_action, false));
            }
            if !enqueue_action(else_action, &mut worklist, &mut visited_codes, &mut visited_actions) {
                if stop_early {
                    return EntryServerDependencies::requires_only();
                }
                malformed = true;
            }
        }
        for exit in rows_slice(row.exits, &t.exits) {
            push_code(exit.condition, &mut worklist, &mut visited_codes);
        }

        // Tasks settle in the same start step (`nux-machine/src/step.rs`), except
        // tasks that own a different `On::Rest(Some(task))` entry (`tasks.rs:403`).
        for (task_idx, task) in t.tasks.iter().enumerate() {
            let Ok(task_u32) = u32::try_from(task_idx) else {
                if stop_early {
                    return EntryServerDependencies::requires_only();
                }
                malformed = true;
                continue;
            };
            let task_id = TaskId(task_u32);
            if task_own_entry(t, task_id, task).is_some_and(|owner| owner != entry) {
                continue;
            }
            if !stop_early {
                eligible_tasks.push(task_id);
            }
            push_code(task.when, &mut worklist, &mut visited_codes);
            if let Some(key) = task.key {
                push_code(key, &mut worklist, &mut visited_codes);
            }
            if let Schedule::AfterMoment(moment_code) = task.schedule {
                push_code(moment_code, &mut worklist, &mut visited_codes);
            }
            if !stop_early {
                match task.schedule {
                    Schedule::Change => sync_startup_sources.push((Some(task_id), task.action, false)),
                    Schedule::After(ms) if ms <= 0 => {
                        sync_startup_sources.push((Some(task_id), task.action, false));
                    }
                    Schedule::AfterMoment(moment_code)
                        if !is_future_time_of_day_code(t, moment_code, future_time_of_day_resources) =>
                    {
                        sync_startup_sources.push((Some(task_id), task.action, true));
                    }
                    Schedule::After(_) | Schedule::Every(_) | Schedule::AfterMoment(_) => {}
                }
            }
            if !enqueue_action(task.action, &mut worklist, &mut visited_codes, &mut visited_actions) {
                if stop_early {
                    return EntryServerDependencies::requires_only();
                }
                malformed = true;
            }
        }

        while let Some(code) = worklist.pop() {
            let Some(instrs) = t.body(code) else {
                if stop_early {
                    return EntryServerDependencies::requires_only();
                }
                malformed = true;
                continue;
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
                    Instr::Fact(_) | Instr::SinceFact(FactRef::Host(_)) => {
                        if stop_early {
                            return EntryServerDependencies::requires_only();
                        }
                        has_non_read = true;
                    }
                    Instr::SinceFact(FactRef::Derive(derive)) | Instr::Derive(derive) => {
                        let Some(slot) = visited_derives.get_mut(derive.index()) else {
                            if stop_early {
                                return EntryServerDependencies::requires_only();
                            }
                            malformed = true;
                            continue;
                        };
                        if !*slot {
                            *slot = true;
                            let Some(derive_row) = t.derives.get(derive.index()) else {
                                if stop_early {
                                    return EntryServerDependencies::requires_only();
                                }
                                malformed = true;
                                continue;
                            };
                            push_code(derive_row.body, &mut worklist, &mut visited_codes);
                        }
                    }
                    Instr::Resource(res) | Instr::ResourceState { resource: res, .. } => {
                        match t.resources.get(res.index()) {
                            Some(res_row) if res_row.from == Place::Client => {}
                            Some(_) => {
                                if stop_early {
                                    return EntryServerDependencies::requires_only();
                                }
                                has_non_read = true;
                            }
                            None => {
                                if stop_early {
                                    return EntryServerDependencies::requires_only();
                                }
                                malformed = true;
                            }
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
                            Some(_) => {
                                if stop_early {
                                    return EntryServerDependencies::requires_only();
                                }
                                if let Some(slot) = server_read_mask.get_mut(read.index()) {
                                    *slot = true;
                                } else {
                                    malformed = true;
                                }
                            }
                            None => {
                                if stop_early {
                                    return EntryServerDependencies::requires_only();
                                }
                                malformed = true;
                            }
                        }
                        if let Some(slot) = visited_reads.get_mut(read.index())
                            && !*slot
                        {
                            *slot = true;
                            if let Some(read_row) = t.read(read) {
                                if let Some(when) = read_row.when {
                                    push_code(when, &mut worklist, &mut visited_codes);
                                    if stop_early {
                                        push_code(read_row.arguments, &mut worklist, &mut visited_codes);
                                    }
                                } else {
                                    push_code(read_row.arguments, &mut worklist, &mut visited_codes);
                                }
                            }
                        }
                    }
                    Instr::Send(ext) => match t.externs.get(ext.index()) {
                        Some(ext_row) if ext_row.place == Place::Client => {}
                        Some(_) => {
                            if stop_early {
                                return EntryServerDependencies::requires_only();
                            }
                            has_non_read = true;
                        }
                        None => {
                            if stop_early {
                                return EntryServerDependencies::requires_only();
                            }
                            malformed = true;
                        }
                    },
                    Instr::SendInto { ext, mutation } => {
                        match t.externs.get(ext.index()) {
                            Some(ext_row) if ext_row.place == Place::Client => {}
                            Some(_) => {
                                if stop_early {
                                    return EntryServerDependencies::requires_only();
                                }
                                has_non_read = true;
                            }
                            None => {
                                if stop_early {
                                    return EntryServerDependencies::requires_only();
                                }
                                malformed = true;
                            }
                        }
                        // Client mutations run their `then` continuation action on reply
                        // (`Stepping::reply`), which may read server facts before presenting.
                        let Some(mut_row) = t.mutations.get(mutation.index()) else {
                            if stop_early {
                                return EntryServerDependencies::requires_only();
                            }
                            malformed = true;
                            continue;
                        };
                        if let Some(then_action) = mut_row.then
                            && !enqueue_action(
                                then_action,
                                &mut worklist,
                                &mut visited_codes,
                                &mut visited_actions,
                            )
                        {
                            if stop_early {
                                return EntryServerDependencies::requires_only();
                            }
                            malformed = true;
                        }
                    }
                    Instr::Mutation(mutation)
                    | Instr::MutationPending(mutation)
                    | Instr::MutationFailed(mutation)
                    | Instr::MutationFailure { mutation, .. }
                    | Instr::ClearMutation(mutation) => {
                        if mutation_has_malformed_sender.get(mutation.index()).copied().unwrap_or(true) {
                            if stop_early {
                                return EntryServerDependencies::requires_only();
                            }
                            malformed = true;
                        } else if mutation_has_server_sender.get(mutation.index()).copied().unwrap_or(false) {
                            if stop_early {
                                return EntryServerDependencies::requires_only();
                            }
                            has_non_read = true;
                        }
                    }
                    Instr::Go { route, .. } => {
                        let Some(slot) = visited_routes.get_mut(route.index()) else {
                            if stop_early {
                                return EntryServerDependencies::requires_only();
                            }
                            malformed = true;
                            continue;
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
                                if stop_early {
                                    return EntryServerDependencies::requires_only();
                                }
                                malformed = true;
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
                        if stop_early {
                            return EntryServerDependencies::requires_only();
                        }
                        malformed = true;
                        break;
                    };
                    if !enqueue_stack_route(
                        StackRouteId(id_u32),
                        &mut visited_stack_routes,
                        &mut worklist,
                        &mut visited_codes,
                        &mut visited_actions,
                    ) {
                        if stop_early {
                            return EntryServerDependencies::requires_only();
                        }
                        malformed = true;
                    }
                }
            }
        }

        if stop_early {
            return EntryServerDependencies::default();
        }

        // Isolate non-read server dependencies inside conditional read `arguments`
        // so proven-inactive reads never force a live server answer.
        let mut conditional_reads_with_non_read_deps = Vec::new();
        for (read_idx, read_row) in t.reads.iter().enumerate() {
            if read_row.when.is_none() {
                continue;
            }
            let Ok(read_u32) = u32::try_from(read_idx) else {
                malformed = true;
                continue;
            };
            let (arg_non_read, arg_malformed) = self.code_non_read_server_deps(
                read_row.arguments,
                &mutation_has_server_sender,
                &mutation_has_malformed_sender,
            );
            if arg_malformed {
                malformed = true;
            }
            if arg_non_read {
                conditional_reads_with_non_read_deps.push(ReadId(read_u32));
            }
        }

        // Step A: Linear O(bytecode) backward pass computing which tasks (across
        // ALL schedules, including deferred timers for restored checkpoints) and
        // which reads/slots/mutations/derives can affect server dependencies.
        let mut relevant_slot = vec![false; t.slots.len()];
        let mut relevant_mutation_status = vec![false; t.mutations.len()];
        let mut relevant_mutation_value = vec![false; t.mutations.len()];
        let mut relevant_read = vec![false; t.reads.len()];
        let mut relevant_derive = vec![false; t.derives.len()];
        let mut scanned_read = vec![false; t.reads.len()];
        let mut scanned_derive = vec![false; t.derives.len()];
        let mut server_affecting_tasks = vec![false; t.tasks.len()];
        let mut scanned_task = vec![false; t.tasks.len()];
        let mut entry_actions_relevant = [false; 2];
        let mut scanned_entry_actions = [false; 2];
        let entry_actions = [Some(row.action), row.else_];
        let mut scanned_exits = false;
        let mut scanned_exit_tasks = false;

        for (idx, &is_srv) in server_read_mask.iter().enumerate() {
            if is_srv && let Some(slot) = relevant_read.get_mut(idx) {
                *slot = true;
            }
        }
        for &r in &conditional_reads_with_non_read_deps {
            if let Some(slot) = relevant_read.get_mut(r.index()) {
                *slot = true;
            }
        }

        let action_directly_affects_server_reads = |action: ActionId, malformed: &mut bool| -> bool {
            let Some(action_row) = t.actions.get(action.index()) else {
                *malformed = true;
                return true;
            };
            let Some(instrs) = t.body(action_row.body) else {
                *malformed = true;
                return true;
            };
            instrs.iter().any(|&instr| match instr {
                Instr::Refresh(r) => t.read_source(r).is_none_or(|s| s.place != Place::Client),
                _ => false,
            })
        };

        let action_touches_relevant = |action: ActionId,
                                       rel_slots: &[bool],
                                       rel_mut_status: &[bool],
                                       rel_mut_value: &[bool],
                                       rel_reads: &[bool]|
         -> bool {
            let Some(action_row) = t.actions.get(action.index()) else {
                return true;
            };
            if rows_slice(action_row.writes, &t.writes)
                .iter()
                .any(|w| rel_slots.get(w.slot.index()).copied().unwrap_or(true))
            {
                return true;
            }
            let Some(instrs) = t.body(action_row.body) else {
                return true;
            };
            instrs.iter().any(|&instr| match instr {
                Instr::StoreSlot(s) => rel_slots.get(s.index()).copied().unwrap_or(true),
                // `MutationRecord::send` updates pending/failure state but never
                // mutates the mutation's reply value (`Instr::Mutation`); only
                // `ClearMutation` clears both reply value and status.
                Instr::SendInto { mutation: m, .. } => rel_mut_status.get(m.index()).copied().unwrap_or(true),
                Instr::ClearMutation(m) => {
                    rel_mut_status.get(m.index()).copied().unwrap_or(true)
                        || rel_mut_value.get(m.index()).copied().unwrap_or(true)
                }
                Instr::Refresh(r) => rel_reads.get(r.index()).copied().unwrap_or(true),
                _ => false,
            })
        };

        for (slot_idx, opt_action) in entry_actions.iter().enumerate() {
            if let Some(action) = *opt_action
                && action_directly_affects_server_reads(action, &mut malformed)
                && let Some(flag) = entry_actions_relevant.get_mut(slot_idx)
            {
                *flag = true;
            }
        }
        for &task_id in &eligible_tasks {
            if let Some(task_row) = t.tasks.get(task_id.index()) {
                if action_directly_affects_server_reads(task_row.action, &mut malformed)
                    && let Some(flag) = server_affecting_tasks.get_mut(task_id.index())
                {
                    *flag = true;
                }
            } else {
                malformed = true;
            }
        }

        let mark_code_inputs = |code: Code,
                                rel_slots: &mut [bool],
                                rel_mut_status: &mut [bool],
                                rel_mut_value: &mut [bool],
                                rel_reads: &mut [bool],
                                rel_derives: &mut [bool],
                                malformed: &mut bool|
         -> bool {
            let Some(instrs) = t.body(code) else {
                *malformed = true;
                return false;
            };
            let mut added = false;
            for &instr in instrs {
                match instr {
                    Instr::Slot(s) => {
                        if let Some(flag) = rel_slots.get_mut(s.index())
                            && !*flag
                        {
                            *flag = true;
                            added = true;
                        }
                    }
                    Instr::Mutation(m) => {
                        if let Some(flag) = rel_mut_value.get_mut(m.index())
                            && !*flag
                        {
                            *flag = true;
                            added = true;
                        }
                    }
                    Instr::MutationPending(m)
                    | Instr::MutationFailed(m)
                    | Instr::MutationFailure { mutation: m, .. } => {
                        if let Some(flag) = rel_mut_status.get_mut(m.index())
                            && !*flag
                        {
                            *flag = true;
                            added = true;
                        }
                    }
                    Instr::Derive(d) | Instr::SinceFact(FactRef::Derive(d)) => {
                        if let Some(flag) = rel_derives.get_mut(d.index())
                            && !*flag
                        {
                            *flag = true;
                            added = true;
                        }
                    }
                    Instr::ReadValue(r)
                    | Instr::ReadPending(r)
                    | Instr::ReadFailed(r)
                    | Instr::ReadFailure { read: r, .. }
                    | Instr::ReadCurrent(r) => {
                        if let Some(flag) = rel_reads.get_mut(r.index())
                            && !*flag
                        {
                            *flag = true;
                            added = true;
                        }
                    }
                    _ => {}
                }
            }
            added
        };

        loop {
            let mut changed = false;
            // Scan newly-relevant derives and reads in reverse row order so
            // chains propagate in a single pass.
            let mut next_r = t.reads.len();
            for row_pos in (0..=t.derives.len()).rev() {
                if let Some(derive_row) = t.derives.get(row_pos)
                    && relevant_derive.get(row_pos).copied().unwrap_or(false)
                    && !scanned_derive.get(row_pos).copied().unwrap_or(true)
                {
                    if let Some(s) = scanned_derive.get_mut(row_pos) {
                        *s = true;
                    }
                    changed |= mark_code_inputs(
                        derive_row.body,
                        &mut relevant_slot,
                        &mut relevant_mutation_status,
                        &mut relevant_mutation_value,
                        &mut relevant_read,
                        &mut relevant_derive,
                        &mut malformed,
                    );
                }
                while next_r > 0 {
                    let candidate = next_r.saturating_sub(1);
                    let Some(read_row) = t.reads.get(candidate) else {
                        break;
                    };
                    if (read_row.position as usize) < row_pos {
                        break;
                    }
                    next_r = candidate;
                    if relevant_read.get(candidate).copied().unwrap_or(false)
                        && !scanned_read.get(candidate).copied().unwrap_or(true)
                    {
                        if let Some(s) = scanned_read.get_mut(candidate) {
                            *s = true;
                        }
                        if let Some(w) = read_row.when {
                            changed |= mark_code_inputs(
                                w,
                                &mut relevant_slot,
                                &mut relevant_mutation_status,
                                &mut relevant_mutation_value,
                                &mut relevant_read,
                                &mut relevant_derive,
                                &mut malformed,
                            );
                        }
                        changed |= mark_code_inputs(
                            read_row.arguments,
                            &mut relevant_slot,
                            &mut relevant_mutation_status,
                            &mut relevant_mutation_value,
                            &mut relevant_read,
                            &mut relevant_derive,
                            &mut malformed,
                        );
                    }
                }
            }

            let mut any_server_source = false;
            for (slot_idx, opt_action) in entry_actions.iter().enumerate() {
                if let Some(action) = *opt_action {
                    if !entry_actions_relevant.get(slot_idx).copied().unwrap_or(false)
                        && action_touches_relevant(
                            action,
                            &relevant_slot,
                            &relevant_mutation_status,
                            &relevant_mutation_value,
                            &relevant_read,
                        )
                        && let Some(flag) = entry_actions_relevant.get_mut(slot_idx)
                    {
                        *flag = true;
                        changed = true;
                    }
                    if entry_actions_relevant.get(slot_idx).copied().unwrap_or(false) {
                        any_server_source = true;
                        if !scanned_entry_actions.get(slot_idx).copied().unwrap_or(true) {
                            if let Some(s) = scanned_entry_actions.get_mut(slot_idx) {
                                *s = true;
                            }
                            if let Some(action_row) = t.actions.get(action.index()) {
                                changed |= mark_code_inputs(
                                    action_row.body,
                                    &mut relevant_slot,
                                    &mut relevant_mutation_status,
                                    &mut relevant_mutation_value,
                                    &mut relevant_read,
                                    &mut relevant_derive,
                                    &mut malformed,
                                );
                            }
                        }
                    }
                }
            }
            for &task_id in &eligible_tasks {
                let idx = task_id.index();
                let Some(task_row) = t.tasks.get(idx) else {
                    continue;
                };
                if !server_affecting_tasks.get(idx).copied().unwrap_or(false)
                    && action_touches_relevant(
                        task_row.action,
                        &relevant_slot,
                        &relevant_mutation_status,
                        &relevant_mutation_value,
                        &relevant_read,
                    )
                    && let Some(flag) = server_affecting_tasks.get_mut(idx)
                {
                    *flag = true;
                    changed = true;
                }
                if server_affecting_tasks.get(idx).copied().unwrap_or(false) {
                    any_server_source = true;
                    if !scanned_task.get(idx).copied().unwrap_or(true) {
                        if let Some(s) = scanned_task.get_mut(idx) {
                            *s = true;
                        }
                        changed |= mark_code_inputs(
                            task_row.when,
                            &mut relevant_slot,
                            &mut relevant_mutation_status,
                            &mut relevant_mutation_value,
                            &mut relevant_read,
                            &mut relevant_derive,
                            &mut malformed,
                        );
                        if let Some(k) = task_row.key {
                            changed |= mark_code_inputs(
                                k,
                                &mut relevant_slot,
                                &mut relevant_mutation_status,
                                &mut relevant_mutation_value,
                                &mut relevant_read,
                                &mut relevant_derive,
                                &mut malformed,
                            );
                        }
                        if let Schedule::AfterMoment(m) = task_row.schedule {
                            changed |= mark_code_inputs(
                                m,
                                &mut relevant_slot,
                                &mut relevant_mutation_status,
                                &mut relevant_mutation_value,
                                &mut relevant_read,
                                &mut relevant_derive,
                                &mut malformed,
                            );
                        }
                        if let Some(action_row) = t.actions.get(task_row.action.index()) {
                            changed |= mark_code_inputs(
                                action_row.body,
                                &mut relevant_slot,
                                &mut relevant_mutation_status,
                                &mut relevant_mutation_value,
                                &mut relevant_read,
                                &mut relevant_derive,
                                &mut malformed,
                            );
                        }
                    }
                }
            }
            if any_server_source && !scanned_exits {
                scanned_exits = true;
                for exit in rows_slice(row.exits, &t.exits) {
                    changed |= mark_code_inputs(
                        exit.condition,
                        &mut relevant_slot,
                        &mut relevant_mutation_status,
                        &mut relevant_mutation_value,
                        &mut relevant_read,
                        &mut relevant_derive,
                        &mut malformed,
                    );
                }
            }
            let any_sync_server_task = sync_startup_sources.iter().any(|&(task_opt, _, _)| {
                task_opt.is_some_and(|id| server_affecting_tasks.get(id.index()).copied().unwrap_or(false))
            });
            if any_sync_server_task && !scanned_exit_tasks {
                scanned_exit_tasks = true;
                for &(task_opt, action, _) in &sync_startup_sources {
                    let Some(task_id) = task_opt else {
                        continue;
                    };
                    let idx = task_id.index();
                    if server_affecting_tasks.get(idx).copied().unwrap_or(false) {
                        continue;
                    }
                    let has_exit = t.actions.get(action.index()).is_none_or(|ar| {
                        t.body(ar.body)
                            .is_none_or(|instrs| instrs.iter().any(|instr| matches!(instr, Instr::Exit)))
                    });
                    if has_exit && let Some(flag) = server_affecting_tasks.get_mut(idx) {
                        *flag = true;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }

        // Step B: Precompute in linear interleaved row order which derives and
        // reads transitively depend on the clock (`Now`, `Since`, `SinceFact`,
        // or non-overridden `next HH:MM` clock resources), keeping read `when`
        // and `arguments` clock dependencies separate so provably inactive
        // reads with clock arguments never block readiness.
        let mut derive_reads_clock = vec![false; t.derives.len()];
        let mut read_when_reads_clock = vec![false; t.reads.len()];
        let mut read_args_reads_clock = vec![false; t.reads.len()];
        let body_reads_clock = |code: Code,
                                d_clock: &[bool],
                                r_when_clock: &[bool],
                                malformed: &mut bool|
         -> bool {
            let Some(instrs) = t.body(code) else {
                *malformed = true;
                return true;
            };
            instrs.iter().any(|&instr| match instr {
                Instr::Now | Instr::Since | Instr::SinceFact(_) => true,
                Instr::Resource(res) | Instr::ResourceState { resource: res, .. } => {
                    clock_dependent_resources.get(res.index()).copied().unwrap_or(false)
                }
                Instr::Derive(d) => d_clock.get(d.index()).copied().unwrap_or(true),
                Instr::ReadValue(r)
                | Instr::ReadPending(r)
                | Instr::ReadFailed(r)
                | Instr::ReadFailure { read: r, .. }
                | Instr::ReadCurrent(r) => r_when_clock.get(r.index()).copied().unwrap_or(true),
                _ => false,
            })
        };
        let mut next_read = 0usize;
        for row_pos in 0..=t.derives.len() {
            while let Some(read_row) = t.reads.get(next_read).filter(|r| r.position as usize <= row_pos) {
                let wc = read_row.when.is_some_and(|w| {
                    body_reads_clock(w, &derive_reads_clock, &read_when_reads_clock, &mut malformed)
                });
                let ac = body_reads_clock(
                    read_row.arguments,
                    &derive_reads_clock,
                    &read_when_reads_clock,
                    &mut malformed,
                );
                if let Some(slot) = read_when_reads_clock.get_mut(next_read) {
                    *slot = wc;
                }
                if let Some(slot) = read_args_reads_clock.get_mut(next_read) {
                    *slot = ac;
                }
                next_read = next_read.saturating_add(1);
            }
            if let Some(derive_row) = t.derives.get(row_pos) {
                let dc = body_reads_clock(
                    derive_row.body,
                    &derive_reads_clock,
                    &read_when_reads_clock,
                    &mut malformed,
                );
                if let Some(slot) = derive_reads_clock.get_mut(row_pos) {
                    *slot = dc;
                }
            }
        }

        // Entry exit conditions (`Stepping::past_check`) run before the entry
        // action; if any exit condition depends on the clock, whether the entry
        // action executes (and its server effects) depends on `start(now)`.
        let entry_exit_reads_clock = rows_slice(row.exits, &t.exits).iter().any(|exit| {
            body_reads_clock(
                exit.condition,
                &derive_reads_clock,
                &read_when_reads_clock,
                &mut malformed,
            )
        });

        // Step C: Collect conservative startup write/mutation/refresh masks
        // (for the parameterized-entry fallback) and run exact per-instruction
        // forward clock-taint propagation across synchronous startup sources.
        let mut startup_written_slots = vec![false; t.slots.len()];
        let mut startup_mutated_mutations = vec![false; t.mutations.len()];
        let mut startup_refreshed_reads = vec![false; t.reads.len()];

        for &(_, action, _) in &sync_startup_sources {
            let Some(action_row) = t.actions.get(action.index()) else {
                malformed = true;
                continue;
            };
            for write in rows_slice(action_row.writes, &t.writes) {
                if let Some(slot) = startup_written_slots.get_mut(write.slot.index()) {
                    *slot = true;
                } else {
                    malformed = true;
                }
            }
            let Some(instrs) = t.body(action_row.body) else {
                malformed = true;
                continue;
            };
            for &instr in instrs {
                match instr {
                    Instr::StoreSlot(slot_id) => {
                        if let Some(slot) = startup_written_slots.get_mut(slot_id.index()) {
                            *slot = true;
                        } else {
                            malformed = true;
                        }
                    }
                    Instr::SendInto { ext, mutation } => {
                        if t.externs.get(ext.index()).is_none_or(|e| e.place != Place::Client) {
                            has_server_mutation = true;
                        }
                        if let Some(slot) = startup_mutated_mutations.get_mut(mutation.index()) {
                            *slot = true;
                        } else {
                            malformed = true;
                        }
                    }
                    Instr::ClearMutation(mutation) => {
                        if let Some(slot) = startup_mutated_mutations.get_mut(mutation.index()) {
                            *slot = true;
                        } else {
                            malformed = true;
                        }
                    }
                    Instr::Refresh(read_id) => {
                        if let Some(slot) = startup_refreshed_reads.get_mut(read_id.index())
                            && t.read_source(read_id).is_some()
                        {
                            *slot = true;
                        } else {
                            malformed = true;
                        }
                    }
                    _ => {}
                }
            }
        }

        let mut clock_written_slots = vec![false; t.slots.len()];
        let mut clock_mutated_mutations = vec![false; t.mutations.len()];
        let mut clock_refreshed_reads = vec![false; t.reads.len()];
        let mut derive_tainted = derive_reads_clock.clone();
        let mut read_when_tainted = read_when_reads_clock.clone();
        let mut read_args_tainted = read_args_reads_clock.clone();
        let mut has_clock_dependent_startup_action = false;
        let mut clock_exit_reached = entry_exit_reads_clock;
        let mut source_full_tainted = vec![false; sync_startup_sources.len()];

        // A non-future `AfterMoment` task that executes `Instr::Exit` could
        // terminate startup at `probe_now` before a later server-affecting
        // startup task runs (whereas an earlier `start(now)` would not exit).
        for &(task_opt, action, is_after_moment) in &sync_startup_sources {
            if is_after_moment
                && task_opt.is_some()
                && let Some(action_row) = t.actions.get(action.index())
                && t.body(action_row.body)
                    .is_none_or(|instrs| instrs.iter().any(|instr| matches!(instr, Instr::Exit)))
            {
                clock_exit_reached = true;
            }
        }

        let body_reads_clock_or_tainted = |code: Code,
                                           c_slots: &[bool],
                                           c_muts: &[bool],
                                           c_reads: &[bool],
                                           d_tainted: &[bool],
                                           r_when_tainted: &[bool],
                                           malformed: &mut bool|
         -> bool {
            let Some(instrs) = t.body(code) else {
                *malformed = true;
                return true;
            };
            instrs.iter().any(|&instr| match instr {
                Instr::Now | Instr::Since | Instr::SinceFact(_) => true,
                Instr::Resource(res) | Instr::ResourceState { resource: res, .. } => {
                    clock_dependent_resources.get(res.index()).copied().unwrap_or(false)
                }
                Instr::Slot(s) => c_slots.get(s.index()).copied().unwrap_or(true),
                Instr::Mutation(m)
                | Instr::MutationPending(m)
                | Instr::MutationFailed(m)
                | Instr::MutationFailure { mutation: m, .. }
                | Instr::ClearMutation(m) => c_muts.get(m.index()).copied().unwrap_or(true),
                Instr::Derive(d) => d_tainted.get(d.index()).copied().unwrap_or(true),
                Instr::ReadValue(r)
                | Instr::ReadPending(r)
                | Instr::ReadFailed(r)
                | Instr::ReadFailure { read: r, .. }
                | Instr::ReadCurrent(r) => {
                    c_reads.get(r.index()).copied().unwrap_or(true)
                        || r_when_tainted.get(r.index()).copied().unwrap_or(true)
                }
                _ => false,
            })
        };

        loop {
            let mut changed = false;
            for (src_idx, &(task_opt, action, is_after_moment)) in sync_startup_sources.iter().enumerate() {
                // Non-future `AfterMoment` tasks are checked dynamically via
                // `watch_after_moment_tasks` (and directly on `t.tasks` for
                // parameterized starts) so `when false` schedules never block
                // readiness; still analyze their guard/body if their guard
                // itself is clock-tainted or `clock_exit_reached`.
                let mut initial_ctrl = clock_exit_reached && (task_opt.is_some() || entry_exit_reads_clock);
                if !initial_ctrl && let Some(task_id) = task_opt {
                    if let Some(task_row) = t.tasks.get(task_id.index()) {
                        initial_ctrl = body_reads_clock_or_tainted(
                            task_row.when,
                            &clock_written_slots,
                            &clock_mutated_mutations,
                            &clock_refreshed_reads,
                            &derive_tainted,
                            &read_when_tainted,
                            &mut malformed,
                        ) || task_row.key.is_some_and(|k| {
                            body_reads_clock_or_tainted(
                                k,
                                &clock_written_slots,
                                &clock_mutated_mutations,
                                &clock_refreshed_reads,
                                &derive_tainted,
                                &read_when_tainted,
                                &mut malformed,
                            )
                        });
                    } else {
                        malformed = true;
                        initial_ctrl = true;
                    }
                }
                if is_after_moment && !initial_ctrl {
                    continue;
                }
                if initial_ctrl && source_full_tainted.get(src_idx).copied().unwrap_or(false) {
                    continue;
                }
                if initial_ctrl && let Some(flag) = source_full_tainted.get_mut(src_idx) {
                    *flag = true;
                }
                let out = analyze_action_clock_taint(
                    t,
                    action,
                    initial_ctrl,
                    clock_dependent_resources,
                    &clock_written_slots,
                    &clock_mutated_mutations,
                    &clock_refreshed_reads,
                    &derive_tainted,
                    &read_when_tainted,
                );
                if out.malformed {
                    malformed = true;
                }
                if out.server_refresh || out.clock_fault {
                    has_clock_dependent_startup_action = true;
                    break;
                }
                if out.clock_exit && !clock_exit_reached {
                    clock_exit_reached = true;
                    changed = true;
                }
                for slot_id in out.written_slots {
                    if let Some(slot) = clock_written_slots.get_mut(slot_id.index())
                        && !*slot
                    {
                        *slot = true;
                        changed = true;
                    }
                }
                for mut_id in out.mutated_mutations {
                    if let Some(slot) = clock_mutated_mutations.get_mut(mut_id.index())
                        && !*slot
                    {
                        *slot = true;
                        changed = true;
                    }
                }
                for read_id in out.refreshed_reads {
                    if let Some(slot) = clock_refreshed_reads.get_mut(read_id.index())
                        && !*slot
                    {
                        *slot = true;
                        changed = true;
                    }
                }
            }
            if has_clock_dependent_startup_action {
                break;
            }

            // Recompute derive/read clock-taint in interleaved row order.
            let mut r_idx = 0usize;
            for row_pos in 0..=t.derives.len() {
                while let Some(read_row) = t.reads.get(r_idx).filter(|r| r.position as usize <= row_pos) {
                    let wt = read_when_reads_clock.get(r_idx).copied().unwrap_or(true)
                        || read_row.when.is_some_and(|w| {
                            body_reads_clock_or_tainted(
                                w,
                                &clock_written_slots,
                                &clock_mutated_mutations,
                                &clock_refreshed_reads,
                                &derive_tainted,
                                &read_when_tainted,
                                &mut malformed,
                            )
                        });
                    let at = read_args_reads_clock.get(r_idx).copied().unwrap_or(true)
                        || clock_refreshed_reads.get(r_idx).copied().unwrap_or(false)
                        || body_reads_clock_or_tainted(
                            read_row.arguments,
                            &clock_written_slots,
                            &clock_mutated_mutations,
                            &clock_refreshed_reads,
                            &derive_tainted,
                            &read_when_tainted,
                            &mut malformed,
                        );
                    if let Some(slot) = read_when_tainted.get_mut(r_idx)
                        && wt
                        && !*slot
                    {
                        *slot = true;
                        changed = true;
                    }
                    if let Some(slot) = read_args_tainted.get_mut(r_idx)
                        && at
                        && !*slot
                    {
                        *slot = true;
                    }
                    r_idx = r_idx.saturating_add(1);
                }
                if let Some(derive_row) = t.derives.get(row_pos) {
                    let dt = derive_reads_clock.get(row_pos).copied().unwrap_or(true)
                        || body_reads_clock_or_tainted(
                            derive_row.body,
                            &clock_written_slots,
                            &clock_mutated_mutations,
                            &clock_refreshed_reads,
                            &derive_tainted,
                            &read_when_tainted,
                            &mut malformed,
                        );
                    if let Some(slot) = derive_tainted.get_mut(row_pos)
                        && dt
                        && !*slot
                    {
                        *slot = true;
                        changed = true;
                    }
                }
            }
            if !clock_exit_reached
                && rows_slice(row.exits, &t.exits).iter().any(|exit| {
                    body_reads_clock_or_tainted(
                        exit.condition,
                        &clock_written_slots,
                        &clock_mutated_mutations,
                        &clock_refreshed_reads,
                        &derive_tainted,
                        &read_when_tainted,
                        &mut malformed,
                    )
                })
            {
                clock_exit_reached = true;
                changed = true;
            }
            if !changed {
                break;
            }
        }

        // Any relevant read whose `when` guard is clock-dependent/tainted
        // unconditionally blocks readiness; any relevant read whose ONLY clock
        // dependence is in `arguments` goes into `clock_arg_reads` so provably
        // inactive reads never block readiness.
        let mut clock_arg_reads = Vec::new();
        for idx in 0..t.reads.len() {
            if !relevant_read.get(idx).copied().unwrap_or(false) {
                continue;
            }
            if read_when_tainted.get(idx).copied().unwrap_or(true) {
                has_clock_dependent_startup_action = true;
            } else if read_args_tainted.get(idx).copied().unwrap_or(false) {
                match u32::try_from(idx) {
                    Ok(id) => clock_arg_reads.push(ReadId(id)),
                    Err(_) => malformed = true,
                }
            }
        }

        let mut server_reads = Vec::new();
        for (idx, &needed) in server_read_mask.iter().enumerate() {
            if needed {
                match u32::try_from(idx) {
                    Ok(id) => server_reads.push(ReadId(id)),
                    Err(_) => malformed = true,
                }
            }
        }

        let mut watch_after_moment_tasks = Vec::new();
        for &(task_opt, _, is_after_moment) in &sync_startup_sources {
            if is_after_moment
                && let Some(task_id) = task_opt
                && server_affecting_tasks.get(task_id.index()).copied().unwrap_or(true)
            {
                watch_after_moment_tasks.push(task_id);
            }
        }

        let requires_server_answers = malformed
            || has_non_read
            || !server_reads.is_empty()
            || !conditional_reads_with_non_read_deps.is_empty();
        EntryServerDependencies {
            requires_server_answers,
            server_reads,
            conditional_reads_with_non_read_deps,
            has_non_read_server_dependency: has_non_read,
            has_server_mutation,
            has_clock_dependent_startup_action,
            clock_arg_reads,
            server_affecting_tasks,
            watch_after_moment_tasks,
            malformed,
            startup_written_slots,
            startup_mutated_mutations,
            startup_refreshed_reads,
            clock_dependent_resources: clock_dependent_resources.to_vec(),
        }
    }
}

#[derive(Default)]
struct ActionTaintOut {
    written_slots: Vec<SlotId>,
    mutated_mutations: Vec<MutationId>,
    refreshed_reads: Vec<ReadId>,
    server_refresh: bool,
    clock_exit: bool,
    clock_fault: bool,
    malformed: bool,
}

fn local_bit(index: u16) -> u64 {
    1u64.checked_shl(u32::from(index)).unwrap_or(0)
}

fn join_taint_stacks(a: Option<Vec<bool>>, b: Option<Vec<bool>>) -> Option<Vec<bool>> {
    match (a, b) {
        (Some(mut a), Some(b)) => {
            if a.len() < b.len() {
                a.resize(b.len(), false);
            }
            for (x, y) in a.iter_mut().zip(b) {
                *x |= y;
            }
            Some(a)
        }
        (a, None) => a,
        (None, b) => b,
    }
}

fn conservative_whole_action_taint(t: &Tables, action: ActionId) -> ActionTaintOut {
    let mut out = ActionTaintOut::default();
    let Some(action_row) = t.actions.get(action.index()) else {
        out.malformed = true;
        return out;
    };
    for write in rows_slice(action_row.writes, &t.writes) {
        out.written_slots.push(write.slot);
    }
    let Some(instrs) = t.body(action_row.body) else {
        out.malformed = true;
        return out;
    };
    for &instr in instrs {
        match instr {
            Instr::StoreSlot(s) => out.written_slots.push(s),
            Instr::SendInto { mutation, .. } => {
                out.mutated_mutations.push(mutation);
            }
            Instr::ClearMutation(m) => out.mutated_mutations.push(m),
            Instr::Refresh(r) => {
                out.refreshed_reads.push(r);
                if t.read_source(r).is_none_or(|s| s.place != Place::Client) {
                    out.server_refresh = true;
                }
            }
            Instr::Exit => out.clock_exit = true,
            Instr::Unwrap => out.clock_fault = true,
            _ => {}
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn analyze_action_clock_taint(
    t: &Tables,
    action: ActionId,
    initial_ctrl_tainted: bool,
    clock_dependent_resources: &[bool],
    tainted_slots: &[bool],
    tainted_mutations: &[bool],
    tainted_reads: &[bool],
    derive_tainted: &[bool],
    read_when_tainted: &[bool],
) -> ActionTaintOut {
    if initial_ctrl_tainted {
        return conservative_whole_action_taint(t, action);
    }
    let Some(action_row) = t.actions.get(action.index()) else {
        return ActionTaintOut {
            malformed: true,
            ..ActionTaintOut::default()
        };
    };
    let Some(instrs) = t.body(action_row.body) else {
        return ActionTaintOut {
            malformed: true,
            ..ActionTaintOut::default()
        };
    };
    let instr_is_taint_source = |instr: Instr| -> bool {
        match instr {
            Instr::Now | Instr::Since | Instr::SinceFact(_) => true,
            Instr::Resource(res) | Instr::ResourceState { resource: res, .. } => {
                clock_dependent_resources.get(res.index()).copied().unwrap_or(false)
            }
            Instr::Slot(s) => tainted_slots.get(s.index()).copied().unwrap_or(true),
            Instr::Mutation(m)
            | Instr::MutationPending(m)
            | Instr::MutationFailed(m)
            | Instr::MutationFailure { mutation: m, .. } => {
                tainted_mutations.get(m.index()).copied().unwrap_or(true)
            }
            Instr::Derive(d) => derive_tainted.get(d.index()).copied().unwrap_or(true),
            Instr::ReadValue(r)
            | Instr::ReadPending(r)
            | Instr::ReadFailed(r)
            | Instr::ReadFailure { read: r, .. }
            | Instr::ReadCurrent(r) => {
                tainted_reads.get(r.index()).copied().unwrap_or(true)
                    || read_when_tainted.get(r.index()).copied().unwrap_or(true)
            }
            _ => false,
        }
    };
    if !instrs.iter().copied().any(instr_is_taint_source) {
        return ActionTaintOut::default();
    }

    // Compute immediate post-dominators over top-level instructions (forward
    // DAG only, bounded by `MAX_IPDOM_STEPS`).
    const MAX_IPDOM_STEPS: usize = 16_384;
    let n = instrs.len();
    let mut top_level = vec![false; n];
    let mut scan_pc = 0usize;
    while scan_pc < n {
        if let Some(flag) = top_level.get_mut(scan_pc) {
            *flag = true;
        }
        match instrs.get(scan_pc) {
            Some(Instr::Map { len, .. } | Instr::Filter { len, .. }) => {
                scan_pc = scan_pc.saturating_add(1).saturating_add(*len as usize);
            }
            _ => scan_pc = scan_pc.saturating_add(1),
        }
    }
    let mut ipdom = vec![n; n.saturating_add(1)];
    let mut ipdom_steps = 0usize;
    for pc in (0..n).rev() {
        if !top_level.get(pc).copied().unwrap_or(false) {
            continue;
        }
        let Some(&instr) = instrs.get(pc) else {
            return conservative_whole_action_taint(t, action);
        };
        let target_ipdom = match instr {
            Instr::Return => n,
            Instr::Jump(target) => {
                let target = target as usize;
                if target <= pc || target > n {
                    return conservative_whole_action_taint(t, action);
                }
                target
            }
            Instr::JumpIfFalse(target) | Instr::JumpIfNone(target) => {
                let target = target as usize;
                if target <= pc || target > n {
                    return conservative_whole_action_taint(t, action);
                }
                let mut a = pc.saturating_add(1);
                let mut b = target;
                while a != b {
                    ipdom_steps = ipdom_steps.saturating_add(1);
                    if ipdom_steps > MAX_IPDOM_STEPS {
                        return conservative_whole_action_taint(t, action);
                    }
                    if a < b {
                        a = ipdom.get(a).copied().unwrap_or(n);
                    } else {
                        b = ipdom.get(b).copied().unwrap_or(n);
                    }
                }
                a
            }
            Instr::Map { len, .. } | Instr::Filter { len, .. } => {
                pc.saturating_add(1).saturating_add(len as usize).min(n)
            }
            _ => pc.saturating_add(1),
        };
        if let Some(slot) = ipdom.get_mut(pc) {
            *slot = target_ipdom;
        }
    }

    // Forward stack + locals + control-dependence taint pass.
    let mut out = ActionTaintOut::default();
    let mut locals: u64 = 0;
    let mut current: Option<Vec<bool>> = Some(Vec::new());
    let mut pending: EncodedMap<usize, Vec<bool>> = EncodedMap::new();
    let mut ctrl_until: usize = 0;
    let mut pc = 0usize;
    while pc < n {
        let arrived = pending.remove(&pc);
        let Some(mut stack) = join_taint_stacks(current.take(), arrived) else {
            pc = pc.saturating_add(1);
            continue;
        };
        let ctrl = pc < ctrl_until;
        let Some(&instr) = instrs.get(pc) else {
            return conservative_whole_action_taint(t, action);
        };
        let next = pc.saturating_add(1);
        match instr {
            Instr::Jump(target) => {
                let target = target as usize;
                let joined = join_taint_stacks(pending.remove(&target), Some(stack));
                if let Some(s) = joined {
                    pending.insert(target, s);
                }
                pc = next;
                continue;
            }
            Instr::JumpIfFalse(target) => {
                let cond = stack.pop().unwrap_or(true) || ctrl;
                if cond {
                    ctrl_until = ctrl_until.max(ipdom.get(pc).copied().unwrap_or(n));
                }
                let target = target as usize;
                let joined = join_taint_stacks(pending.remove(&target), Some(stack.clone()));
                if let Some(s) = joined {
                    pending.insert(target, s);
                }
            }
            Instr::JumpIfNone(target) => {
                let opt = stack.pop().unwrap_or(true) || ctrl;
                if opt {
                    ctrl_until = ctrl_until.max(ipdom.get(pc).copied().unwrap_or(n));
                }
                let target = target as usize;
                let joined = join_taint_stacks(pending.remove(&target), Some(stack.clone()));
                if let Some(s) = joined {
                    pending.insert(target, s);
                }
                stack.push(opt);
            }
            Instr::Return | Instr::EndRegion => {
                let _ = stack.pop();
                pc = next;
                continue;
            }
            Instr::Map { len, .. } | Instr::Filter { len, .. } => {
                let list_tainted = stack.pop().unwrap_or(true);
                let end = next.saturating_add(len as usize).min(n);
                let region_tainted = instrs
                    .get(next..end)
                    .is_none_or(|slice| slice.iter().copied().any(instr_is_taint_source));
                stack.push(list_tainted || ctrl || region_tainted);
                current = Some(stack);
                pc = end;
                continue;
            }
            Instr::Local(i) => {
                let bit = local_bit(i);
                if bit == 0 {
                    return conservative_whole_action_taint(t, action);
                }
                stack.push((locals & bit != 0) || ctrl);
            }
            Instr::SetLocal(i) => {
                let val = stack.pop().unwrap_or(true) || ctrl;
                if val {
                    let bit = local_bit(i);
                    if bit == 0 {
                        return conservative_whole_action_taint(t, action);
                    }
                    locals |= bit;
                }
            }
            Instr::StoreSlot(s) => {
                let val = stack.pop().unwrap_or(true) || ctrl;
                if val {
                    out.written_slots.push(s);
                }
            }
            Instr::Send(_) => {
                let _ = stack.pop();
            }
            Instr::SendInto { mutation, .. } => {
                let val = stack.pop().unwrap_or(true) || ctrl;
                if val {
                    out.mutated_mutations.push(mutation);
                }
            }
            Instr::ClearMutation(m) => {
                if ctrl {
                    out.mutated_mutations.push(m);
                }
            }
            Instr::Refresh(r) => {
                if ctrl {
                    out.refreshed_reads.push(r);
                    if t.read_source(r).is_none_or(|s| s.place != Place::Client) {
                        out.server_refresh = true;
                    }
                }
            }
            Instr::Exit => {
                if ctrl {
                    out.clock_exit = true;
                }
            }
            Instr::Unwrap => {
                let val = stack.pop().unwrap_or(true);
                if val || ctrl {
                    out.clock_fault = true;
                }
                stack.push(val || ctrl);
            }
            Instr::Since => {
                let _ = stack.pop();
                stack.push(true);
            }
            other if instr_is_taint_source(other) => {
                let Some((pops, pushes)) = other.stack_effect() else {
                    return conservative_whole_action_taint(t, action);
                };
                for _ in 0..pops {
                    let _ = stack.pop();
                }
                stack.resize(stack.len().saturating_add(pushes as usize), true);
            }
            other => {
                let Some((pops, pushes)) = other.stack_effect() else {
                    return conservative_whole_action_taint(t, action);
                };
                let mut any = ctrl;
                for _ in 0..pops {
                    any |= stack.pop().unwrap_or(true);
                }
                stack.resize(stack.len().saturating_add(pushes as usize), any);
            }
        }
        current = Some(stack);
        pc = next;
    }
    out
}

fn is_future_time_of_day_code(
    t: &Tables,
    code: Code,
    future_time_of_day_resources: &[bool],
) -> bool {
    let Some(res) = (match t.body(code) {
        Some([Instr::Resource(res), Instr::Return])
        | Some([Instr::Resource(res), Instr::Unwrap, Instr::Return]) => Some(*res),
        _ => None,
    }) else {
        return false;
    };
    future_time_of_day_resources.get(res.index()).copied().unwrap_or(false)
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
