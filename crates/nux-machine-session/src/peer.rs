//! Duo fold peer display — second display sharing one running [`Session`]
//! (Goal 2 Ask A3a, UNIV-8361 / UNIV-7680).
//!
//! Allows a host (such as Play's iPhone Duo `BH/nux_fold_peer.rs`) to attach,
//! update, drive, interact with, and detach a secondary display viewport
//! ([`DisplayId`] + [`PeerDisplayConfig`]) laid out at its own screen size,
//! safe area, and optional [`HingeBand`] over the **same running `Session`**.
//!
//! Architectural invariants:
//! - There is **one** `Record` (root slots, stack, tasks, calls, sends,
//!   navigation) and **one** source of truth for component-local state.
//!   Attaching or updating a peer display never duplicates startup effects,
//!   actions, calls, or sends.
//! - Each peer display maintains its own shadow [`nux_machine::View`] laid out
//!   at the peer's own [`Place`]s, updated via non-action `nux_machine::step`
//!   passes against the live `Record` + synced component-local slots, producing
//!   exact engine `Operation`s queued per native page for [`Session::peer_round`].
//! - Input delivered from a facing peer display (`peer_scene_press`,
//!   `peer_scene_swipe`, `peer_scene_field_press`, `peer_control`,
//!   `peer_scene_wheel`, `peer_scene_hover`, or reports passed to
//!   [`Session::peer_round`]) resolves targets against the peer's own `View`
//!   and steps the single shared `Session`, reflecting mutations across both
//!   the primary display and every attached peer display.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::mem;
use std::sync::Arc;

use nux_machine::{
    CommandValue, ComponentView, Effect, Event, EventKind, Instance, InstanceView, Moment, Nested, Place, Side, Step, View, Write,
    settle, step,
};
use primer_plan::{ComponentId, Plan, RegionKind, RowId, Value, property::words};
use nux_scene_driver::{
    Fields, Operation, PressReport, PressTarget, SceneTarget, Segment, Stacked, SwipeDirection, SwipeReport, SwipeTarget,
    Uncarried, surface_drop_operations, surface_field_heard, surface_opacity_operations, surface_operations,
    surface_presentation_progress_operations, surface_press_heard, surface_row_operations_with_roots,
    surface_script_event_heard, surface_sleep_operations, surface_slide_heard, surface_swipe_heard,
};

use crate::input::{
    DIRECTION_ALL, DIRECTION_HORIZONTAL, DIRECTION_VERTICAL, EVENT_HOVER, EVENT_HOVER_ENTER, EVENT_HOVER_LEAVE, EVENT_POINTER_ENTER,
    EVENT_POINTER_LEAVE, EVENT_WHEEL, HoveredTarget, SCROLL_OFFSET_X_PROPERTY_KEY, SCROLL_OFFSET_Y_PROPERTY_KEY,
    find_enclosing_scroll_constraint, locate_created_object, lookup_created_handler,
};
use crate::scrub::{TimelineQuery, TimelineTarget};
use crate::session::{Control, Presentation, Reported, Session, Status, native_page, on_stack, page_entries};

/// Identifies a display attached to a [`Session`].
///
/// [`DisplayId::PRIMARY`] names the session's primary display; peer displays
/// attached via [`Session::attach_peer_display`] receive non-zero IDs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DisplayId(pub u64);

impl DisplayId {
    /// The session's built-in primary display.
    pub const PRIMARY: Self = Self(0);
}

/// Axis along which a foldable device's hinge divides its inner display.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HingeAxis {
    /// Vertical fold separating left and right panes (e.g. Book / Unfolded portrait).
    Vertical,
    /// Horizontal fold separating top and bottom panes (e.g. Tabletop / landscape).
    Horizontal,
}

/// Optional hinge/fold band geometry on a foldable display, in display points.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HingeBand {
    pub axis: HingeAxis,
    /// Distance from the leading edge (left for `Vertical`, top for `Horizontal`)
    /// to the start of the occluded hinge band, in points.
    pub offset: f32,
    /// Thickness of the occluded hinge band, in points.
    pub thickness: f32,
    /// Fold opening angle in degrees (`0.0` = closed, `180.0` = flat unfolded).
    pub angle_degrees: f32,
}

/// Viewport layout configuration for a peer display (e.g. the Duo's other display).
#[derive(Clone, Debug, PartialEq)]
pub struct PeerDisplayConfig {
    /// Default screen [`Place`] (width, height, safe-area insets, on_top) for
    /// pages laid out on this display.
    pub place: Place,
    /// Optional hinge band when this display is the foldable inner display.
    pub hinge: Option<HingeBand>,
}

impl PeerDisplayConfig {
    pub fn new(place: Place) -> Self {
        Self { place, hinge: None }
    }

    pub fn with_hinge(mut self, hinge: HingeBand) -> Self {
        self.hinge = Some(hinge);
        self
    }
}

/// Why a peer display operation could not proceed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PeerError {
    /// The supplied [`DisplayId`] is not an attached peer display.
    UnknownDisplay,
    /// The supplied [`Presentation`] is not currently shown on the session's stack.
    UnknownInstance,
    /// The session has ended or faulted and cannot project onto a peer display.
    SessionEnded,
    /// Projecting the live session onto the peer display failed to lower operations.
    SyncFailed,
}

impl fmt::Display for PeerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownDisplay => f.write_str("unknown peer display"),
            Self::UnknownInstance => f.write_str("presentation is not currently shown"),
            Self::SessionEnded => f.write_str("session has ended or faulted"),
            Self::SyncFailed => f.write_str("failed to synchronize peer display view"),
        }
    }
}

impl std::error::Error for PeerError {}

/// Internal per-peer-display state owned by [`Session`].
pub(crate) struct PeerDisplay {
    pub(crate) config: PeerDisplayConfig,
    /// Optional per-instance [`Place`] overrides (e.g. sheet frames/safe areas).
    pub(crate) places: BTreeMap<u64, Place>,
    /// Shadow `View` mirroring the single shared `Session` at this display's `Place`s.
    pub(crate) view: View,
    /// Queued engine operations per presented instance (or page bottom for teardowns).
    pub(crate) held: BTreeMap<u64, Vec<Operation>>,
    /// Per-instance object IDs targeted by pending asset writes in `held`,
    /// keyed by owning component so `Session::scene_screen_assets` retains
    /// pending peer-display media until this peer drains them or detaches.
    pub(crate) held_component_ids:
        BTreeMap<u64, BTreeMap<ComponentId, std::collections::HashSet<u64>>>,
    /// Video object IDs created on each live peer instance so pending video
    /// writes on prop `206` classify accurately even after the create op drained.
    pub(crate) created_video_ids: BTreeMap<u64, BTreeSet<u64>>,
    /// Image object IDs (`kind == 100`) created on each live peer instance so
    /// pending image writes on prop `206` do not classify as video writes after
    /// the create op drained.
    pub(crate) created_image_ids: BTreeMap<u64, BTreeSet<u64>>,
    /// Live peer instances whose topology dropped/hid/removed/reset objects
    /// since their last `created_video_ids` / `created_image_ids` prune.
    pub(crate) video_prune_pending: BTreeSet<u64>,
    /// Empty-surface causal ordering counters per instance.
    pub(crate) surface_seq: u64,
    pub(crate) surface_held_seq: BTreeMap<u64, Vec<u64>>,
    /// Monotonic high-water command ID per native page bottom on this peer display.
    pub(crate) surface_next_ids: BTreeMap<u64, u64>,
    /// Last known native page bottom and root component per instance on this peer
    /// (used to emit clean teardown drops when a row is popped or adopted).
    pub(crate) last_page_bottom: BTreeMap<u64, u64>,
    pub(crate) last_component: BTreeMap<u64, ComponentId>,
    /// Text-field tracking, hover target, and scroll offsets scoped to this display.
    pub(crate) fields: Fields,
    pub(crate) hovered: BTreeMap<u64, HoveredTarget>,
    pub(crate) scroll_offsets: BTreeMap<(u64, u64), (f32, f32)>,
    /// Active paused live motions per instance when primary holds a keyframes scrub.
    pub(crate) paused_scrub_motions: BTreeMap<u64, Vec<(Vec<Step>, u64)>>,
    /// Active resumed scrub motions per instance on this peer display (`UNIV-8393`).
    pub(crate) resume_motions: BTreeMap<u64, Vec<(Vec<Step>, u64)>>,
    /// Reusable scrub-resume motion definitions cached per native page bottom (`UNIV-8393`).
    pub(crate) scrub_defs: BTreeMap<u64, BTreeMap<crate::scrub::ScrubDefKey, u64>>,
}

impl PeerDisplay {
    pub(crate) fn new(config: PeerDisplayConfig, shared_surface: bool, env: nux_machine::Environment) -> Self {
        let mut view = View::default();
        view.environment = env;
        view.shared_surface = shared_surface;
        Self {
            config,
            places: BTreeMap::new(),
            view,
            held: BTreeMap::new(),
            held_component_ids: BTreeMap::new(),
            created_video_ids: BTreeMap::new(),
            created_image_ids: BTreeMap::new(),
            video_prune_pending: BTreeSet::new(),
            surface_seq: 0,
            surface_held_seq: BTreeMap::new(),
            surface_next_ids: BTreeMap::new(),
            last_page_bottom: BTreeMap::new(),
            last_component: BTreeMap::new(),
            fields: Fields::new(),
            hovered: BTreeMap::new(),
            scroll_offsets: BTreeMap::new(),
            paused_scrub_motions: BTreeMap::new(),
            resume_motions: BTreeMap::new(),
            scrub_defs: BTreeMap::new(),
        }
    }

    /// Clear all per-Journey runtime state while keeping the peer attached with
    /// its configured viewport (`config`).
    pub(crate) fn clear_journey(&mut self, shared_surface: bool, env: nux_machine::Environment) {
        self.places.clear();
        self.view = View::default();
        self.view.environment = env;
        self.view.shared_surface = shared_surface;
        self.held.clear();
        self.held_component_ids.clear();
        self.created_video_ids.clear();
        self.created_image_ids.clear();
        self.video_prune_pending.clear();
        self.surface_seq = 0;
        self.surface_held_seq.clear();
        self.surface_next_ids.clear();
        self.last_page_bottom.clear();
        self.last_component.clear();
        self.fields = Fields::new();
        self.hovered.clear();
        self.scroll_offsets.clear();
        self.paused_scrub_motions.clear();
        self.resume_motions.clear();
        self.scrub_defs.clear();
    }

    pub(crate) fn effective_place(&self, instance: u64, bottom: u64, on_top: bool) -> Place {
        let base = self
            .places
            .get(&instance)
            .or_else(|| self.places.get(&bottom))
            .copied()
            .unwrap_or(self.config.place);
        Place { on_top, ..base }
    }

    fn push_ops(&mut self, inst_id: u64, ops: Vec<Operation>, is_empty_surface: bool) {
        if ops.is_empty() {
            return;
        }
        let count = ops.len();
        self.held.entry(inst_id).or_default().extend(ops);
        if is_empty_surface {
            let seqs = self.surface_held_seq.entry(inst_id).or_default();
            for _ in 0..count {
                self.surface_seq = self.surface_seq.saturating_add(1);
                seqs.push(self.surface_seq);
            }
        }
    }

    fn alloc_surface_ids(&mut self, bottom: u64, count: u64, page_live: &[Instance]) -> Option<u64> {
        let mut base = self.surface_next_ids.get(&bottom).copied().unwrap_or(1).max(1);
        for row in page_live {
            if let Some(iv) = self.view.of(*row) {
                base = base.max(iv.next_id);
            }
        }
        let next = base.checked_add(count)?;
        self.surface_next_ids.insert(bottom, next);
        for iv in &mut self.view.instances {
            if page_live.contains(&iv.instance) {
                iv.next_id = iv.next_id.max(next);
            }
        }
        Some(base)
    }
}

