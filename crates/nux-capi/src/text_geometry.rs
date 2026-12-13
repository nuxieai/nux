//! Frame-qualified geometry for native editors over text runs and input occurrences.

use super::*;

/// Copied geometry; never contains text, glyphs, or pointers into the scene.
/// Matrices use [a, b, c, d, tx, ty]: x' = a*x + c*y + tx.
/// `world_transform` maps the text's local layout box into artboard space.
/// `content_transform` additionally includes runtime text fitting/alignment.
/// Bounds are the local layout box, including authored origin/baseline offset;
/// they are not the ink bounds and must use `world_transform`.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NuxTextRunGeometry {
    pub struct_size: u32,
    pub render_revision: u64,
    pub world_transform: [f32; 6],
    pub content_transform: [f32; 6],
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    /// Canonical 0/1. Zero means there is no LayoutComponent ancestor.
    pub has_layout_ancestor: u32,
    /// Nearest LayoutComponent ancestor, excluding the text itself. All fields
    /// below are zero when absent. This is a structural relationship, not a
    /// semantic field association or an axis-aligned world bounding box.
    pub layout_ancestor_transform: [f32; 6],
    pub layout_ancestor_min_x: f32,
    pub layout_ancestor_min_y: f32,
    pub layout_ancestor_max_x: f32,
    pub layout_ancestor_max_y: f32,
    /// Canonical 0/1. Empty or unshaped text has no first baseline.
    pub has_first_baseline: u32,
    /// First logical line's baseline y in shaped-content coordinates. Map
    /// through content_transform; zero when has_first_baseline is zero.
    pub first_baseline: f32,
}

pub const NUX_TEXT_RUN_GEOMETRY_MIN_SIZE: usize =
    std::mem::offset_of!(NuxTextRunGeometry, first_baseline) + std::mem::size_of::<f32>();

/// Native TextInput geometry for an exact presented semantic occurrence.
/// The transform maps input-local coordinates into the root artboard, including
/// nested placement. Bounds describe shaped text, NOT the field container;
/// When present, layout_ancestor_* supplies the affine field layout box.
/// Semantic bounds describe an axis-aligned interaction box, not local layout.
/// Contains no editable text, glyph identifiers, or native selection state.
/// With a host-owned content ScrollConstraint, geometry is the unscrolled
/// editing basis and layout_ancestor_* is its stationary viewport. Native
/// editors apply their own content offset; feeding it back here would scroll
/// the UIKit control a second time.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NuxTextInputGeometry {
    pub struct_size: u32,
    pub render_revision: u64,
    pub world_transform: [f32; 6],
    pub min_x: f32,
    pub min_y: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub has_first_baseline: u32,
    pub first_baseline: f32,
    pub obscured: u32,
    pub multiline: u32,
    /// Nearest layout ancestor, in its own local coordinates. The transform
    /// includes nested occurrence placement; semantic bounds are only an AABB.
    pub has_layout_ancestor: u32,
    pub layout_ancestor_transform: [f32; 6],
    pub layout_ancestor_min_x: f32,
    pub layout_ancestor_min_y: f32,
    pub layout_ancestor_max_x: f32,
    pub layout_ancestor_max_y: f32,
}

pub const NUX_TEXT_INPUT_GEOMETRY_MIN_SIZE: usize =
    std::mem::offset_of!(NuxTextInputGeometry, layout_ancestor_max_y) + std::mem::size_of::<f32>();

// Match TextInput::on_added_clean's upstream input -> layout -> content
// relationship. Never search arbitrary ancestors and scroll an enclosing page.

