//! Owned, bounded captures of the runtime's occurrence-local semantic tree.

use super::player_driver::read_scene_object;
use super::*;

#[derive(Clone, Debug)]
struct SemanticsDiffNode {
    id: u32,
    role: u32,
    parent_id: i32,
    sibling_index: u32,
    state_flags: u32,
    trait_flags: u32,
    heading_level: u32,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    label: String,
    hint: String,
    value: String,
}

#[derive(Clone, Copy, Debug, Default)]
struct ScrollBounds {
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
}

#[derive(Clone, Copy, Debug, Default)]
struct ScrollRegion {
    bounds: ScrollBounds,
    can_scroll: u32,
    parent: i32,
    scroll_x: f32,
    scroll_y: f32,
    range_x: f32,
    range_y: f32,
}

const SEMANTIC_STATE_OBSCURED: u32 = 1 << 7;

const MAX_NODES: usize = 16_384;
const MAX_TEXT_BYTES: usize = 4 * 1024 * 1024;

/// Acquire the presented field's existing ViewModel, without cloning its state.
/// Missing ownership fails rather than using root. This read does not invalidate
/// the capture. The caller must free the handle with nux_view_model_instance_free.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_field_view_model_instance(
    player: *const NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    node_id: u32,
    name: NuxStringView,
    out_instance: *mut *mut NuxViewModelInstance,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_instance.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_instance = ptr::null_mut() };
        {
            let _ = (node_id, name);
            let validity = unsafe { nux_player_validate_semantic_snapshot(player, snapshot) };
            if validity != NuxStatus::Ok {
                validity
            } else {
                NuxStatus::NotFound
            }
        }
    })
}

/// Copy the native draft UTF-8 text without a terminator. `name` is the exact
/// native TextInput component name supplied by the release table; `node_id`
/// identifies its TextField in the validated presented snapshot. Resolve only
/// in that field's current occurrence and within its owner subtree. Secure text
/// is returned only through this explicit buffer, never semantic/diagnostic
/// capture. This read does not focus, edit, advance, present or invalidate the
/// snapshot, and does not require action-dispatch clipping eligibility.
/// A null buffer with zero capacity queries the required byte count.
/// Insufficient capacity returns LIMIT_EXCEEDED without copying partial text.
/// Hidden/disabled fields or ancestors and absent targets return NOT_FOUND;
/// stale/foreign snapshots return HANDLE_MISMATCH; ambiguous names return
/// INVALID_ARGUMENT. Existing editable-property compatibility is retained.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_field_string_copy(
    player: *const NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    node_id: u32,
    name: NuxStringView,
    buffer: *mut u8,
    capacity: usize,
    out_length: *mut usize,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_length.is_null() || (buffer.is_null() && capacity != 0) {
            return NuxStatus::NullArgument;
        }
        unsafe {
            *out_length = 0;
        }
        {
            let _ = (node_id, name);
            let validity = unsafe { nux_player_validate_semantic_snapshot(player, snapshot) };
            if validity != NuxStatus::Ok {
                validity
            } else {
                NuxStatus::NotFound
            }
        }
    })
}

/// Edit a presented field's value through its native callback.
/// A changed value invalidates the capture; step/present before another edit.
/// Native bindings perform reverse conversion on their normal settlement path.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_field_string_set(
    player: *mut NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    node_id: u32,
    name: NuxStringView,
    value: NuxStringView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if value.len > 1024 * 1024 {
            return NuxStatus::LimitExceeded;
        }
        let value = match with_utf8_view(value, str::to_owned) {
            Ok(value) => value,
            Err(status) => return status,
        };
        {
            let _ = (node_id, name, value);
            let validity = unsafe { nux_player_validate_semantic_snapshot(player, snapshot) };
            if validity != NuxStatus::Ok {
                validity
            } else {
                NuxStatus::NotFound
            }
        }
    })
}