fn nested_step_path(nested: &[Nested], idx: usize) -> Vec<Step> {
    let mut rev = Vec::new();
    let mut cur = Some(idx);
    for _ in 0..=32 {
        let Some(i) = cur else { break };
        let Some(node) = nested.get(i) else { break };
        rev.push(node.step.clone());
        cur = node.parent.and_then(|p| usize::try_from(p).ok());
    }
    rev.reverse();
    rev
}

fn seed_fresh_component_view(
    plan: &Plan,
    comp: ComponentId,
    primary_state: &ComponentView,
) -> Option<ComponentView> {
    let t = plan.tables();
    let bindings_len = t.bindings_of(comp)?.len();
    let inputs_len = t.inputs_of(comp)?.len();
    let regions = t.regions_of(comp)?;
    let follows_len = t.follows_of(comp).len();
    let motions_len = t.motions_of(comp).len();
    Some(ComponentView {
        slots: primary_state.slots.clone(),
        props: primary_state.props.clone(),
        item: primary_state.item.clone(),
        written: vec![None; bindings_len],
        inputs: vec![None; inputs_len],
        showing: regions
            .iter()
            .map(|r| (r.kind == RegionKind::For).then_some(0))
            .collect(),
        made: vec![None; regions.len()],
        made_with: None,
        exit_defs: Vec::new(),
        follow_defs: Vec::new(),
        shared_defs: Vec::new(),
        follow_motions: vec![None; follows_len],
        motion_defs: Vec::new(),
        live_motions: vec![None; motions_len],
        carry_easing: None,
        carry_defs: None,
        fresh: true,
    })
}

fn sync_nested_slots_from_primary(peer_iv: &mut InstanceView, primary_iv: &InstanceView) -> bool {
    if peer_iv.nested.is_empty() || primary_iv.nested.is_empty() {
        return false;
    }
    let primary_paths: Vec<(Vec<Step>, &[primer_plan::Value])> = primary_iv
        .nested
        .iter()
        .enumerate()
        .map(|(i, n)| (nested_step_path(&primary_iv.nested, i), n.state.slots.as_slice()))
        .collect();
    let mut changed = false;
    for idx in 0..peer_iv.nested.len() {
        let path = nested_step_path(&peer_iv.nested, idx);
        if let Some((_, p_slots)) = primary_paths.iter().find(|(p, _)| *p == path)
            && let Some(node) = peer_iv.nested.get_mut(idx)
            && node.state.slots.len() == p_slots.len()
        {
            if node.state.slots.as_slice() != *p_slots {
                node.state.slots = (*p_slots).to_vec();
                changed = true;
            }
            node.state.fresh = true;
        }
    }
    changed
}

/// Synchronize one [`PeerDisplay`] against the session's live `Record` and
/// primary `View`, queueing minimal engine `Operation`s onto `peer.held`.
fn sync_one_peer(session: &Session, peer: &mut PeerDisplay) -> Result<(), PeerError> {
    let Some(record) = session.device.alive.copy.as_ref().filter(|r| r.ended().is_none()).cloned() else {
        return Ok(());
    };
    let stack = on_stack(Some(&record));
    let plan = &session.plan;
    let t = plan.tables();
    let is_empty_surface = session.is_empty_surface();
    let primary_view = &session.device.alive.view;
    let live_ids: BTreeSet<u64> = stack.iter().map(|s| s.instance.0).collect();

    // 1. Emit teardowns for any rows that were popped since the peer's last sync.
    let mut popped_drops: Vec<(u64, Vec<Operation>)> = Vec::new();
    for old_iv in &peer.view.instances {
        let old_id = old_iv.instance.0;
        let old_bottom = peer.last_page_bottom.get(&old_id).copied().unwrap_or(old_id);
        let next_entry = peer.surface_next_ids.entry(old_bottom).or_insert(1);
        *next_entry = (*next_entry).max(old_iv.next_id);

        if live_ids.contains(&old_id) {
            continue;
        }
        // Only emit an in-scene drop when the owning page bottom is STILL alive.
        if old_bottom != old_id && live_ids.contains(&old_bottom) {
            if let Some(&old_comp) = peer.last_component.get(&old_id)
                && let Ok(ops) = surface_drop_operations(plan, old_comp, old_iv)
                && !ops.is_empty()
            {
                popped_drops.push((old_bottom, ops));
            }
        }
    }
    for (bottom, ops) in popped_drops {
        peer.push_ops(bottom, ops, is_empty_surface);
    }

    // Retain per-instance / per-page maps for still-live entries.
    peer.held.retain(|id, _| live_ids.contains(id));
    peer.held_component_ids.retain(|id, _| live_ids.contains(id));
    peer.created_video_ids.retain(|id, _| live_ids.contains(id));
    peer.created_image_ids.retain(|id, _| live_ids.contains(id));
    peer.video_prune_pending.retain(|id| live_ids.contains(id));
    peer.surface_held_seq.retain(|id, _| live_ids.contains(id));
    peer.places.retain(|id, _| live_ids.contains(id));
    peer.hovered
        .retain(|page, h| live_ids.contains(page) && live_ids.contains(&h.instance));
    peer.scroll_offsets.retain(|(page, _), _| live_ids.contains(page));
    peer.paused_scrub_motions.retain(|id, _| live_ids.contains(id));
    peer.resume_motions.retain(|id, _| live_ids.contains(id));
    peer.scrub_defs.retain(|page, _| live_ids.contains(page));
    peer.surface_next_ids.retain(|page, _| live_ids.contains(page));
    peer.fields.retain(|inst| live_ids.contains(&inst.0));

    if stack.is_empty() {
        peer.view = settle(plan, &record, mem::take(&mut peer.view));
        peer.last_page_bottom.clear();
        peer.last_component.clear();
        return Ok(());
    }

    // 2. Settle `peer.view` onto the live `record.stack()`.
    let mut view = mem::take(&mut peer.view);
    view.shared_surface = is_empty_surface;
    view = settle(plan, &record, view);
    view.shared_surface = is_empty_surface;

    // 3. Seed/sync each `InstanceView`'s `Place`, monotonic `next_id`, and live
    //    component-local `slots` from `primary_view`.
    for peer_iv in &mut view.instances {
        let inst = peer_iv.instance;
        let bottom = native_page(t, &stack, inst).map_or(inst.0, |b| b.0);
        let floor_id = peer.surface_next_ids.get(&bottom).copied().unwrap_or(1).max(1);
        peer_iv.next_id = peer_iv.next_id.max(floor_id);

        let primary_iv = primary_view.of(inst);
        let on_top = primary_iv.map_or(true, |piv| piv.place.on_top);
        let wanted_place = peer.effective_place(inst.0, bottom, on_top);
        peer_iv.place = wanted_place;

        let comp = stack
            .iter()
            .find(|s| s.instance == inst)
            .and_then(|s| s.component(t));

        match (peer_iv.state.as_mut(), primary_iv.and_then(|piv| piv.state.as_ref())) {
            (None, Some(primary_st)) => {
                if let Some(c) = comp
                    && let Some(seeded) = seed_fresh_component_view(plan, c, primary_st)
                {
                    peer_iv.state = Some(seeded);
                }
            }
            (Some(peer_st), Some(primary_st)) => {
                if peer_st.slots.len() == primary_st.slots.len() {
                    peer_st.slots = primary_st.slots.clone();
                }
                peer_st.fresh = true;
                if let Some(piv) = primary_iv {
                    let _ = sync_nested_slots_from_primary(peer_iv, piv);
                }
            }
            (Some(peer_st), None) => {
                peer_st.fresh = true;
            }
            (None, None) => {}
        }
    }

    // 4. Run non-action shadow `step` (EventKind::Environment) against `record.clone()`.
    let run_shadow_pass = |view_in: View| -> nux_machine::StepResult {
        let sync_now = session.now.max(record.now().unwrap_or(session.now));
        let event = Event {
            now: sync_now,
            side: Side::Client,
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Environment {
                environment: primary_view.environment.clone(),
            },
        };
        step(plan, record.clone(), view_in, event)
    };

    let apply_scene_effects = |peer: &mut PeerDisplay, view_after: &View, effects: &[Effect]| -> Result<(), PeerError> {
        for effect in effects {
            let Effect::Scene { instance, writes } = effect else { continue };
            if writes.is_empty() {
                continue;
            }
            if let Some(comp) = stack
                .iter()
                .find(|one| one.instance == *instance)
                .and_then(|one| one.component(t))
            {
                peer.fields.surface_written(plan, view_after, comp, *instance, writes);
            }
            let overlay_z = crate::session::overlay_row_z(t, &stack, *instance);
            let empty_remaps = BTreeMap::new();
            let (existing_boxes, existing_styles) = if overlay_z.is_some() {
                crate::session::overlay_root_ids_in_engine_space(plan, &stack, view_after, &empty_remaps, *instance)
            } else {
                (Vec::new(), Vec::new())
            };
            let mut had_teardown = false;
            for write in writes {
                match write {
                    Write::Create { id, kind, .. } if *kind == 60001 => {
                        peer.created_video_ids
                            .entry(instance.0)
                            .or_default()
                            .insert(*id);
                        if let Some(images) = peer.created_image_ids.get_mut(&instance.0) {
                            images.remove(id);
                        }
                    }
                    Write::Create { id, kind, .. } if *kind == 100 => {
                        peer.created_image_ids
                            .entry(instance.0)
                            .or_default()
                            .insert(*id);
                        if let Some(videos) = peer.created_video_ids.get_mut(&instance.0) {
                            videos.remove(id);
                        }
                    }
                    Write::Create { id, .. } => {
                        if let Some(videos) = peer.created_video_ids.get_mut(&instance.0) {
                            videos.remove(id);
                        }
                        if let Some(images) = peer.created_image_ids.get_mut(&instance.0) {
                            images.remove(id);
                        }
                    }
                    Write::Drop { .. }
                    | Write::Remove { .. }
                    | Write::Hide { .. }
                    | Write::Reset { .. } => {
                        had_teardown = true;
                    }
                    _ => {}
                }
            }
            if had_teardown
                && (peer.created_video_ids.contains_key(&instance.0)
                    || peer.created_image_ids.contains_key(&instance.0))
            {
                peer.video_prune_pending.insert(instance.0);
            }
            crate::session::record_held_component_ids_for_view(
                plan,
                view_after,
                *instance,
                writes,
                None,
                &mut peer.held_component_ids,
            );
            let ops = surface_row_operations_with_roots(writes, overlay_z, &existing_boxes, &existing_styles)
                .map_err(|_| PeerError::SyncFailed)?;
            peer.push_ops(instance.0, ops, true);
        }
        Ok(())
    };

    let mut result = run_shadow_pass(view);
    apply_scene_effects(peer, &result.view, &result.effects)?;

    // 5. Catch-up pass: if Pass 1 newly mounted nested `use`/`for` components
    //    whose component-local `slots` were already mutated on primary, copy
    //    their slots and re-evaluate once so the peer's very first frame matches.
    let mut need_nested_catchup = false;
    for peer_iv in &mut result.view.instances {
        if let Some(piv) = primary_view.of(peer_iv.instance)
            && sync_nested_slots_from_primary(peer_iv, piv)
        {
            if let Some(st) = peer_iv.state.as_mut() {
                st.fresh = true;
            }
            need_nested_catchup = true;
        }
    }
    if need_nested_catchup {
        let second = run_shadow_pass(result.view);
        apply_scene_effects(peer, &second.view, &second.effects)?;
        result = second;
    }

    // 6. Commit peer view and update bookkeeping.
    peer.last_page_bottom.clear();
    peer.last_component.clear();
    for peer_iv in &result.view.instances {
        let inst = peer_iv.instance;
        let bottom = native_page(t, &stack, inst).map_or(inst.0, |b| b.0);
        peer.last_page_bottom.insert(inst.0, bottom);
        if let Some(comp) = stack.iter().find(|s| s.instance == inst).and_then(|s| s.component(t)) {
            peer.last_component.insert(inst.0, comp);
        }
        let next_entry = peer.surface_next_ids.entry(bottom).or_insert(1);
        *next_entry = (*next_entry).max(peer_iv.next_id);
    }
    peer.view = result.view;
    // Retire video IDs for dropped objects on any instance whose peer ops have
    // already drained so `created_video_ids` stays bounded to live objects.
    let to_prune: Vec<Instance> = peer
        .video_prune_pending
        .iter()
        .copied()
        .filter(|id| peer.held.get(id).is_none_or(Vec::is_empty))
        .map(Instance)
        .collect();
    for inst in to_prune {
        peer.video_prune_pending.remove(&inst.0);
        prune_peer_video_ids(plan, peer, inst);
    }
    Ok(())
}