/// Synchronize a native editor's content displacement with the input's existing
/// ScrollConstraint. Positive offsets move content left/up, in artboard-local
/// content units (not device pixels). The field viewport remains fixed.
/// This changes presentation only: no text, binding, cursor, or response write.
/// A changed offset invalidates the capture; step/present before another write.
/// Returns NotFound for legacy fields or inputs without a content constraint.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_text_input_content_offset_set(
    player: *mut NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    node_id: u32,
    name: NuxStringView,
    offset_x: f32,
    offset_y: f32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if !offset_x.is_finite() || !offset_y.is_finite() {
            return NuxStatus::InvalidArgument;
        }
        let validity =
            unsafe { semantic_snapshot::nux_player_validate_semantic_snapshot(player, snapshot) };
        if validity == NuxStatus::Ok
            && !player.is_null()
            && !snapshot.is_null()
            && unsafe { (&*player).artboard.engine.is_some() }
        {
            if name.len > 4096 {
                return NuxStatus::LimitExceeded;
            }
            let name = match with_utf8_view(name, str::to_owned) {
                Ok(n) if !n.is_empty() => n,
                Ok(_) => return NuxStatus::InvalidArgument,
                Err(status) => return status,
            };
            let _player = enter_status_handle!(player, HandleKind::Player);
            let _snapshot = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
            let player = unsafe { &*player };
            let _occurrence = match enter_occurrence(&player.artboard) {
                Ok(guard) => guard,
                Err(status) => return status,
            };
            let Some(engine_cell) = player.artboard.engine.as_ref() else {
                return NuxStatus::NotFound;
            };
            let Ok(mut engine) = engine_cell.try_borrow_mut() else {
                return NuxStatus::ReentrantCall;
            };
            return match engine
                .player
                .scene
                .set_text_input_content_offset(node_id, &name, offset_x, offset_y)
            {
                Ok(true) => player
                    .artboard
                    .invalidate_render()
                    .err()
                    .unwrap_or(NuxStatus::Ok),
                Ok(false) => NuxStatus::Ok,
                Err(nuxie::engine::EngineTextGeometryError::NotFound) => NuxStatus::NotFound,
                Err(nuxie::engine::EngineTextGeometryError::Ambiguous) => {
                    NuxStatus::InvalidArgument
                }
            };
        }
        {
            if validity != NuxStatus::Ok {
                validity
            } else {
                NuxStatus::NotFound
            }
        }
    })
}

/// Read settled native TextInput geometry for the same presented field used by
/// field_string_copy/set. Stale/foreign snapshots are rejected. Does not focus,
/// advance, edit, or start a runtime selection session. Output changes only on
/// success. CustomPropertyString endpoints have no native input geometry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_text_input_geometry(
    player: *const NuxPlayer,
    snapshot: *const NuxSemanticSnapshot,
    node_id: u32,
    name: NuxStringView,
    out_geometry: *mut NuxTextInputGeometry,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || unsafe {
        if !player.is_null() && !snapshot.is_null() && (&*player).artboard.engine.is_some() {
            let validity =
                semantic_snapshot::nux_player_validate_semantic_snapshot(player, snapshot);
            if validity != NuxStatus::Ok {
                return validity;
            }
            if name.len > 4096 {
                return NuxStatus::LimitExceeded;
            }
            let name = match with_utf8_view(name, str::to_owned) {
                Ok(n) if !n.is_empty() => n,
                Ok(_) => return NuxStatus::InvalidArgument,
                Err(status) => return status,
            };
            let _player = enter_status_handle!(player, HandleKind::Player);
            let _snapshot = enter_status_handle!(snapshot, HandleKind::SemanticSnapshot);
            let player = &*player;
            let _occurrence = match enter_occurrence(&player.artboard) {
                Ok(guard) => guard,
                Err(status) => return status,
            };
            let Some(engine_cell) = player.artboard.engine.as_ref() else {
                return NuxStatus::NotFound;
            };
            let Ok(engine) = engine_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            let geom = match engine.player.scene.text_input_geometry(node_id, &name) {
                Ok(g) => g,
                Err(nuxie::engine::EngineTextGeometryError::NotFound) => {
                    return NuxStatus::NotFound;
                }
                Err(nuxie::engine::EngineTextGeometryError::Ambiguous) => {
                    return NuxStatus::InvalidArgument;
                }
            };
            let mut value = NuxTextInputGeometry {
                struct_size: std::mem::size_of::<NuxTextInputGeometry>() as u32,
                render_revision: player.artboard.render_revision.get(),
                world_transform: *geom.world.values(),
                min_x: geom.bounds.min_x,
                min_y: geom.bounds.min_y,
                max_x: geom.bounds.max_x,
                max_y: geom.bounds.max_y,
                has_first_baseline: u32::from(geom.first_baseline.is_some()),
                first_baseline: geom.first_baseline.unwrap_or(0.0),
                obscured: u32::from(geom.obscured),
                multiline: u32::from(geom.multiline),
                ..Default::default()
            };
            if let Some((anc_t, anc_b)) = geom.layout_ancestor {
                value.has_layout_ancestor = 1;
                value.layout_ancestor_transform = *anc_t.values();
                value.layout_ancestor_min_x = anc_b.min_x;
                value.layout_ancestor_min_y = anc_b.min_y;
                value.layout_ancestor_max_x = anc_b.max_x;
                value.layout_ancestor_max_y = anc_b.max_y;
            }
            return write_caller_struct(out_geometry, &value, NUX_TEXT_INPUT_GEOMETRY_MIN_SIZE)
                .map_or_else(|status| status, |()| NuxStatus::Ok);
        }
        {
            let _ = (node_id, name, out_geometry);
            semantic_snapshot::nux_player_validate_semantic_snapshot(player, snapshot)
        }
    })
}