/// Immutable capture. Text views remain valid until this handle is freed.
/// Like other runtime handles, all access is restricted to the creator thread.
pub struct NuxSemanticSnapshot {
    occurrence: std::rc::Weak<ArtboardOccurrence>,
    render_revision: u64,
    tree_version: u64,
    nodes: Vec<SemanticsDiffNode>,
    actions: Vec<u32>,
    /// Each node's scroll region, beside `nodes`.
    node_regions: Vec<i32>,
    /// At most `MAX_SCROLL_REGIONS`.
    regions: Vec<ScrollRegion>,
    /// nux-engine scroll region handles parallel to `regions` for `EngineOccurrence`.
    engine_scroll_ids: Vec<nux::engine::ScrollId>,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NuxSemanticSnapshotInfo {
    pub struct_size: u32,
    pub render_revision: u64,
    pub tree_version: u64,
    pub node_count: usize,
    /// How many scroll regions nux_semantic_snapshot_scroll_region reads.
    pub scroll_region_count: usize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NuxSemanticNodeView {
    pub struct_size: u32,
    pub id: u32,
    pub parent_id: i32,
    pub sibling_index: u32,
    pub role: u32,
    pub state_flags: u32,
    pub trait_flags: u32,
    pub heading_level: u32,
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub label: NuxStringView,
    pub value: NuxStringView,
    pub hint: NuxStringView,
    /// Bit 0: tap; bit 1: increase; bit 2: decrease. Zero for ineligible nodes.
    pub actions: u32,
    /// The innermost scroll region whose viewport clips this node, as an
    /// index for nux_semantic_snapshot_scroll_region, or -1. A node clipped
    /// away has no actions, so a node with a region and no actions may be
    /// one scrolled out of view.
    pub scroll_region: i32,
}

/// One scroll viewport on screen in a capture.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NuxScrollRegionView {
    pub struct_size: u32,
    /// Its index in this capture.
    pub id: u32,
    /// The viewport's padding box in the space node bounds are in, not
    /// clipped by the regions around it.
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    /// Bit 0: it can scroll toward its top, showing content above; bit 1:
    /// toward its bottom; bit 2: toward its left; bit 3: toward its right.
    /// Each is the scroller's own clamp test for a one point move, so it
    /// agrees with what a drag would do. Directions are on screen, also in
    /// a right-to-left scroller.
    pub can_scroll: u32,
    /// The region this one is inside, always an earlier index, or -1.
    pub parent: i32,
    /// How far its content has moved from its start on each axis, at or
    /// above 0, and the most it can move, in the scroller's own points
    /// (the space a move by nux_player_scroll_region_by is in; it is the
    /// box's space unless a host scales or turns the scroller). While a
    /// move settles, the scroll is where it is going, not where it is
    /// drawn. Zero on an axis the region does not scroll; a looping axis
    /// has an infinite range. A runtime older than these fields leaves
    /// them alone and returns a struct_size of 32.
    pub scroll_x: f32,
    pub scroll_y: f32,
    pub range_x: f32,
    pub range_y: f32,
}

pub const NUX_SEMANTIC_SNAPSHOT_INFO_MIN_SIZE: usize =
    std::mem::offset_of!(NuxSemanticSnapshotInfo, node_count) + std::mem::size_of::<usize>();
pub const NUX_SEMANTIC_NODE_VIEW_MIN_SIZE: usize =
    std::mem::offset_of!(NuxSemanticNodeView, actions) + std::mem::size_of::<u32>();
pub const NUX_SCROLL_REGION_VIEW_MIN_SIZE: usize =
    std::mem::offset_of!(NuxScrollRegionView, parent) + std::mem::size_of::<i32>();

fn copy_nodes(nodes: &[SemanticsDiffNode]) -> Result<Vec<SemanticsDiffNode>, NuxStatus> {
    if nodes.len() > MAX_NODES {
        return Err(NuxStatus::LimitExceeded);
    }
    let mut bytes = 0usize;
    for node in nodes {
        for len in [node.label.len(), node.value.len(), node.hint.len()] {
            bytes = bytes.checked_add(len).ok_or(NuxStatus::LimitExceeded)?;
            if bytes > MAX_TEXT_BYTES {
                return Err(NuxStatus::LimitExceeded);
            }
        }
    }
    Ok(nodes
        .iter()
        .map(|node| SemanticsDiffNode {
            id: node.id,
            role: node.role,
            parent_id: node.parent_id,
            sibling_index: node.sibling_index,
            state_flags: node.state_flags,
            trait_flags: node.trait_flags,
            heading_level: node.heading_level,
            min_x: node.min_x,
            min_y: node.min_y,
            max_x: node.max_x,
            max_y: node.max_y,
            label: node.label.clone(),
            hint: node.hint.clone(),
            value: if node.state_flags & { SEMANTIC_STATE_OBSCURED } != 0 {
                String::new()
            } else {
                node.value.clone()
            },
        })
        .collect())
}

/// Enable semantic tracking for the player's shared artboard occurrence.
/// Call before advancing/presenting. Static, animation, and state-machine
/// players sharing this occurrence observe the same tree.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_enable_semantics(player: *mut NuxPlayer) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            engine.semantics_enabled = true;
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

/// Capture only the current acknowledged presentation. Returns HANDLE_MISMATCH
/// for an unpresented revision and NOT_FOUND until semantics are enabled.
/// At most 16,384 nodes, 4 MiB of source UTF-8 text and 256 scroll regions
/// are accepted; larger trees fail as a whole with LIMIT_EXCEEDED, as do
/// clips past the geometry budget, a scroll region's as a node's. Obscured
/// values are omitted. A scroll region is a scroller that a drag sent
/// through this player would reach, nested artboards and list rows
/// included, listed in tree order. Only a state-machine player sends its
/// pointers on, so a static or linear-animation player's capture has no
/// regions and cannot fail on them. Regions describe this player's
/// pointers, though the capture is valid for every player sharing the
/// occurrence.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_semantic_snapshot(
    player: *const NuxPlayer,
    out_snapshot: *mut *mut NuxSemanticSnapshot,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_snapshot.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_snapshot = ptr::null_mut() };
        let _call = enter_status_handle!(player, HandleKind::Player);
        let player = unsafe { &*player };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Err(status) = player
            .artboard
            .refresh_renderer_domain_invalidation()
            .and_then(|()| player.artboard.refresh_bound_view_model_invalidation())
        {
            player.artboard.poisoned.set(true);
            return status;
        }
        let revision = player.artboard.render_revision.get();
        if revision == 0 || revision != player.artboard.presented_render_revision.get() {
            return NuxStatus::HandleMismatch;
        }
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(engine) = engine_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            if !engine.semantics_enabled {
                return NuxStatus::NotFound;
            }
            let engine_nodes = engine.player.semantic_snapshot();
            let lists_regions = match takes_pointers(player) {
                Ok(takes) => takes,
                Err(status) => return status,
            };
            let engine_regions = if lists_regions {
                let collected = engine.player.scene.scroll_regions();
                if collected.len() > 256 {
                    return NuxStatus::LimitExceeded;
                }
                collected
            } else {
                Vec::new()
            };
            let node_regions: Vec<i32> = engine_nodes
                .iter()
                .map(|n| {
                    engine
                        .player
                        .scene
                        .node_scroll_region(n.node, &engine_regions)
                })
                .collect();
            let actions: Vec<u32> = engine_nodes.iter().map(|n| n.actions).collect();
            let raw_nodes: Vec<SemanticsDiffNode> = engine_nodes
                .into_iter()
                .map(|n| SemanticsDiffNode {
                    id: n.semantic_id,
                    role: n.role,
                    parent_id: n.parent_id as i32,
                    sibling_index: n.sibling_index,
                    state_flags: n.state_flags,
                    trait_flags: n.trait_flags,
                    heading_level: n.heading_level,
                    min_x: n.bounds.min_x,
                    min_y: n.bounds.min_y,
                    max_x: n.bounds.max_x,
                    max_y: n.bounds.max_y,
                    label: n.label,
                    hint: n.hint,
                    value: n.value,
                })
                .collect();
            let nodes = match copy_nodes(&raw_nodes) {
                Ok(nodes) => nodes,
                Err(status) => return status,
            };
            let engine_scroll_ids: Vec<nux::engine::ScrollId> =
                engine_regions.iter().map(|r| r.scroll_id).collect();
            let regions: Vec<ScrollRegion> = engine_regions
                .into_iter()
                .map(|r| ScrollRegion {
                    bounds: ScrollBounds {
                        min_x: r.bounds.min_x,
                        min_y: r.bounds.min_y,
                        max_x: r.bounds.max_x,
                        max_y: r.bounds.max_y,
                    },
                    can_scroll: r.can_scroll,
                    parent: r.parent,
                    scroll_x: r.scroll_x,
                    scroll_y: r.scroll_y,
                    range_x: r.range_x,
                    range_y: r.range_y,
                })
                .collect();
            let snapshot = Box::into_raw(Box::new(NuxSemanticSnapshot {
                occurrence: Rc::downgrade(&player.artboard),
                render_revision: revision,
                tree_version: engine.semantic_version,
                nodes,
                actions,
                node_regions,
                regions,
                engine_scroll_ids,
            }));
            register_handle(snapshot, HandleKind::SemanticSnapshot, player.owner_thread);
            unsafe { *out_snapshot = snapshot };
            return NuxStatus::Ok;
        }
        NuxStatus::RuntimeError
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_semantic_snapshot_free(
    snapshot: *mut NuxSemanticSnapshot,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if snapshot.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(snapshot, HandleKind::SemanticSnapshot) {
            return status;
        }
        unsafe { drop(Box::from_raw(snapshot)) };
        NuxStatus::Ok
    })
}