/// Appends all live made-object ID ranges `[start, end)` reachable from `iv`
/// under `root_comp` into `live_ranges`.
pub(crate) fn push_live_view_ranges(
    plan: &Plan,
    root_comp: ComponentId,
    iv: &InstanceView,
    live_ranges: &mut Vec<(u64, u64)>,
) {
    let t = plan.tables();
    let mut push_state_ranges = |comp: ComponentId, state: &ComponentView| {
        if let Some(first) = state.made_with {
            let count = plan.instance_size(comp);
            if count > 0 {
                live_ranges.push((first, first.saturating_add(count)));
            }
        }
        if let Some(regions) = t.regions_of(comp) {
            for (r_idx, &made_first) in state.made.iter().enumerate() {
                if let Some(first) = made_first
                    && let Some(Some(arm_offset)) = state.showing.get(r_idx)
                    && let Some(region) = regions.get(r_idx)
                    && let Some(arm_id) = region.arms.nth(*arm_offset)
                {
                    let count = plan.content_size(arm_id);
                    if count > 0 {
                        live_ranges.push((first, first.saturating_add(count)));
                    }
                }
            }
        }
    };
    if let Some(root_state) = iv.state.as_ref() {
        push_state_ranges(root_comp, root_state);
    }
    let mut slot_stack: Vec<Option<(ComponentId, Option<u32>)>> =
        Vec::with_capacity(iv.nested.len());
    for nested in &iv.nested {
        let parent_slot = nested
            .parent
            .and_then(|p| slot_stack.get(p as usize).copied().flatten());
        let Some(region) = t.regions.get(nested.step.region.index()) else {
            slot_stack.push(None);
            continue;
        };
        let (comp_opt, next_slot) = if region.kind == primer_plan::RegionKind::Children {
            if let Some((slot_comp, caller)) = parent_slot {
                let restored = caller.and_then(|c| slot_stack.get(c as usize).copied().flatten());
                (Some(slot_comp), restored)
            } else {
                (None, None)
            }
        } else {
            let arm_pos = match nested.step.key {
                nux_machine::Key::Arm(a) => a,
                nux_machine::Key::Row(_) => 0,
            };
            let arm_opt = region
                .arms
                .nth(arm_pos)
                .and_then(|id| t.arms.get(id.index()));
            let comp = arm_opt.and_then(|arm| match arm.shows {
                primer_plan::Shows::Component { component, .. } => Some(component),
                primer_plan::Shows::Object(_) => None,
            });
            let next_slot = arm_opt
                .and_then(|arm| arm.slot)
                .map(|s| (s.component, nested.parent));
            (comp, next_slot)
        };
        if let Some(comp) = comp_opt {
            push_state_ranges(comp, &nested.state);
        }
        slot_stack.push(next_slot);
    }
}

/// Sorts and merges overlapping or adjacent `[start, end)` ID ranges.
pub(crate) fn merge_live_ranges(live_ranges: &mut [(u64, u64)]) -> Vec<(u64, u64)> {
    live_ranges.sort_unstable_by_key(|&(s, e)| (s, e));
    let mut merged: Vec<(u64, u64)> = Vec::with_capacity(live_ranges.len());
    for &(s, e) in live_ranges.iter() {
        if let Some(last) = merged.last_mut()
            && s <= last.1
        {
            last.1 = last.1.max(e);
        } else {
            merged.push((s, e));
        }
    }
    merged
}

/// Prunes `peer.created_video_ids` and `peer.created_image_ids` for `inst` down
/// to IDs still within live made object ranges in `peer.view`, retiring dropped
/// objects and subtrees while preserving IDs carried to sibling rows on the
/// same shared native page.
fn prune_peer_video_ids(plan: &Plan, peer: &mut PeerDisplay, inst: Instance) {
    let has_videos = peer.created_video_ids.get(&inst.0).is_some_and(|s| !s.is_empty());
    let has_images = peer.created_image_ids.get(&inst.0).is_some_and(|s| !s.is_empty());
    if !has_videos {
        peer.created_video_ids.remove(&inst.0);
    }
    if !has_images {
        peer.created_image_ids.remove(&inst.0);
    }
    if !has_videos && !has_images {
        return;
    }
    let Some(iv) = peer.view.of(inst) else {
        peer.created_video_ids.remove(&inst.0);
        peer.created_image_ids.remove(&inst.0);
        return;
    };
    let Some(&root_comp) = peer.last_component.get(&inst.0) else {
        peer.created_video_ids.remove(&inst.0);
        peer.created_image_ids.remove(&inst.0);
        return;
    };
    let mut raw_ranges: Vec<(u64, u64)> = Vec::new();
    if peer.view.shared_surface
        && let Some(&bottom) = peer.last_page_bottom.get(&inst.0)
    {
        for other_iv in &peer.view.instances {
            if peer.last_page_bottom.get(&other_iv.instance.0) == Some(&bottom)
                && let Some(&comp) = peer.last_component.get(&other_iv.instance.0)
            {
                push_live_view_ranges(plan, comp, other_iv, &mut raw_ranges);
            }
        }
    } else {
        push_live_view_ranges(plan, root_comp, iv, &mut raw_ranges);
    }
    let merged = merge_live_ranges(&mut raw_ranges);
    let retain_live = |map: &mut BTreeMap<u64, BTreeSet<u64>>| {
        if let Some(ids) = map.get_mut(&inst.0) {
            let mut cursor = 0usize;
            ids.retain(|&id| {
                while merged.get(cursor).is_some_and(|&(_, e)| e <= id) {
                    cursor = cursor.saturating_add(1);
                }
                merged.get(cursor).is_some_and(|&(s, _)| id >= s)
            });
            if ids.is_empty() {
                map.remove(&inst.0);
            }
        }
    };
    retain_live(&mut peer.created_video_ids);
    retain_live(&mut peer.created_image_ids);
}

/// Attach a new peer display to `session` and immediately project any live pages.
pub(crate) fn attach_peer_display(session: &mut Session, config: PeerDisplayConfig) -> Result<DisplayId, PeerError> {
    if session.ended.is_some() {
        return Err(PeerError::SessionEnded);
    }
    let id = DisplayId(session.next_peer_display_id);
    session.next_peer_display_id = session.next_peer_display_id.saturating_add(1);
    let mut peer = PeerDisplay::new(config, session.is_empty_surface(), session.device.alive.view.environment.clone());
    sync_one_peer(session, &mut peer)?;
    session.peers.insert(id, peer);
    Ok(id)
}

/// Update `display`'s viewport configuration and re-project all live pages on it.
pub(crate) fn update_peer_display(
    session: &mut Session,
    display: DisplayId,
    config: PeerDisplayConfig,
) -> Result<(), PeerError> {
    if session.ended.is_some() {
        return Err(PeerError::SessionEnded);
    }
    let Some(mut peer) = session.peers.remove(&display) else {
        return Err(PeerError::UnknownDisplay);
    };
    peer.config = config;
    let res = sync_one_peer(session, &mut peer);
    session.peers.insert(display, peer);
    res
}

/// Override the [`Place`] for one presented page/sheet on `display` and re-project it.
pub(crate) fn set_peer_page_place(
    session: &mut Session,
    display: DisplayId,
    presentation: Presentation,
    place: Place,
) -> Result<(), PeerError> {
    if session.ended.is_some() {
        return Err(PeerError::SessionEnded);
    }
    if !session.current(presentation) {
        return Err(PeerError::UnknownInstance);
    }
    let Some(mut peer) = session.peers.remove(&display) else {
        return Err(PeerError::UnknownDisplay);
    };
    peer.places.insert(presentation.instance, place);
    let res = sync_one_peer(session, &mut peer);
    session.peers.insert(display, peer);
    res
}

/// Clear a per-page [`Place`] override on `display` and re-project with `config.place`.
pub(crate) fn clear_peer_page_place(
    session: &mut Session,
    display: DisplayId,
    presentation: Presentation,
) -> Result<(), PeerError> {
    if session.ended.is_some() {
        return Err(PeerError::SessionEnded);
    }
    if !session.current(presentation) {
        return Err(PeerError::UnknownInstance);
    }
    let Some(mut peer) = session.peers.remove(&display) else {
        return Err(PeerError::UnknownDisplay);
    };
    peer.places.remove(&presentation.instance);
    let res = sync_one_peer(session, &mut peer);
    session.peers.insert(display, peer);
    res
}

/// Synchronize every attached peer display after a primary session step.
pub(crate) fn sync_all_peers(session: &mut Session) {
    if session.peers.is_empty() {
        return;
    }
    let ids: Vec<DisplayId> = session.peers.keys().copied().collect();
    for id in ids {
        if let Some(mut peer) = session.peers.remove(&id) {
            let _ = sync_one_peer(session, &mut peer);
            session.peers.insert(id, peer);
        }
    }
}

/// Rebuild all attached peer displays after [`Session::adopt`] commits a new plan.
pub(crate) fn rebuild_all_peers_after_adopt(
    session: &mut Session,
    old_plan: &Plan,
    old_to_new_comp: &BTreeMap<ComponentId, ComponentId>,
) {
    if session.peers.is_empty() {
        return;
    }
    let old_t = old_plan.tables();
    let asset_ord_map =
        crate::session::build_adopt_asset_ordinal_map(old_t, session.plan.tables());
    let is_empty_surface = session.is_empty_surface();
    let new_stack = on_stack(session.device.alive.copy.as_ref());
    let live_ids: BTreeSet<u64> = new_stack.iter().map(|s| s.instance.0).collect();
    let env = session.device.alive.view.environment.clone();

    let ids: Vec<DisplayId> = session.peers.keys().copied().collect();
    for id in ids {
        let Some(mut peer) = session.peers.remove(&id) else { continue };
        // Drop old peer trees on pages that remain live, preserving strictly
        // monotonic `surface_next_ids` for the rebuilt new-plan trees.
        if is_empty_surface {
            let mut drops_by_bottom: Vec<(u64, Vec<Operation>)> = Vec::new();
            for old_iv in &peer.view.instances {
                let old_id = old_iv.instance.0;
                let old_bottom = peer.last_page_bottom.get(&old_id).copied().unwrap_or(old_id);
                let next_entry = peer.surface_next_ids.entry(old_bottom).or_insert(1);
                *next_entry = (*next_entry).max(old_iv.next_id);
                if live_ids.contains(&old_bottom)
                    && let Some(&old_comp) = peer.last_component.get(&old_id)
                    && let Ok(ops) = surface_drop_operations(old_plan, old_comp, old_iv)
                    && !ops.is_empty()
                {
                    drops_by_bottom.push((old_bottom, ops));
                }
            }
            for (bottom, ops) in drops_by_bottom {
                peer.push_ops(bottom, ops, true);
            }
        }
        for (&inst_id, ops) in &mut peer.held {
            crate::session::remap_held_ops_for_adopt(
                old_t,
                ops,
                peer.created_video_ids.get(&inst_id),
                peer.created_image_ids.get(&inst_id),
                &asset_ord_map,
                old_to_new_comp,
            );
        }
        peer.view = View::default();
        peer.view.environment = env.clone();
        peer.view.shared_surface = is_empty_surface;
        peer.fields = Fields::new();
        peer.hovered.clear();
        peer.scroll_offsets.clear();
        peer.paused_scrub_motions.clear();
        peer.resume_motions.clear();
        peer.scrub_defs.clear();
        peer.video_prune_pending
            .extend(peer.created_video_ids.keys().copied());
        peer.video_prune_pending
            .extend(peer.created_image_ids.keys().copied());

        let _ = sync_one_peer(session, &mut peer);
        session.peers.insert(id, peer);
    }
}