/// Read a root text run's settled geometry from the state named by `step`.
/// The successful step must belong to this player's artboard occurrence and
/// still name its current render revision. A mutation requires another step;
/// stale/foreign results return HANDLE_MISMATCH. No presentation acknowledgement
/// is required: hosts can capture this beside pixels before publishing a frame.
/// Hosts must publish/discard both using the returned render revision.
/// Exact duplicate names return INVALID_ARGUMENT; absent names return NOT_FOUND.
/// Output is written only on success. This call does not advance or mutate text.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_text_run_geometry(
    player: *const NuxPlayer,
    step: *const NuxPlayerStepResult,
    name: NuxStringView,
    out_geometry: *mut NuxTextRunGeometry,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _player = enter_status_handle!(player, HandleKind::Player);
        let _step = enter_status_handle!(step, HandleKind::PlayerStepResult);
        let player = unsafe { &*player };
        let step = unsafe { &*step };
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
        if step.status != NuxStatus::Ok
            || !step
                .occurrence
                .upgrade()
                .is_some_and(|owner| Rc::ptr_eq(&owner, &player.artboard))
            || step.scheduling.render_revision == 0
            || step.scheduling.render_revision != player.artboard.render_revision.get()
        {
            return NuxStatus::HandleMismatch;
        }
        if name.len > 4096 {
            return NuxStatus::LimitExceeded;
        }
        let name = match with_utf8_view(name, str::to_owned) {
            Ok(name) if !name.is_empty() => name,
            Ok(_) => return NuxStatus::InvalidArgument,
            Err(status) => return status,
        };
        if let Some(engine_cell) = player.artboard.engine.as_ref() {
            let Ok(engine) = engine_cell.try_borrow() else {
                return NuxStatus::ReentrantCall;
            };
            let geom = match engine.player.scene.text_run_geometry(&name) {
                Ok(g) => g,
                Err(nuxie::engine::EngineTextGeometryError::NotFound) => {
                    return NuxStatus::NotFound;
                }
                Err(nuxie::engine::EngineTextGeometryError::Ambiguous) => {
                    return NuxStatus::InvalidArgument;
                }
            };
            let mut value = NuxTextRunGeometry {
                struct_size: std::mem::size_of::<NuxTextRunGeometry>() as u32,
                render_revision: step.scheduling.render_revision,
                world_transform: *geom.world.values(),
                content_transform: *geom.content.values(),
                min_x: geom.bounds.min_x,
                min_y: geom.bounds.min_y,
                max_x: geom.bounds.max_x,
                max_y: geom.bounds.max_y,
                has_first_baseline: u32::from(geom.first_baseline.is_some()),
                first_baseline: geom.first_baseline.unwrap_or(0.0),
                ..Default::default()
            };
            if let Some((anc_t, anc_b)) = geom.layout_ancestor {
                value.has_layout_ancestor = 1;
                value.layout_ancestor_transform = *anc_t.values();
                value.layout_ancestor_min_x = anc_b.min_x;
                value.layout_ancestor_min_y = anc_b.min_y;
                value.layout_ancestor_max_x = anc_b.max_x;
                value.layout_ancestor_max_y = anc_b.max_y;
            }
            return unsafe {
                write_caller_struct(out_geometry, &value, NUX_TEXT_RUN_GEOMETRY_MIN_SIZE)
            }
            .map_or_else(|status| status, |()| NuxStatus::Ok);
        }
        { NuxStatus::NotFound }
    })
}