/// Check that this capture still names this player's current presented
/// occurrence. A readable snapshot may outlive its player, but cannot then
/// authorize interaction or publication on a replacement occurrence.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_validate_semantic_snapshot(
    player: *const NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _player = enter_status_handle!(player, HandleKind::Player);
        let _snapshot = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
        let player = unsafe { &*player };
        let snapshot = unsafe { &*snapshot };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Err(status) = player
            .artboard
            .refresh_renderer_domain_invalidation()
            .and_then(|()| player.artboard.refresh_bound_view_model_invalidation())
        {
            player.artboard.poisoned.set(true);
            return status;
        }
        if !snapshot
            .occurrence
            .upgrade()
            .is_some_and(|occurrence| Rc::ptr_eq(&occurrence, &player.artboard))
            || snapshot.render_revision != player.artboard.render_revision.get()
            || snapshot.render_revision != player.artboard.presented_render_revision.get()
        {
            return NuxStatus::HandleMismatch;
        }
        NuxStatus::Ok
    })
}

/// The semantic node `object` owns in this capture: the node its first
/// SemanticData child makes, found from the object alone, never by label,
/// geometry or an ancestor. `object` is a scene object, as
/// `nux_player_island_frames` reads a box, so a host gives the platform
/// view it places over a box that box's place in the one reading order.
/// Any role is answered; the capture carries the node's role.
/// Checked in order: a NULL `out_node_id`, then `object`, which answers as
/// the island read's boxes do (NULL_ARGUMENT, INVALID_STRUCT_SIZE, and
/// INVALID_ARGUMENT for an `object_kind` this runtime does not know), then
/// `player` and `snapshot`. Stale captures return HANDLE_MISMATCH: the
/// capture must name this player's current presentation, as
/// `nux_player_validate_semantic_snapshot` checks. NOT_FOUND when `object`
/// names nothing, has no SemanticData child, or its node is not in the
/// capture, as a hidden node or one under something collapsed is not.
/// `*out_node_id` is 0 unless the call returns OK. Changes nothing.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_semantic_node_for_object(
    player: *const NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    object: *const NuxSceneObject,
    out_node_id: *mut u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_node_id.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_node_id = 0 };
        let object = match unsafe { read_scene_object(object) } {
            Ok(object) => object,
            Err(status) => return status,
        };
        let validity = unsafe { nux_player_validate_semantic_snapshot(player, snapshot) };
        if validity != NuxStatus::Ok {
            return validity;
        }
        let _player = enter_status_handle!(player, HandleKind::Player);
        let _snapshot = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
        let player = unsafe { &*player };
        let snapshot = unsafe { &*snapshot };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(engine) = engine_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            if engine.semantic_version != snapshot.tree_version {
                return NuxStatus::HandleMismatch;
            }
            let Some(obj_ref) = super::engine_backend::scene_object_to_engine_ref(&object) else {
                return NuxStatus::NotFound;
            };
            let Some(id) = engine.player.scene.semantic_id_for_object(obj_ref) else {
                return NuxStatus::NotFound;
            };
            if id == 0 || !snapshot.nodes.iter().any(|node| node.id == id) {
                return NuxStatus::NotFound;
            }
            unsafe { *out_node_id = id };
            return NuxStatus::Ok;
        }
        NuxStatus::NotFound
    })
}