/// Mirror a [`Session::seek_keyframes`] call onto every attached peer display.
pub(crate) fn mirror_seek_keyframes_to_peers(
    session: &mut Session,
    presentation: Presentation,
    query: &TimelineQuery<'_>,
    time_secs: f32,
    paused: bool,
) {
    if session.peers.is_empty() || !session.is_empty_surface() {
        return;
    }
    let inst = Instance(presentation.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());
    let Some(root_comp) = stack
        .iter()
        .find(|one| one.instance == inst)
        .and_then(|one| one.component(session.plan.tables()))
    else {
        return;
    };
    let bottom = session.page_bottom_for(presentation.instance);

    // If the caller queried by a primary `EngineObject(id)`, map it to its plan
    // `ElementId` so the same authored element is scrubbed on every peer display.
    let mut peer_query = query.clone();
    if let TimelineTarget::EngineObject(primary_eid) = query.target {
        let primary_mid = session.to_machine_id(presentation.instance, primary_eid);
        if let Some(piv) = session.device.alive.view.of(inst)
            && let Some(located) = locate_created_object(&session.plan, root_comp, piv, primary_mid)
        {
            peer_query.target = TimelineTarget::Element(located.element);
        }
    }

    // Evaluate each matching timeline on each peer display's `View`.
    let primary_timelines = match crate::scrub::timelines_for(session, presentation, &peer_query) {
        Ok(list) => list,
        Err(_) => return,
    };
    if primary_timelines.is_empty() {
        return;
    }

    let ids: Vec<DisplayId> = session.peers.keys().copied().collect();
    let page_live = page_entries(session.plan.tables(), &stack, Instance(bottom));
    for id in ids {
        let Some(mut peer) = session.peers.remove(&id) else { continue };
        if let Some(peer_iv) = peer.view.of(inst).cloned() {
            let mut peer_writes: Vec<Write> = Vec::new();
            // End any previous resumed scrub motions on this peer display before re-seeking.
            if let Some(prev_resumed) = peer.resume_motions.remove(&presentation.instance) {
                for (ep, mid) in prev_resumed {
                    peer_writes.push(Write::End { at: ep, motion: mid });
                }
            }
            let already_paused: BTreeSet<u64> = peer
                .paused_scrub_motions
                .get(&presentation.instance)
                .map(|v| v.iter().map(|(_, m)| *m).collect())
                .unwrap_or_default();
            let mut newly_paused: Vec<(Vec<Step>, u64)> = Vec::new();

            // End live peer motions for matched components/motions.
            let t = session.plan.tables();
            for tl in &primary_timelines {
                if let crate::scrub::TimelineSource::Motion { motion, .. } = tl.source {
                    let comp = tl.component;
                    let first_motion = t.motions.partition_point(|r| r.component < comp);
                    let Some(offset) = usize::try_from(motion.0).ok().and_then(|m| m.checked_sub(first_motion)) else {
                        continue;
                    };
                    let state = match tl.nested_index {
                        None => peer_iv.state.as_ref(),
                        Some(ni) => usize::try_from(ni)
                            .ok()
                            .and_then(|i| peer_iv.nested.get(i))
                            .map(|n| &n.state),
                    };
                    if let Some(lm) = state.and_then(|s| s.live_motions.get(offset)).and_then(|m| m.as_ref())
                        && !already_paused.contains(&lm.motion)
                    {
                        let ep = crate::adopt::engine_path_in(&session.plan, &peer_iv.nested, tl.nested_index);
                        peer_writes.push(Write::End {
                            at: ep.clone(),
                            motion: lm.motion,
                        });
                        newly_paused.push((ep, lm.motion));
                    }
                }
            }

            // Re-evaluate `SetId` values and, when `!paused`, emit resume `Create`/`Play`
            // writes using the same helper as primary (`UNIV-8393`).
            let page_cache = peer.scrub_defs.get(&bottom).cloned();
            let mut new_resumed: Vec<(Vec<Step>, u64)> = Vec::new();
            let mut new_cached_defs: Vec<(crate::scrub::ScrubDefKey, u64)> = Vec::new();
            if let Ok((eval_writes, resumed, cached_defs)) = crate::scrub::evaluate_and_resume_peer_scrub(
                &session.plan,
                root_comp,
                &peer_iv,
                &peer_query,
                time_secs,
                paused,
                page_cache.as_ref(),
                |count| peer.alloc_surface_ids(bottom, count, &page_live),
            ) {
                peer_writes.extend(eval_writes);
                new_resumed = resumed;
                new_cached_defs = cached_defs;
            }

            if !peer_writes.is_empty()
                && let Ok(ops) = surface_operations(&peer_writes)
            {
                peer.push_ops(presentation.instance, ops, true);
                if !newly_paused.is_empty() {
                    peer.paused_scrub_motions
                        .entry(presentation.instance)
                        .or_default()
                        .extend(newly_paused);
                }
                if !new_resumed.is_empty() {
                    peer.resume_motions.insert(presentation.instance, new_resumed);
                }
                if !new_cached_defs.is_empty() {
                    let cache = peer.scrub_defs.entry(bottom).or_default();
                    for (k, def_id) in new_cached_defs {
                        cache.insert(k, def_id);
                    }
                }
            }
        }
        session.peers.insert(id, peer);
    }
}

/// Mirror [`Session::release_keyframes_hold`] onto every attached peer display.
pub(crate) fn mirror_release_keyframes_to_peers(session: &mut Session, presentation: Presentation) {
    if session.peers.is_empty() || !session.is_empty_surface() {
        return;
    }
    let inst = Instance(presentation.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());
    let bottom = session.page_bottom_for(presentation.instance);
    let page_live = page_entries(session.plan.tables(), &stack, Instance(bottom));
    let Some(root_comp) = stack
        .iter()
        .find(|one| one.instance == inst)
        .and_then(|one| one.component(session.plan.tables()))
    else {
        return;
    };

    let ids: Vec<DisplayId> = session.peers.keys().copied().collect();
    for id in ids {
        let Some(mut peer) = session.peers.remove(&id) else { continue };
        let resumed_list = peer.resume_motions.remove(&presentation.instance).unwrap_or_default();
        let paused_list = peer.paused_scrub_motions.remove(&presentation.instance).unwrap_or_default();
        if !resumed_list.is_empty() || !paused_list.is_empty() {
            let paused_ids: BTreeSet<u64> = paused_list.iter().map(|(_, m)| *m).collect();
            let mut restart_writes = Vec::new();
            for (ep, mid) in resumed_list {
                restart_writes.push(Write::End { at: ep, motion: mid });
            }
            let t = session.plan.tables();
            // Restart any live motion on `peer.view` whose ID was paused.
            if !paused_ids.is_empty()
                && let Some(peer_iv) = peer.view.of(inst).cloned()
            {
                let nodes: Vec<(Option<u32>, ComponentId)> = core::iter::once((None, root_comp))
                    .chain(peer_iv.nested.iter().enumerate().filter_map(|(i, _)| {
                        let c = crate::adopt::nested_component_in(&session.plan, &peer_iv.nested, i)?;
                        u32::try_from(i).ok().map(|u| (Some(u), c))
                    }))
                    .collect();
                for (nested_idx, comp) in nodes {
                    let state = match nested_idx {
                        None => peer_iv.state.as_ref(),
                        Some(i) => usize::try_from(i)
                            .ok()
                            .and_then(|u| peer_iv.nested.get(u))
                            .map(|n| &n.state),
                    };
                    let Some(state) = state else { continue };
                    let motions = t.motions_of(comp);
                    let ep = crate::adopt::engine_path_in(&session.plan, &peer_iv.nested, nested_idx);
                    for (offset, motion_row) in motions.iter().enumerate() {
                        let Some(lm) = state.live_motions.get(offset).and_then(|m| m.as_ref()) else {
                            continue;
                        };
                        if !paused_ids.contains(&lm.motion) {
                            continue;
                        }
                        let Some(def_id) = lm.def_base.checked_add(u64::from(motion_row.definition)) else {
                            continue;
                        };
                        let Some(new_mid) = peer.alloc_surface_ids(bottom, 1, &page_live) else {
                            continue;
                        };
                        if let Some(iv_mut) = peer.view.instances.iter_mut().find(|v| v.instance == inst) {
                            let st_mut = match nested_idx {
                                None => iv_mut.state.as_mut(),
                                Some(i) => usize::try_from(i)
                                    .ok()
                                    .and_then(|u| iv_mut.nested.get_mut(u))
                                    .map(|n| &mut n.state),
                            };
                            if let Some(lm_mut) = st_mut
                                .and_then(|s| s.live_motions.get_mut(offset))
                                .and_then(|m| m.as_mut())
                            {
                                lm_mut.motion = new_mid;
                            }
                        }
                        restart_writes.push(Write::Play {
                            at: ep.clone(),
                            motion: new_mid,
                            definition: def_id,
                            targets: lm.targets.clone(),
                        });
                    }
                }
            }
            if !restart_writes.is_empty()
                && let Ok(ops) = surface_operations(&restart_writes)
            {
                peer.push_ops(presentation.instance, ops, true);
            }
        }
        session.peers.insert(id, peer);
    }
}

/// Mirror a live in-scene presentation frame (from an active `SurfaceFade` or
/// Wake-Beneath `InteractiveBack`) onto every attached Duo peer display.
pub(crate) fn mirror_presentation_frame_to_peers(
    session: &mut Session,
    bottom: u64,
    row_id: u64,
    component: ComponentId,
    opacity: f32,
    pres_progress: f32,
    wake_under: Option<(u64, ComponentId)>,
) {
    if session.peers.is_empty() || !session.is_empty_surface() {
        return;
    }
    let ids: Vec<DisplayId> = session.peers.keys().copied().collect();
    for id in ids {
        let Some(mut peer) = session.peers.remove(&id) else { continue };
        let mut ops = Vec::new();
        if let Some((under_id, under_comp)) = wake_under
            && let Some(under_iv) = peer.view.of(Instance(under_id))
            && let Ok(wakes) = surface_sleep_operations(&session.plan, under_comp, under_iv, false)
        {
            ops.extend(wakes);
        }
        if let Some(row_iv) = peer.view.of(Instance(row_id)) {
            if let Ok(opacity_ops) = surface_opacity_operations(&session.plan, component, row_iv, opacity.clamp(0.0, 1.0)) {
                ops.extend(opacity_ops);
            }
            ops.extend(surface_presentation_progress_operations(&session.plan, component, row_iv, pres_progress));
        }
        if !ops.is_empty() {
            peer.push_ops(bottom, ops, true);
        }
        session.peers.insert(id, peer);
    }
}

