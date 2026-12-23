//! Shared decoder admission and safe reclamation for platform SDK hosts.
use super::*;
use nux::video::resources::{Allocation, DecoderBudget, DecoderRequest, allocate};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NuxVideoDecoderBudget {
    pub struct_size: u32,
    pub max_players: u32,
    pub managed_players: u32,
    pub hardware_players: u32,
    pub managed_pixels_per_second: u64,
    pub software_pixels_per_second: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct NuxVideoDecoderRequest {
    pub struct_size: u32,
    pub id: u64,
    pub pixels_per_second: u64,
    pub priority: u32,
    /// Visible=1, hardware supported=2, software supported=4, platform managed=8.
    pub flags: u32,
}

/// Allocate a host-measured budget across visible video occurrences. Higher
/// priorities win; IDs break ties. This does not create or mutate decoders.
/// Output has one value per input, in input order: hardware=0, software=1,
/// poster=2, platform-managed=3. IDs must be unique and count <= 65536.
/// Hardware/managed/software availability and pixel rates come from the host,
/// not the renderer. A platform-managed allocation makes no hardware claim.
/// The host closes denied/replaced decoders before opening admitted ones.
/// Arrays must have count readable/writable elements; output is unchanged on
/// validation failure. Empty arrays may be null. Each struct_size equals sizeof its declared type.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_video_allocate_decoders(
    requests: *const NuxVideoDecoderRequest,
    count: usize,
    budget: *const NuxVideoDecoderBudget,
    out_allocations: *mut u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if budget.is_null() || (count > 0 && (requests.is_null() || out_allocations.is_null())) {
            return NuxStatus::NullArgument;
        }
        if count > 65_536 {
            return NuxStatus::LimitExceeded;
        }
        let budget = unsafe { *budget };
        if budget.struct_size as usize != size_of::<NuxVideoDecoderBudget>() {
            return NuxStatus::InvalidArgument;
        }
        if count == 0 {
            return NuxStatus::Ok;
        }
        let input = match unsafe { super::borrowed_slice(requests, count) } {
            Ok(input) => input,
            Err(status) => return status,
        };
        let mut id_indices = Vec::with_capacity(count);
        let mut decoded = Vec::with_capacity(count);
        for (idx, request) in input.iter().enumerate() {
            if request.struct_size as usize != size_of::<NuxVideoDecoderRequest>()
                || request.flags & !15 != 0
            {
                return NuxStatus::InvalidArgument;
            }
            id_indices.push((request.id, idx));
            decoded.push(DecoderRequest {
                id: request.id,
                priority: request.priority,
                visible: request.flags & 1 != 0,
                hardware_supported: request.flags & 2 != 0,
                software_supported: request.flags & 4 != 0,
                managed_supported: request.flags & 8 != 0,
                pixels_per_second: request.pixels_per_second,
            });
        }
        nux::render_api::compact_sort::sort_unstable_by_key(&mut id_indices, |&(id, _)| id);
        if id_indices
            .windows(2)
            .any(|pair| matches!(pair, [a, b] if a.0 == b.0))
        {
            return NuxStatus::InvalidArgument;
        }
        // Compute every result before touching caller memory (input may alias output).
        let mut output = vec![2u32; count];
        for (id, allocation) in allocate(
            &decoded,
            DecoderBudget {
                max_players: budget.max_players as usize,
                managed_players: budget.managed_players as usize,
                hardware_players: budget.hardware_players as usize,
                managed_pixels_per_second: budget.managed_pixels_per_second,
                software_pixels_per_second: budget.software_pixels_per_second,
            },
        ) {
            if let Ok(pos) = id_indices.binary_search_by_key(&id, |&(key, _)| key)
                && let Some(&(_, orig_idx)) = id_indices.get(pos)
                && let Some(slot) = output.get_mut(orig_idx)
            {
                *slot = match allocation {
                    Allocation::Hardware => 0,
                    Allocation::Software => 1,
                    Allocation::Poster => 2,
                    Allocation::PlatformManaged => 3,
                };
            }
        }
        unsafe {
            std::ptr::copy_nonoverlapping(output.as_ptr(), out_allocations, count);
        }
        NuxStatus::Ok
    })
}

/// After synchronously closing an occurrence's decoder, invalidate its old
/// callbacks and clear its frame while retaining position/settings/play intent.
/// blocked=1 selects its poster and resource suspension; blocked=0 releases only
/// that suspension. Other lifecycle suspensions remain. The returned generation
/// must be used by the replacement decoder. Do not call this on every frame:
/// call once per decoder retirement/admission transition, after draining commands.
/// A later ready observation seeks to the retained position before playing.
/// Pictures the replacement presents before that ready are ignored.
/// Failed/disposed occurrences cannot be revived. Output is unchanged on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_reclaim_decoder(
    player: *const NuxPlayer,
    component_id: usize,
    blocked: u32,
    out_generation: *mut u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        video::status(video::with_video_target(
            player,
            component_id,
            |target, occurrence| {
                if out_generation.is_null() {
                    return Err(NuxStatus::NullArgument);
                }
                if blocked > 1 {
                    return Err(NuxStatus::InvalidArgument);
                }
                let generation = match target {
                    video::VideoTarget::Engine(engine_cell, id) => {
                        let mut engine = engine_cell
                            .try_borrow_mut()
                            .map_err(|_| NuxStatus::ReentrantCall)?;
                        let entry = engine
                            .player
                            .scene
                            .videos
                            .video_mut(id)
                            .ok_or(NuxStatus::NotFound)?;
                        entry.decoder_generation = entry.decoder_generation.wrapping_add(1);
                        entry.frame_image = None;
                        entry.decoder_generation
                    }
                };
                occurrence.commit_runtime_change(true)?;
                unsafe {
                    *out_generation = generation;
                }
                Ok(())
            },
        ))
    })
}