/// Associate an exact-name root text run with its presented semantic text-field node.
/// The lookup uses the same root scope as text mutation and the native text owner
/// or its enclosing field ancestors, never labels or geometry.
/// Missing/non-field/hidden nodes return NOT_FOUND; ambiguous names or owners return
/// INVALID_ARGUMENT. Stale captures return HANDLE_MISMATCH. No text value is read.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_semantic_node_for_text_run(
    player: *const NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    name: NuxStringView,
    out_node_id: *mut u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if out_node_id.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_node_id = 0 };
        if name.len > 4096 {
            return NuxStatus::LimitExceeded;
        }
        let name = match with_utf8_view(name, str::to_owned) {
            Ok(name) if !name.is_empty() => name,
            Ok(_) => return NuxStatus::InvalidArgument,
            Err(status) => return status,
        };
        let validity = unsafe { nux_player_validate_semantic_snapshot(player, snapshot) };
        if validity != NuxStatus::Ok {
            return validity;
        }
        let _player = enter_status_handle!(player, HandleKind::Player);
        let _snapshot = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
        let player = unsafe { &*player };
        let snapshot = unsafe { &*snapshot };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(engine) = engine_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            if engine.semantic_version != snapshot.tree_version {
                return NuxStatus::HandleMismatch;
            }
            return match engine.player.scene.semantic_id_for_text_run(&name) {
                Ok(id) => {
                    if snapshot.nodes.iter().any(|n| n.id == id) {
                        unsafe { *out_node_id = id };
                        NuxStatus::Ok
                    } else {
                        NuxStatus::NotFound
                    }
                }
                Err(nux::engine::EngineTextGeometryError::NotFound) => NuxStatus::NotFound,
                Err(nux::engine::EngineTextGeometryError::Ambiguous) => NuxStatus::InvalidArgument,
            };
        }
        NuxStatus::NotFound
    })
}