/// Mirror the end/cancellation of an in-scene presentation (`SurfaceFade` or
/// `InteractiveBack`) onto every attached Duo peer display, restoring resting
/// opacity/progress and re-sleeping a covered `under` row when appropriate.
pub(crate) fn mirror_presentation_end_to_peers(
    session: &mut Session,
    bottom: u64,
    row_id: u64,
    component: ComponentId,
    restore_opacity: bool,
    sleep_under: Option<(u64, ComponentId)>,
) {
    if session.peers.is_empty() || !session.is_empty_surface() {
        return;
    }
    let ids: Vec<DisplayId> = session.peers.keys().copied().collect();
    for id in ids {
        let Some(mut peer) = session.peers.remove(&id) else { continue };
        let mut ops = Vec::new();
        if restore_opacity
            && let Some(row_iv) = peer.view.of(Instance(row_id))
        {
            if let Ok(restored) = surface_opacity_operations(&session.plan, component, row_iv, 1.0) {
                ops.extend(restored);
            }
            ops.extend(surface_presentation_progress_operations(&session.plan, component, row_iv, 1.0));
        }
        if let Some((under_id, under_comp)) = sleep_under
            && let Some(under_iv) = peer.view.of(Instance(under_id))
            && under_iv.asleep
            && let Ok(sleeps) = surface_sleep_operations(&session.plan, under_comp, under_iv, true)
        {
            ops.extend(sleeps);
        }
        if !ops.is_empty() {
            peer.push_ops(bottom, ops, true);
        }
        session.peers.insert(id, peer);
    }
}

/// Apply all queued operations for `presentation`'s native page on `display` into
/// `apply` in causal order.
fn drain_peer_page_ops(
    session: &mut Session,
    display: DisplayId,
    bottom: u64,
    apply: &mut dyn FnMut(&Operation) -> bool,
) -> Result<(), Status> {
    let stack = on_stack(session.device.alive.copy.as_ref());
    let rows = page_entries(session.plan.tables(), &stack, Instance(bottom));
    let is_empty_surface = session.is_empty_surface();
    let Some(peer) = session.peers.get_mut(&display) else {
        return Err(Status::UnknownInstance);
    };

    if is_empty_surface {
        let mut scheduled: Vec<(u64, Operation)> = Vec::new();
        for &row in &rows {
            let ops = peer.held.remove(&row.0).unwrap_or_default();
            peer.held_component_ids.remove(&row.0);
            let seqs = peer.surface_held_seq.remove(&row.0).unwrap_or_default();
            for (idx, op) in ops.into_iter().enumerate() {
                let seq = seqs.get(idx).copied().unwrap_or(u64::MAX);
                scheduled.push((seq, op));
            }
        }
        scheduled.sort_by_key(|(seq, _)| *seq);
        for (_, op) in scheduled {
            if !apply(&op) {
                session.fail_engine();
                return Err(Status::Faulted);
            }
        }
    } else {
        for &row in &rows {
            let ops = peer.held.remove(&row.0).unwrap_or_default();
            peer.held_component_ids.remove(&row.0);
            for op in ops {
                if !apply(&op) {
                    session.fail_engine();
                    return Err(Status::Faulted);
                }
            }
        }
    }
    // Every field whose value was written onto this peer display has now been
    // applied; align `peer.fields` baselines so subsequent edits/normalizations
    // emit accurate write-backs (`UNIV-8393`), and prune retired video IDs.
    let plan = Arc::clone(&session.plan);
    for row in rows {
        peer.fields.applied(row);
        if peer.video_prune_pending.remove(&row.0) {
            prune_peer_video_ids(&plan, peer, row);
        }
    }
    Ok(())
}

/// Queue any field normalization write-backs (`peer.fields.settled`) for every
/// shown instance on `display` (`UNIV-8393`), mirroring `Session::hold_settled`.
fn hold_peer_settled(session: &mut Session, display: DisplayId) -> Result<(), Status> {
    if session.ended.is_some() {
        return Ok(());
    }
    let stack = on_stack(session.device.alive.copy.as_ref());
    let is_empty_surface = session.is_empty_surface();
    let shown: Vec<Instance> = stack.iter().map(|one| one.instance).collect();
    for inst in shown {
        let back = {
            let Some(peer) = session.peers.get_mut(&display) else {
                return Ok(());
            };
            peer.fields.settled(inst)
        };
        if back.is_empty() {
            continue;
        }
        match surface_operations(&back) {
            Ok(ops) => {
                if let Some(peer) = session.peers.get_mut(&display) {
                    peer.push_ops(inst.0, ops, is_empty_surface);
                }
            }
            Err(_) => {
                session.fail_engine();
                return Err(Status::Faulted);
            }
        }
    }
    Ok(())
}