/// Queue an authored semantic listener action: 0 tap, 1 increase, 2 decrease.
/// The host must subsequently step its occurrence's players and handle their
/// normal output journals. This does not execute a host command directly.
/// Stale captures return HANDLE_MISMATCH; absent or ineligible actions return
/// NOT_FOUND. Successful enqueue invalidates the capture for further actions.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_queue_semantic_action(
    player: *mut NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    node_id: u32,
    action: u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if action > 2 {
            return NuxStatus::InvalidArgument;
        }
        let validity = unsafe { nux_player_validate_semantic_snapshot(player, snapshot) };
        if validity != NuxStatus::Ok {
            return validity;
        }
        let _player = enter_status_handle!(player, HandleKind::Player);
        let _snapshot = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
        let player = unsafe { &*player };
        let snapshot = unsafe { &*snapshot };
        let _occurrence = match enter_occurrence(&player.artboard) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        if !snapshot.nodes.iter().any(|node| node.id == node_id) {
            return NuxStatus::NotFound;
        }
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            if engine.semantic_version != snapshot.tree_version {
                return NuxStatus::HandleMismatch;
            }
            return match engine.player.scene.queue_semantic_action(node_id, action) {
                Some(true) => {
                    if let Err(status) = player.artboard.invalidate_render() {
                        return status;
                    }
                    NuxStatus::Ok
                }
                Some(false) | None => NuxStatus::NotFound,
            };
        }
        NuxStatus::NotFound
    })
}

/// Whether `player` sends a step's pointers on, and so lists scroll
/// regions: only a state-machine player does. `PagePlayer::operation`
/// applies pointers in its `Playback::StateMachine` arm and answers any
/// other playback with no hit. Restated, because that arm binds the machine
/// and offers no predicate to share. REENTRANT_CALL while the player is in
/// use.
fn takes_pointers(player: &NuxPlayer) -> Result<bool, NuxStatus> {
    if player.artboard.engine.is_some() {
        return Ok(true);
    }
    Ok(false)
}

/// Run `move_content` on a presented capture's occurrence and fold whether
/// it moved anything into presentation: a move invalidates the capture, and
/// no move leaves it valid. A capture is keyed by the occurrence, which
/// every player over one artboard instance shares, so it may have been
/// taken by another player than `player`: `move_content` acts as `player`,
/// the one the call was sent to, never as the capture's taker. The next render revision is checked first, so
/// a move is never made that could not be presented.
unsafe fn move_presented_content(
    player: *mut NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    out_moved: *mut bool,
    move_content: impl FnOnce(&NuxPlayer, &NuxSemanticSnapshot) -> Result<bool, NuxStatus>,
) -> NuxStatus {
    if out_moved.is_null() {
        return NuxStatus::NullArgument;
    }
    unsafe { *out_moved = false };
    let validity = unsafe { nux_player_validate_semantic_snapshot(player, snapshot) };
    if validity != NuxStatus::Ok {
        return validity;
    }
    let _player = enter_status_handle!(player, HandleKind::Player);
    let _snapshot = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
    let player = unsafe { &*player };
    let snapshot = unsafe { &*snapshot };
    let _occurrence = match enter_occurrence(&player.artboard) {
        Ok(guard) => guard,
        Err(status) => return status,
    };
    if let Err(status) = player.artboard.next_render_revision() {
        return status;
    }
    let moved = match move_content(player, snapshot) {
        Ok(moved) => moved,
        Err(status) => return status,
    };
    let status = player.artboard.commit_runtime_change_or_poison(moved);
    if status == NuxStatus::Ok {
        unsafe { *out_moved = moved };
    }
    status
}

/// Bring a captured node into view: every scroller above it, nested
/// scrollers and the used components and list rows hosting it included,
/// moves by the smallest amount that shows it, as the engine's own focus
/// reveal moves them (snapped where a scroller snaps). Nothing is focused
/// and no listener hears it. A scroller with physics that animates to a
/// target (elastic) animates there; one without physics, or with physics
/// that cannot (clamped), moves at once, and on a static player
/// (`nux_player_new_static`), whose steps pass no time, every scroller
/// moves at once, also with a capture another player over the same
/// artboard instance took. Either way a capture taken after the next
/// presented step reports the scroller's target in its region's scroll,
/// though the node's box shows where it is drawn, in flight until the move
/// settles; the step's scheduling stays unsettled until then.
///
/// The node must be in the capture's tree and not hidden; unlike an action
/// it may be clipped, transparent or disabled. Each scroller's move is
/// worked out from where the node is drawn, before the scrollers inside it
/// move, so a node in a nested scroller may need a second reveal, after the
/// first settles, to show whole. Reveal again only once the step reports
/// itself settled: a reveal while a scroller settles adds the node's
/// remaining travel to where the scroller is going, as the engine's focus
/// reveal does, and overshoots. `out_moved` answers whether any scroller
/// moved: false for a node already in view or under no scroller. A move
/// invalidates the capture; no move leaves it valid.
///
/// Stale captures return HANDLE_MISMATCH; an unknown, hidden or boundary
/// node returns NOT_FOUND.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_reveal_semantic_node(
    player: *mut NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    node_id: u32,
    out_moved: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || unsafe {
        move_presented_content(player, snapshot, out_moved, |player, snapshot| {
            if !snapshot.nodes.iter().any(|node| node.id == node_id) {
                return Err(NuxStatus::NotFound);
            }
            if let Some(engine_cell) = player.artboard.engine.as_ref() {
                let mut engine = engine_cell
                    .try_borrow_mut()
                    .map_err(|_| NuxStatus::ReentrantCall)?;
                if engine.semantic_version != snapshot.tree_version {
                    return Err(NuxStatus::HandleMismatch);
                }
                let moved = engine
                    .player
                    .scene
                    .reveal_semantic_node(node_id)
                    .ok_or(NuxStatus::NotFound)?;
                return Ok(moved);
            }
            Err(NuxStatus::NotFound)
        })
    })
}