/// One driver round for a native page on a peer display (`Session::peer_round`).
pub(crate) fn peer_round(
    session: &mut Session,
    display: DisplayId,
    presentation: Presentation,
    first: bool,
    reports: &[Reported<'_>],
    apply: &mut dyn FnMut(&Operation) -> bool,
) -> Result<(), Status> {
    if session.ended.is_some() {
        return Err(Status::Faulted);
    }
    if !session.peers.contains_key(&display) || !session.current(presentation) {
        return Err(Status::UnknownInstance);
    }
    let bottom = session.page_bottom_for(presentation.instance);
    if bottom != presentation.instance {
        return Err(Status::InScene);
    }
    if first {
        session.clear_rows_pub();
    }

    // 1. Drain any pending peer ops before handling reports.
    drain_peer_page_ops(session, display, bottom, apply)?;

    // 2. Route peer engine reports into the single shared `Session`.
    let now = session.now;
    let mut handled_report = false;
    for report in reports {
        if !session.current(presentation) || !session.peers.contains_key(&display) {
            return Ok(());
        }
        if let Some(payload) = &report.script_event {
            let Some(ev) = report.event else {
                continue;
            };
            let target = if let Some(created_id) = report.created_id {
                Some(SceneTarget::Created(created_id))
            } else if let Some(local_id) = report.listener_target
                && let Ok(local_u32) = u32::try_from(local_id)
            {
                Some(SceneTarget::Loaded(local_u32))
            } else {
                None
            };
            if let Some(target) = target {
                let value = match payload {
                    crate::session::ReportedScriptPayload::None => None,
                    crate::session::ReportedScriptPayload::Number(n) => {
                        primer_plan::Number::new(*n).map(Value::Number)
                    }
                    crate::session::ReportedScriptPayload::Bool(b) => Some(Value::Bool(*b)),
                    crate::session::ReportedScriptPayload::Text(s) => Some(Value::text(*s)),
                };
                deliver_peer_script_event(session, display, presentation, target, ev, value, now.0)?;
                handled_report = true;
            }
            continue;
        }
        if let Some(created_id) = report.created_id {
            match report.event {
                Some(ev) if ev == primer_plan::TAP_EVENT => {
                    let _ = deliver_peer_press(session, display, presentation, PressTarget::Created(created_id), &report.path, now.0)?;
                    handled_report = true;
                }
                Some(ev) => {
                    if let Some(dir) = SwipeDirection::from_event(ev) {
                        let _ = deliver_peer_swipe(
                            session,
                            display,
                            presentation,
                            SwipeTarget::Created(created_id),
                            dir,
                            &report.path,
                            now.0,
                        )?;
                        handled_report = true;
                    } else if ev == words::CHANGE || ev == words::SUBMIT {
                        let ctrl = if ev == words::SUBMIT {
                            Control::Submit
                        } else {
                            Control::Change(report.text.unwrap_or_default())
                        };
                        let _ = deliver_peer_field(
                            session,
                            display,
                            presentation,
                            SceneTarget::Created(created_id),
                            ctrl,
                            &report.path,
                            now.0,
                        )?;
                        handled_report = true;
                    }
                }
                None => {}
            }
        } else if let Some(local_id) = report.listener_target
            && let Ok(local_u32) = u32::try_from(local_id)
            && let Some(ev) = report.event
        {
            if ev == primer_plan::TAP_EVENT {
                let _ = deliver_peer_press(session, display, presentation, PressTarget::Loaded(local_u32), &report.path, now.0)?;
                handled_report = true;
            } else if let Some(dir) = SwipeDirection::from_event(ev) {
                let _ = deliver_peer_swipe(
                    session,
                    display,
                    presentation,
                    SwipeTarget::Loaded(local_u32),
                    dir,
                    &report.path,
                    now.0,
                )?;
                handled_report = true;
            } else if ev == words::CHANGE || ev == words::SUBMIT {
                let ctrl = if ev == words::SUBMIT {
                    Control::Submit
                } else {
                    Control::Change(report.text.unwrap_or_default())
                };
                let _ = deliver_peer_field(
                    session,
                    display,
                    presentation,
                    SceneTarget::Loaded(local_u32),
                    ctrl,
                    &report.path,
                    now.0,
                )?;
                handled_report = true;
            }
        }
    }

    if handled_report {
        session.after_delivery_pub()?;
    }

    // 3. Drain any new ops produced on this peer by the reports.
    if session.current(presentation) && session.peers.contains_key(&display) {
        drain_peer_page_ops(session, display, bottom, apply)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Peer Input Routing -> Shared Session
// ---------------------------------------------------------------------------

fn peer_active_rows(session: &Session, page: u64) -> Vec<Instance> {
    let stack = on_stack(session.device.alive.copy.as_ref());
    page_entries(session.plan.tables(), &stack, Instance(page))
        .into_iter()
        .rev()
        .collect()
}

pub(crate) fn deliver_peer_press(
    session: &mut Session,
    display: DisplayId,
    page: Presentation,
    target: PressTarget,
    path: &[Segment],
    now: i64,
) -> Result<(), Status> {
    if !session.peers.contains_key(&display) {
        return Err(Status::UnknownInstance);
    }
    if page.journey == session.journey && session.is_leaving(page.instance) {
        return Ok(());
    }
    if !session.current(page) {
        return Err(Status::UnknownInstance);
    }
    if !path.is_empty() {
        session.fail_engine();
        return Err(Status::Faulted);
    }
    let stack = on_stack(session.device.alive.copy.as_ref());
    let report = PressReport { target, path };

    let rows = peer_active_rows(session, page.instance);
    let Some(peer) = session.peers.get(&display) else {
        return Err(Status::UnknownInstance);
    };
    let mut kind = None;
    for row_inst in rows {
        let Some(comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        match surface_press_heard(&session.plan, &peer.view, comp, row_inst, &report) {
            Ok(k) => {
                kind = Some(k);
                break;
            }
            Err(Uncarried::NoHandler { .. }) => continue,
            Err(_) => {
                session.fail_engine();
                return Err(Status::Faulted);
            }
        }
    }

    if let Some(kind) = kind {
        session.scene_report_pub(kind, None, Moment(now))?;
    }
    Ok(())
}

pub(crate) fn deliver_peer_slide(
    session: &mut Session,
    display: DisplayId,
    page: Presentation,
    target: PressTarget,
    path: &[Segment],
    normalized: f64,
    now: i64,
) -> Result<(), Status> {
    if !normalized.is_finite() {
        return Err(Status::ControlDoesNotFit);
    }
    if !session.peers.contains_key(&display) {
        return Err(Status::UnknownInstance);
    }
    if page.journey == session.journey && session.is_leaving(page.instance) {
        return Ok(());
    }
    if !session.current(page) {
        return Err(Status::UnknownInstance);
    }
    if !path.is_empty() {
        session.fail_engine();
        return Err(Status::Faulted);
    }
    let stack = on_stack(session.device.alive.copy.as_ref());
    let report = PressReport { target, path };

    let rows = peer_active_rows(session, page.instance);
    let Some(peer) = session.peers.get(&display) else {
        return Err(Status::UnknownInstance);
    };
    let mut kind = None;
    for row_inst in rows {
        let Some(comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        match surface_slide_heard(&session.plan, &peer.view, comp, row_inst, &report, normalized) {
            Ok(k) => {
                kind = Some(k);
                break;
            }
            Err(Uncarried::NoHandler { .. }) => continue,
            Err(_) => {
                session.fail_engine();
                return Err(Status::Faulted);
            }
        }
    }

    if let Some(kind) = kind {
        session.scene_report_pub(kind, None, Moment(now))?;
    }
    Ok(())
}

pub(crate) fn deliver_peer_swipe(
    session: &mut Session,
    display: DisplayId,
    page: Presentation,
    target: SwipeTarget,
    direction: SwipeDirection,
    path: &[Segment],
    now: i64,
) -> Result<(), Status> {
    if !session.peers.contains_key(&display) {
        return Err(Status::UnknownInstance);
    }
    if page.journey == session.journey && session.is_leaving(page.instance) {
        return Ok(());
    }
    if !session.current(page) {
        return Err(Status::UnknownInstance);
    }
    if !path.is_empty() {
        session.fail_engine();
        return Err(Status::Faulted);
    }
    let stack = on_stack(session.device.alive.copy.as_ref());
    let report = SwipeReport { target, direction, path };

    let rows = peer_active_rows(session, page.instance);
    let Some(peer) = session.peers.get(&display) else {
        return Err(Status::UnknownInstance);
    };
    let mut kind = None;
    for row_inst in rows {
        let Some(comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        match surface_swipe_heard(&session.plan, &peer.view, comp, row_inst, &report) {
            Ok(k) => {
                kind = Some(k);
                break;
            }
            Err(Uncarried::NoHandler { .. }) => continue,
            Err(_) => {
                session.fail_engine();
                return Err(Status::Faulted);
            }
        }
    }

    if let Some(kind) = kind {
        session.scene_report_pub(kind, None, Moment(now))?;
    }
    Ok(())
}

pub(crate) fn deliver_peer_script_event(
    session: &mut Session,
    display: DisplayId,
    page: Presentation,
    target: SceneTarget,
    event: &str,
    payload: Option<Value>,
    now: i64,
) -> Result<(), Status> {
    if !session.peers.contains_key(&display) {
        return Err(Status::UnknownInstance);
    }
    if page.journey == session.journey && session.is_leaving(page.instance) {
        return Ok(());
    }
    if !session.current(page) {
        return Err(Status::UnknownInstance);
    }
    if !session.is_empty_surface() {
        return Ok(());
    }
    let SceneTarget::Created(created_id) = target else {
        return Ok(());
    };
    let stack = on_stack(session.device.alive.copy.as_ref());
    let rows = peer_active_rows(session, page.instance);
    let Some(peer) = session.peers.get(&display) else {
        return Err(Status::UnknownInstance);
    };
    let mut found = None;
    for row_inst in rows {
        let Some(comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        match surface_script_event_heard(
            &session.plan,
            &peer.view,
            comp,
            row_inst,
            created_id,
            event,
            payload.clone(),
        ) {
            Ok(k) => {
                found = Some(k);
                break;
            }
            Err(Uncarried::NoHandler { .. }) => continue,
            Err(_) => {
                session.fail_engine();
                return Err(Status::Faulted);
            }
        }
    }
    if let Some(kind) = found {
        session.scene_report_pub(kind, None, Moment(now))?;
    }
    Ok(())
}

pub(crate) fn deliver_peer_field(
    session: &mut Session,
    display: DisplayId,
    page: Presentation,
    field: SceneTarget,
    control: Control<'_>,
    path: &[Segment],
    now: i64,
) -> Result<(), Status> {
    if !session.peers.contains_key(&display) {
        return Err(Status::UnknownInstance);
    }
    if page.journey == session.journey && session.is_leaving(page.instance) {
        return Ok(());
    }
    if !session.current(page) {
        return Err(Status::UnknownInstance);
    }
    let (event, text) = match control {
        Control::Change(t) => (words::CHANGE, Some(t)),
        Control::Submit => (words::SUBMIT, None),
        Control::Press | Control::Toggle(_) | Control::Slide(_) | Control::Select(_) => {
            return Err(Status::ControlDoesNotFit);
        }
    };
    if !path.is_empty() {
        session.fail_engine();
        return Err(Status::Faulted);
    }
    let stack = on_stack(session.device.alive.copy.as_ref());

    let rows = peer_active_rows(session, page.instance);
    let Some(peer) = session.peers.get(&display) else {
        return Err(Status::UnknownInstance);
    };
    let mut kind = None;
    for row_inst in rows {
        let Some(comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        match surface_field_heard(&session.plan, &peer.view, comp, row_inst, field, event, path, text) {
            Ok(k) => {
                kind = Some(k);
                break;
            }
            Err(Uncarried::NoHandler { .. }) => continue,
            Err(_) => {
                session.fail_engine();
                return Err(Status::Faulted);
            }
        }
    }

    if let Some(kind) = kind {
        // Track what the peer display's input visually showed (`text`) on
        // `peer.fields` so normalization write-backs (e.g. `maxlength` clamping
        // `abcd` -> `abc` or a rejected controlled edit) settle cleanly on the
        // peer display too (`UNIV-8393`).
        if let Some(peer) = session.peers.get_mut(&display) {
            let _ = peer.fields.heard(session.plan.tables(), &kind, text);
        }
        // Forward to the shared session with `shown = None` so primary's own
        // `Fields` baseline reflects the normalized value without emitting a
        // spurious write-back on primary for text that only appeared on the peer.
        session.scene_report_pub(kind, None, Moment(now))?;
        hold_peer_settled(session, display)?;
    }
    Ok(())
}

pub(crate) fn deliver_peer_control(
    session: &mut Session,
    display: DisplayId,
    presentation: Presentation,
    path: &[Segment],
    field: SceneTarget,
    control: Control<'_>,
    now: i64,
) -> Result<(), Status> {
    if !session.peers.contains_key(&display) {
        return Err(Status::UnknownInstance);
    }
    if presentation.journey == session.journey && session.is_leaving(presentation.instance) {
        return Ok(());
    }
    if !session.current(presentation) {
        return Err(Status::UnknownInstance);
    }
    let inst = Instance(presentation.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());
    let is_island = {
        let Some(peer) = session.peers.get(&display) else {
            return Err(Status::UnknownInstance);
        };
        let Some(comp) = stack
            .iter()
            .find(|one| one.instance == inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            return Err(Status::UnknownInstance);
        };
        nux_scene_driver::surface_field_at(&session.plan, &peer.view, comp, inst, path, field)
            .is_ok_and(|(at, object)| peer.fields.holds(inst, &at, object))
    };
    if !is_island {
        return Err(Status::NotAnIsland);
    }
    deliver_peer_field(session, display, presentation, field, control, path, now)
}

fn dispatch_peer_surface_event(
    session: &mut Session,
    display: DisplayId,
    row_inst: u64,
    peer_object_id: u64,
    events: &[&str],
    now: Moment,
) -> Result<bool, Status> {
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
        let Some(peer) = session.peers.get(&display) else {
            return Ok(false);
        };
        let Some(iv) = peer.view.of(inst) else {
            return Ok(false);
        };
        let Some(located) = locate_created_object(&session.plan, root_comp, iv, peer_object_id) else {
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

pub(crate) fn deliver_peer_wheel(
    session: &mut Session,
    display: DisplayId,
    page: Presentation,
    target: SceneTarget,
    delta_x: f32,
    delta_y: f32,
    path: &[Segment],
    now: i64,
) -> Result<bool, Status> {
    if !session.peers.contains_key(&display) {
        return Err(Status::UnknownInstance);
    }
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
    let SceneTarget::Created(peer_obj_id) = target else {
        return Ok(false);
    };
    let rows = peer_active_rows(session, page.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());

    for row_inst in rows {
        let Some(root_comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        let found_scroll = {
            let Some(peer) = session.peers.get(&display) else {
                return Err(Status::UnknownInstance);
            };
            let Some(iv) = peer.view.of(row_inst) else { continue };
            let Some(located) = locate_created_object(&session.plan, root_comp, iv, peer_obj_id) else {
                continue;
            };
            Some(find_enclosing_scroll_constraint(&session.plan, root_comp, iv, &located))
        };
        let Some(scroll_opt) = found_scroll else { continue };

        let mut scrolled = false;
        if let Some(found) = scroll_opt {
            let Some(peer) = session.peers.get_mut(&display) else {
                return Err(Status::UnknownInstance);
            };
            let (cur_x, cur_y) = peer
                .scroll_offsets
                .get(&(bottom, found.machine_id))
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
                    id: found.machine_id,
                    property: SCROLL_OFFSET_X_PROPERTY_KEY,
                    value: CommandValue::Number(next_x),
                });
            }
            if allow_y && delta_y != 0.0 && (next_y - cur_y).abs() > 0.0 {
                writes.push(Write::SetId {
                    at: found.engine_path,
                    id: found.machine_id,
                    property: SCROLL_OFFSET_Y_PROPERTY_KEY,
                    value: CommandValue::Number(next_y),
                });
            }
            if !writes.is_empty() {
                let ops = match surface_operations(&writes) {
                    Ok(o) => o,
                    Err(_) => {
                        session.fail_engine();
                        return Err(Status::Faulted);
                    }
                };
                peer.scroll_offsets.insert((bottom, found.machine_id), (next_x, next_y));
                peer.push_ops(row_inst.0, ops, true);
                scrolled = true;
            }
        }

        let stepped = dispatch_peer_surface_event(session, display, row_inst.0, peer_obj_id, &[EVENT_WHEEL], Moment(now))?;
        return Ok(scrolled || stepped);
    }
    Ok(false)
}

pub(crate) fn deliver_peer_hover(
    session: &mut Session,
    display: DisplayId,
    page: Presentation,
    target: Option<PressTarget>,
    path: &[Segment],
    now: i64,
) -> Result<bool, Status> {
    if !session.peers.contains_key(&display) {
        return Err(Status::UnknownInstance);
    }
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
            let _ = dispatch_peer_surface_event(
                session,
                display,
                prev.instance,
                id,
                &[EVENT_HOVER_LEAVE, EVENT_POINTER_LEAVE],
                moment,
            )?;
        }
        Ok(())
    };

    let Some(target) = target else {
        let prev = session.peers.get_mut(&display).and_then(|p| p.hovered.remove(&bottom));
        let Some(prev) = prev else {
            return Ok(false);
        };
        dispatch_leave(session, &prev)?;
        return Ok(true);
    };

    if !path.is_empty() {
        session.fail_engine();
        return Err(Status::Faulted);
    }
    let resolved_row: Option<u64> = match target {
        PressTarget::Loaded(_) => None,
        PressTarget::Created(peer_obj_id) => {
            let rows = peer_active_rows(session, page.instance);
            let stack = on_stack(session.device.alive.copy.as_ref());
            let Some(peer) = session.peers.get(&display) else {
                return Err(Status::UnknownInstance);
            };
            rows.into_iter().find_map(|row_inst| {
                let root_comp = stack
                    .iter()
                    .find(|one| one.instance == row_inst)
                    .and_then(|one| one.component(session.plan.tables()))?;
                let iv = peer.view.of(row_inst)?;
                locate_created_object(&session.plan, root_comp, iv, peer_obj_id).map(|_| row_inst.0)
            })
        }
    };

    let Some(row_inst) = resolved_row else {
        let prev = session.peers.get_mut(&display).and_then(|p| p.hovered.remove(&bottom));
        if let Some(prev) = prev {
            dispatch_leave(session, &prev)?;
        }
        return Ok(false);
    };

    let next_hover = HoveredTarget {
        instance: row_inst,
        target,
        path: path.to_vec(),
    };

    let same = session
        .peers
        .get(&display)
        .and_then(|p| p.hovered.get(&bottom))
        == Some(&next_hover);
    if same {
        return match target {
            PressTarget::Created(id) => dispatch_peer_surface_event(session, display, row_inst, id, &[EVENT_HOVER], moment),
            PressTarget::Loaded(_) => Ok(false),
        };
    }

    let prev = session.peers.get_mut(&display).and_then(|p| p.hovered.remove(&bottom));
    if let Some(prev) = prev {
        dispatch_leave(session, &prev)?;
    }
    if let Some(peer) = session.peers.get_mut(&display) {
        peer.hovered.insert(bottom, next_hover);
    }

    if let PressTarget::Created(id) = target {
        let _ = dispatch_peer_surface_event(
            session,
            display,
            row_inst,
            id,
            &[EVENT_HOVER_ENTER, EVENT_POINTER_ENTER],
            moment,
        )?;
        let _ = dispatch_peer_surface_event(session, display, row_inst, id, &[EVENT_HOVER], moment)?;
    }

    Ok(true)
}

pub(crate) fn peer_scroll_offset(
    session: &Session,
    display: DisplayId,
    page: Presentation,
    target: SceneTarget,
) -> Option<(f32, f32)> {
    if !session.current(page) || !session.is_empty_surface() {
        return None;
    }
    let SceneTarget::Created(peer_obj_id) = target else {
        return None;
    };
    let bottom = session.page_bottom_for(page.instance);
    let peer = session.peers.get(&display)?;
    let rows = peer_active_rows(session, page.instance);
    let stack = on_stack(session.device.alive.copy.as_ref());

    for row_inst in rows {
        let Some(root_comp) = stack
            .iter()
            .find(|one| one.instance == row_inst)
            .and_then(|one| one.component(session.plan.tables()))
        else {
            continue;
        };
        let Some(iv) = peer.view.of(row_inst) else { continue };
        let Some(located) = locate_created_object(&session.plan, root_comp, iv, peer_obj_id) else {
            continue;
        };
        let found = find_enclosing_scroll_constraint(&session.plan, root_comp, iv, &located)?;
        return Some(
            peer.scroll_offsets
                .get(&(bottom, found.machine_id))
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
    use nux_machine::{Instance, Place};
    use primer_plan::{ComponentId, Number, Plan, Value, encode_plan};
    use nux_scene_driver::{Operation, PressTarget, SceneTarget};

    use crate::{
        DisplayId, ElementKey, HingeAxis, HingeBand, PeerDisplayConfig, PeerError, Presentation, Session, SlotValue,
    };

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
                experience: "duo_peer",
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

    fn place_with(width: f64, height: f64, top: f64, bottom: f64) -> Place {
        Place {
            inset_top: Number::new(top).unwrap(),
            inset_right: Number::ZERO,
            inset_bottom: Number::new(bottom).unwrap(),
            inset_left: Number::ZERO,
            width: Number::new(width).unwrap(),
            height: Number::new(height).unwrap(),
            on_top: true,
        }
    }

    fn component_by_name(plan: &Plan, name: &str) -> ComponentId {
        let t = plan.tables();
        t.components
            .iter()
            .enumerate()
            .find_map(|(i, c)| (t.string(c.name) == Some(name)).then_some(ComponentId(i as u32)))
            .expect("component exists")
    }

    fn drain_primary(session: &mut Session, pres: Presentation) -> Vec<Operation> {
        let mut ops = Vec::new();
        session
            .round(pres, true, &[], &mut |op| {
                ops.push(op.clone());
                true
            })
            .expect("primary round");
        ops
    }

    fn drain_peer(session: &mut Session, display: DisplayId, pres: Presentation) -> Vec<Operation> {
        let mut ops = Vec::new();
        session
            .peer_round(display, pres, true, &[], &mut |op| {
                ops.push(op.clone());
                true
            })
            .expect("peer round");
        ops
    }

    fn primary_id(session: &Session, names: &primer_plan::SceneNames, pres: Presentation, comp_name: &str, id: &str) -> u64 {
        let plan = session.plan();
        let comp = component_by_name(plan, comp_name);
        let obj = names.object(comp, id).expect("named object");
        let (el, pos) = plan.made_object(comp, obj).expect("made object");
        let iv = session.device().alive.view.of(Instance(pres.instance)).expect("iv");
        let base = iv.state.as_ref().and_then(|s| s.made_with).expect("made_with");
        let before = plan.instance_place(el).expect("instance_place");
        session.live_object_id(pres, base + before + u64::from(pos))
    }

    fn peer_id(session: &Session, display: DisplayId, names: &primer_plan::SceneNames, pres: Presentation, comp_name: &str, id: &str) -> u64 {
        let plan = session.plan();
        let comp = component_by_name(plan, comp_name);
        let obj = names.object(comp, id).expect("named object");
        let (el, pos) = plan.made_object(comp, obj).expect("made object");
        let iv = session
            .peer_view(display)
            .expect("peer view")
            .of(Instance(pres.instance))
            .expect("peer iv");
        let base = iv.state.as_ref().and_then(|s| s.made_with).expect("peer made_with");
        let before = plan.instance_place(el).expect("instance_place");
        base + before + u64::from(pos)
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
    fn duo_peer_lays_out_at_distinct_size_and_safe_area_and_shares_state_both_ways() {
        let src = r##"
routes nav
  home "/"

event client opened()

component App
  state root_taps = 0

  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  action bump_root
    root_taps = root_taps + 1

  view
    for e in stack(nav) key=e.id
      Home(taps=root_taps, bump=bump_root)

component Home
  props
    taps: number
    bump: action

  state local_count = 0

  action inc_both
    local_count = local_count + 1
    bump

  view
    column id="home_col" width="100%" height="100%"
      box id="safe_box" width=100 height=40 padding-top="env(safe-area-inset-top)"
      text `taps=${taps} local=${local_count}` id="label"
      button "Tap" id="btn" press=inc_both
"##;
        let built = build_empty(src, "opened");
        let (mut session, _) = Session::open(&built.plan_bytes).expect("open");
        session.delivery().unwrap().start("opened", 100).expect("start");
        let home = session.presented(0).expect("home").presentation;

        // Primary display: outer cover phone (390x844, top inset 59).
        session
            .delivery()
            .unwrap()
            .place(home.instance, place_with(390.0, 844.0, 59.0, 34.0), 110)
            .expect("primary place");
        let _ = drain_primary(&mut session, home);

        // Tap once on primary BEFORE attaching peer -> root_taps=1, local_count=1.
        let primary_btn = primary_id(&session, &built.names, home, "Home", "btn");
        session
            .delivery()
            .unwrap()
            .scene_press(home, PressTarget::Created(primary_btn), &[], 120)
            .expect("primary tap");
        let _ = drain_primary(&mut session, home);
        assert_eq!(session.slot("root_taps"), Ok(SlotValue::Number(1.0)));

        // Attach Duo inner display (768x1024, top inset 24, vertical hinge band).
        let inner_place = place_with(768.0, 1024.0, 24.0, 20.0);
        let hinge = HingeBand {
            axis: HingeAxis::Vertical,
            offset: 376.0,
            thickness: 16.0,
            angle_degrees: 180.0,
        };
        let peer_id_handle = session
            .attach_peer_display(PeerDisplayConfig::new(inner_place).with_hinge(hinge))
            .expect("attach peer");
        assert_eq!(session.peer_displays(), vec![peer_id_handle]);
        assert_eq!(session.peer_display_config(peer_id_handle).unwrap().hinge, Some(hinge));
        assert_eq!(session.peer_place(peer_id_handle, home), Some(inner_place));

        // Attaching peer must NOT duplicate startup effects or reset state!
        assert_eq!(session.slot("root_taps"), Ok(SlotValue::Number(1.0)));

        // Peer's view holds its OWN Place (768x1024, inset_top 24) while primary keeps 390x844, inset_top 59!
        let p_iv = session.peer_view(peer_id_handle).unwrap().of(Instance(home.instance)).unwrap();
        let m_iv = session.device().alive.view.of(Instance(home.instance)).unwrap();
        assert_eq!(p_iv.place.width, Number::new(768.0).unwrap());
        assert_eq!(p_iv.place.inset_top, Number::new(24.0).unwrap());
        assert_eq!(m_iv.place.width, Number::new(390.0).unwrap());
        assert_eq!(m_iv.place.inset_top, Number::new(59.0).unwrap());

        // Peer's initial written values reflect BOTH its own safe area (24) AND the already-mutated state (taps=1, local=1)!
        let peer_written = &p_iv.state.as_ref().unwrap().written;
        assert!(
            peer_written.iter().any(|w| matches!(w, Some(Value::Text(s)) if s == "taps=1 local=1")),
            "peer must inherit live root + component-local state on attach: {peer_written:?}"
        );
        assert!(
            peer_written.iter().any(|w| matches!(w, Some(Value::Number(n)) if (n.get() - 24.0).abs() < 1e-3)),
            "peer must evaluate safe-area-top=24: {peer_written:?}"
        );
        let init_peer_ops = drain_peer(&mut session, peer_id_handle, home);
        assert!(!init_peer_ops.is_empty(), "peer must emit initial scene ops");

        // Now tap the button on the PEER display -> updates the SINGLE shared Session,
        // and reflects on BOTH primary and peer displays!
        let peer_btn = peer_id(&session, peer_id_handle, &built.names, home, "Home", "btn");
        session
            .delivery()
            .unwrap()
            .peer_scene_press(peer_id_handle, home, PressTarget::Created(peer_btn), &[], 200)
            .expect("peer press");

        assert_eq!(session.slot("root_taps"), Ok(SlotValue::Number(2.0)));
        let m_written = &session.device().alive.view.of(Instance(home.instance)).unwrap().state.as_ref().unwrap().written;
        let p_written = &session.peer_view(peer_id_handle).unwrap().of(Instance(home.instance)).unwrap().state.as_ref().unwrap().written;
        assert!(m_written.iter().any(|w| matches!(w, Some(Value::Text(s)) if s == "taps=2 local=2")));
        assert!(p_written.iter().any(|w| matches!(w, Some(Value::Text(s)) if s == "taps=2 local=2")));
        assert!(!drain_primary(&mut session, home).is_empty(), "primary receives update from peer tap");
        assert!(!drain_peer(&mut session, peer_id_handle, home).is_empty(), "peer receives update from peer tap");

        // Update peer display size/safe area (e.g. quarter turn / fold change) -> peer reflows, primary untouched!
        let turned_place = place_with(1024.0, 768.0, 12.0, 12.0);
        session
            .update_peer_display(peer_id_handle, PeerDisplayConfig::new(turned_place))
            .expect("update peer");
        let p_written2 = &session.peer_view(peer_id_handle).unwrap().of(Instance(home.instance)).unwrap().state.as_ref().unwrap().written;
        assert!(p_written2.iter().any(|w| matches!(w, Some(Value::Number(n)) if (n.get() - 12.0).abs() < 1e-3)));
        assert!(!drain_peer(&mut session, peer_id_handle, home).is_empty(), "peer emits delta ops on resize");
        assert!(drain_primary(&mut session, home).is_empty(), "primary unaffected by peer resize");

        // Detach peer -> cleanly removed, primary session remains completely playable!
        assert!(session.detach_peer_display(peer_id_handle));
        assert!(!session.detach_peer_display(peer_id_handle));
        assert!(session.peer_displays().is_empty());
        assert_eq!(
            session.update_peer_display(peer_id_handle, PeerDisplayConfig::new(turned_place)),
            Err(PeerError::UnknownDisplay)
        );
        session
            .delivery()
            .unwrap()
            .scene_press(home, PressTarget::Created(primary_btn), &[], 300)
            .expect("primary tap after detach");
        assert_eq!(session.slot("root_taps"), Ok(SlotValue::Number(3.0)));
    }

    #[test]
    fn duo_peer_tracks_page_push_pop_adopt_wheel_and_hover() {
        let src_v1 = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  action open_detail
    nav = push(nav, path("detail"))

  action close_detail
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(back=close_detail) presentation="sheet" swipe=none

component Home
  props
    go: action

  view
    column id="home_col" width="100%" height="100%"
      button "Open" id="go_btn" press=go
      scroll id="scroller" width="100%" height=200
        column id="scroll_col" width="100%"
          box id="item" width="100%" height=500

component Detail
  props
    back: action

  view
    column id="detail_col" width="100%" height="100%"
      text "Detail v1" id="title"
      button "Back" id="back_btn" press=back
"##;
        let src_v2 = r##"
routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  action open_detail
    nav = push(nav, path("detail"))

  action close_detail
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(back=close_detail) presentation="sheet" swipe=none

component Home
  props
    go: action

  view
    column id="home_col" width="100%" height="100%"
      box id="banner" width="100%" height=24
      button "Open" id="go_btn" press=go
      scroll id="scroller" width="100%" height=200
        column id="scroll_col" width="100%"
          box id="item" width="100%" height=500

component Detail
  props
    back: action

  view
    column id="detail_col" width="100%" height="100%"
      text "Detail v2" id="title"
      button "Back" id="back_btn" press=back
"##;
        let v1 = build_empty(src_v1, "opened");
        let v2 = build_empty(src_v2, "opened");
        let (mut session, _) = Session::open(&v1.plan_bytes).expect("open");
        let peer = session
            .attach_peer_display(PeerDisplayConfig::new(place_with(768.0, 1024.0, 24.0, 20.0)))
            .expect("attach before start");

        session.delivery().unwrap().start("opened", 100).expect("start");
        let home = session.presented(0).expect("home").presentation;
        let _ = drain_primary(&mut session, home);
        let _ = drain_peer(&mut session, peer, home);

        // Peer wheel & hover stay independent of primary display.
        let peer_item = peer_id(&session, peer, &v1.names, home, "Home", "item");
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .peer_scene_wheel(peer, home, SceneTarget::Created(peer_item), 0.0, -36.0, &[], 120),
            Ok(true)
        );
        assert_eq!(
            session.peer_scroll_offset(peer, home, SceneTarget::Created(peer_item)),
            Some((0.0, -36.0))
        );
        let primary_item = primary_id(&session, &v1.names, home, "Home", "item");
        assert_eq!(
            session.scroll_offset(home, SceneTarget::Created(primary_item)),
            Some((0.0, 0.0)),
            "peer scroll must not overwrite primary display scroll offset"
        );
        assert_eq!(
            session
                .delivery()
                .unwrap()
                .peer_scene_hover(peer, home, Some(PressTarget::Created(peer_item)), &[], 130),
            Ok(true)
        );
        assert_eq!(
            session.peer_hovered(peer, home).map(|h| h.target),
            Some(PressTarget::Created(peer_item))
        );
        assert!(session.hovered(home).is_none());
        let _ = drain_peer(&mut session, peer, home);

        // Push Detail sheet by tapping `go_btn` on the PEER display!
        let peer_go = peer_id(&session, peer, &v1.names, home, "Home", "go_btn");
        session
            .delivery()
            .unwrap()
            .peer_scene_press(peer, home, PressTarget::Created(peer_go), &[], 150)
            .expect("peer push detail");
        let detail = session.presented(1).expect("detail pushed").presentation;
        // Peer can assign a custom sheet frame Place to `detail` independently of `home`!
        let sheet_place = place_with(540.0, 700.0, 0.0, 16.0);
        session
            .set_peer_page_place(peer, detail, sheet_place)
            .expect("set peer sheet place");
        assert_eq!(session.peer_place(peer, detail), Some(sheet_place));
        assert!(!drain_peer(&mut session, peer, detail).is_empty());
        let _ = drain_primary(&mut session, detail);

        // Adopt v2 while Detail sheet is open -> peer cleanly rebuilds both Home and Detail!
        let pairs = vec![
            (element_key(&v1, "Home", "home_col"), element_key(&v2, "Home", "home_col")),
            (element_key(&v1, "Home", "go_btn"), element_key(&v2, "Home", "go_btn")),
            (element_key(&v1, "Home", "scroller"), element_key(&v2, "Home", "scroller")),
            (element_key(&v1, "Home", "scroll_col"), element_key(&v2, "Home", "scroll_col")),
            (element_key(&v1, "Home", "item"), element_key(&v2, "Home", "item")),
            (element_key(&v1, "Detail", "detail_col"), element_key(&v2, "Detail", "detail_col")),
            (element_key(&v1, "Detail", "title"), element_key(&v2, "Detail", "title")),
            (element_key(&v1, "Detail", "back_btn"), element_key(&v2, "Detail", "back_btn")),
        ];
        session.adopt(v2.plan, &pairs).expect("adopt with peer");
        assert!(!drain_peer(&mut session, peer, home).is_empty(), "peer home rebuilt after adopt");
        assert!(!drain_peer(&mut session, peer, detail).is_empty(), "peer detail rebuilt after adopt");
        assert_eq!(session.peer_place(peer, detail), Some(sheet_place), "peer sheet place preserved across adopt");

        // Pop Detail by tapping `back_btn` on the PEER display after adopt!
        let peer_back = peer_id(&session, peer, &v2.names, detail, "Detail", "back_btn");
        session
            .delivery()
            .unwrap()
            .peer_scene_press(peer, detail, PressTarget::Created(peer_back), &[], 250)
            .expect("peer pop detail");
        assert_eq!(session.presented_count(), 1, "detail popped on shared session");
        assert!(session.peer_view(peer).unwrap().of(Instance(detail.instance)).is_none());
    }

    fn command_tags_in(ops: &[Operation]) -> Vec<u16> {
        const HEADER_LEN: usize = 24;
        let mut tags = Vec::new();
        for op in ops {
            let Operation::Commands { buffer, .. } = op else { continue };
            let mut offset = HEADER_LEN;
            while offset + 8 <= buffer.len() {
                let tag = u16::from_le_bytes([buffer[offset], buffer[offset + 1]]);
                let len = u32::from_le_bytes([
                    buffer[offset + 4],
                    buffer[offset + 5],
                    buffer[offset + 6],
                    buffer[offset + 7],
                ]) as usize;
                if len < 8 || offset + len > buffer.len() {
                    break;
                }
                tags.push(tag);
                offset += len;
            }
        }
        tags
    }

    #[test]
    fn peer_mirrors_unpaused_seek_keyframes_with_play_and_cleans_up_on_release() {
        const TAG_PLAY: u16 = 5;
        const TAG_END: u16 = 6;
        let src = r##"
routes nav
  home "/"

event client opened()

keyframes pulse
  0% opacity=0
  100% opacity=1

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
      box id="target" width=100 height=100 opacity=1 animation="pulse 1000ms linear infinite"
"##;
        let built = build_empty(src, "opened");
        let (mut session, _) = Session::open(&built.plan_bytes).expect("open");
        let peer = session
            .attach_peer_display(PeerDisplayConfig::new(place_with(768.0, 1024.0, 24.0, 20.0)))
            .expect("attach peer");

        session.delivery().unwrap().start("opened", 100).expect("start");
        let home = session.presented(0).expect("home").presentation;
        let _ = drain_primary(&mut session, home);
        let _ = drain_peer(&mut session, peer, home);

        // Seek with `paused = false` on primary -> peer must receive BOTH `SetId` AND `Play`
        // (resuming playback instead of staying frozen on static `SetId` writes, `UNIV-8393`).
        let q = crate::TimelineQuery::new();
        session.seek_keyframes(home, &q, 0.5, false).expect("seek unpaused");
        let peer_ops = drain_peer(&mut session, peer, home);
        let peer_tags = command_tags_in(&peer_ops);
        assert!(
            peer_tags.contains(&TAG_PLAY),
            "peer display must emit TAG_PLAY when seek_keyframes is called with paused=false, got tags: {peer_tags:?}"
        );
        assert!(
            !session.peers.get(&peer).unwrap().resume_motions.is_empty(),
            "peer display should track active resume motions for cleanup"
        );

        // Release hold -> peer ends its resumed motion and restarts its original motion!
        session.release_keyframes_hold(home).expect("release");
        let rel_ops = drain_peer(&mut session, peer, home);
        let rel_tags = command_tags_in(&rel_ops);
        assert!(
            rel_tags.contains(&TAG_END),
            "peer release should end resumed scrub motion, got tags: {rel_tags:?}"
        );
        assert!(
            rel_tags.contains(&TAG_PLAY),
            "peer release should restart live motion, got tags: {rel_tags:?}"
        );
        assert!(session.peers.get(&peer).unwrap().resume_motions.is_empty());
    }

    #[test]
    fn peer_field_maxlength_normalization_emits_writeback_onto_peer_display() {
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
  state code: string = "abc"

  action set_code(v: string)
    code = v

  view
    column id="home_col" width="100%" height="100%"
      input id="code_in" label="Code" value=code maxlength=3 change=set_code
"##;
        let built = build_empty(src, "opened");
        let (mut session, _) = Session::open(&built.plan_bytes).expect("open");
        let peer = session
            .attach_peer_display(PeerDisplayConfig::new(place_with(768.0, 1024.0, 24.0, 20.0)))
            .expect("attach peer");

        session.delivery().unwrap().start("opened", 100).expect("start");
        let home = session.presented(0).expect("home").presentation;
        let _ = drain_primary(&mut session, home);
        let _ = drain_peer(&mut session, peer, home);

        // Field currently holds `"abc"` with `maxlength=3`.
        // User types `"d"` on the PEER display so the peer input visually shows `"abcd"`.
        // `deliver_peer_field` must track `peer.fields.heard`/`settled` and queue a
        // normalization write-back (`"abc"`) onto the peer display (`UNIV-8393`).
        // Locate the peer's live `TextInput` field ID (tracked in `peer.fields`).
        let peer_input_id = {
            let p = session.peers.get(&peer).unwrap();
            let comp = component_by_name(session.plan(), "Home");
            let iv = p.view.of(Instance(home.instance)).unwrap();
            let base = iv.state.as_ref().and_then(|s| s.made_with).expect("peer made_with");
            (base..iv.next_id)
                .find(|&id| {
                    nux_scene_driver::surface_field_at(
                        &session.plan,
                        &p.view,
                        comp,
                        Instance(home.instance),
                        &[],
                        SceneTarget::Created(id),
                    )
                    .is_ok_and(|(at, obj)| p.fields.holds(Instance(home.instance), &at, obj))
                })
                .expect("peer input island object id")
        };
        session
            .delivery()
            .unwrap()
            .peer_control(
                peer,
                home,
                &[],
                SceneTarget::Created(peer_input_id),
                crate::Control::Change("abcd"),
                200,
            )
            .expect("peer field change");

        let peer_ops = drain_peer(&mut session, peer, home);
        let peer_tags = command_tags_in(&peer_ops);
        const TAG_SET: u16 = 2;
        let has_abc_writeback = peer_tags.contains(&TAG_SET)
            && peer_ops.iter().any(|op| {
                matches!(
                    op,
                    Operation::Commands { buffer, .. } if buffer.windows(3).any(|w| w == b"abc")
                )
            });
        assert!(
            has_abc_writeback,
            "peer display must receive normalization write-back for `maxlength=3` clamping `abcd` -> `abc`, got ops: {peer_ops:?}"
        );
    }
}