/// Move a captured scroll region's content by `dx`, `dy` points in the
/// scroller's own space, the sense of a scroll wheel's delta: a negative
/// `dy` moves the content up, showing what is below, and a negative `dx`
/// moves it left, showing what is to the right, also in a right-to-left
/// scroller. A move along an axis the region does not scroll is ignored.
/// It starts from where the content is going (the region's scroll), is
/// clamped to the region's range, and moves as a reveal does: animated
/// with elastic physics, at once otherwise. Only a state-machine player
/// lists regions, so on any other a region returns NOT_FOUND, also with a
/// capture another player over the same artboard instance took. `out_moved`
/// is false when the clamp leaves it where it is going, so at an end a
/// move further past it answers false. A move invalidates the capture; no
/// move leaves it valid.
///
/// Stale captures return HANDLE_MISMATCH; a region past the capture's
/// `scroll_region_count` returns NOT_FOUND; a delta that is not finite
/// returns INVALID_ARGUMENT.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_scroll_region_by(
    player: *mut NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    region: u32,
    dx: f32,
    dy: f32,
    out_moved: *mut bool,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if !out_moved.is_null() {
            unsafe { *out_moved = false };
        }
        if !dx.is_finite() || !dy.is_finite() {
            return NuxStatus::InvalidArgument;
        }
        unsafe {
            move_presented_content(player, snapshot, out_moved, |player, snapshot| {
                // Another player's capture validates here too (it is keyed
                // by the shared occurrence); a player that lists no regions
                // has none to move, whoever took the capture.
                if !takes_pointers(player)? {
                    return Err(NuxStatus::NotFound);
                }
                if let Some(engine_cell) = player.artboard.engine.as_ref() {
                    let &scroll_id = snapshot
                        .engine_scroll_ids
                        .get(region as usize)
                        .ok_or(NuxStatus::NotFound)?;
                    let mut engine = engine_cell
                        .try_borrow_mut()
                        .map_err(|_| NuxStatus::ReentrantCall)?;
                    return Ok(engine.player.scene.scroll_region_by(scroll_id, dx, dy));
                }
                Err(NuxStatus::NotFound)
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_semantic_snapshot_info(
    snapshot: *const NuxSemanticSnapshot,
    out_info: *mut NuxSemanticSnapshotInfo,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
        let snapshot = unsafe { &*snapshot };
        let value = NuxSemanticSnapshotInfo {
            struct_size: std::mem::size_of::<NuxSemanticSnapshotInfo>() as u32,
            render_revision: snapshot.render_revision,
            tree_version: snapshot.tree_version,
            node_count: snapshot.nodes.len(),
            scroll_region_count: snapshot.regions.len(),
        };
        unsafe { write_caller_struct(out_info, &value, NUX_SEMANTIC_SNAPSHOT_INFO_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_semantic_snapshot_node(
    snapshot: *const NuxSemanticSnapshot,
    index: usize,
    out_node: *mut NuxSemanticNodeView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
        let snapshot = unsafe { &*snapshot };
        let Some(node) = snapshot.nodes.get(index) else {
            return NuxStatus::NotFound;
        };
        let string = |value: &str| NuxStringView {
            data: value.as_ptr().cast(),
            len: value.len(),
        };
        let (Some(&actions), Some(&scroll_region)) = (
            snapshot.actions.get(index),
            snapshot.node_regions.get(index),
        ) else {
            return NuxStatus::NotFound;
        };
        let value = NuxSemanticNodeView {
            struct_size: std::mem::size_of::<NuxSemanticNodeView>() as u32,
            id: node.id,
            parent_id: node.parent_id,
            sibling_index: node.sibling_index,
            role: node.role,
            state_flags: node.state_flags,
            trait_flags: node.trait_flags,
            heading_level: node.heading_level,
            min_x: node.min_x,
            min_y: node.min_y,
            max_x: node.max_x,
            max_y: node.max_y,
            label: string(&node.label),
            value: string(&node.value),
            hint: string(&node.hint),
            actions,
            scroll_region,
        };
        unsafe { write_caller_struct(out_node, &value, NUX_SEMANTIC_NODE_VIEW_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}

/// Read scroll region `index` of a capture, below its info's
/// `scroll_region_count`; NOT_FOUND past it.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_semantic_snapshot_scroll_region(
    snapshot: *const NuxSemanticSnapshot,
    index: usize,
    out_view: *mut NuxScrollRegionView,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
        let snapshot = unsafe { &*snapshot };
        let Some(region) = snapshot.regions.get(index) else {
            return NuxStatus::NotFound;
        };
        let value = NuxScrollRegionView {
            struct_size: std::mem::size_of::<NuxScrollRegionView>() as u32,
            id: index as u32,
            min_x: region.bounds.min_x,
            min_y: region.bounds.min_y,
            max_x: region.bounds.max_x,
            max_y: region.bounds.max_y,
            can_scroll: region.can_scroll,
            parent: region.parent,
            scroll_x: region.scroll_x,
            scroll_y: region.scroll_y,
            range_x: region.range_x,
            range_y: region.range_y,
        };
        unsafe { write_caller_struct(out_view, &value, NUX_SCROLL_REGION_VIEW_MIN_SIZE) }
            .map_or_else(|status| status, |()| NuxStatus::Ok)
    })
}
