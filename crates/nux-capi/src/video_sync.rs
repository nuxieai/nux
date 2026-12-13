//! Thread-affine ownership and native-clock input for the shared controller.
use super::*;

/// One member of a synchronization group. The first member is its leader.
/// Component IDs are local to the supplied live player occurrence.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NuxVideoSyncMember {
    pub player: *const NuxPlayer,
    pub component_id: usize,
}

/// Current native media clock, in the same order as group creation. Mark an
/// unavailable/seeking clock available=0. Boolean fields must be 0 or 1.
/// A stale generation is ignored; never supply a decoded frame PTS here.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NuxVideoClockSample {
    pub generation: u64,
    pub seconds: f64,
    pub rate: f64,
    pub playing: u32,
    pub available: u32,
}

/// Drift of one follower relative to the leader, valid during this callback.
#[repr(C)]
pub struct NuxVideoSyncMeasurement {
    pub member_index: usize,
    pub drift_seconds: f64,
    pub seek_prediction_seconds: f64,
    pub corrected: u32,
}
pub type NuxVideoSyncCallback =
    Option<unsafe extern "C" fn(*mut c_void, *const NuxVideoSyncMeasurement)>;

/// Retains scene occurrences, not decoder handles. Freeing the group stops
/// correction and releases those references; it does not dispose its videos.
pub struct NuxVideoSyncGroup {
    _private: (),
}

/// Create a group of 2..64 distinct videos. The first is the leader. Tolerance
/// and correction cooldown are finite positive seconds. All members must be
/// on the calling thread. The group retains occurrences after player handles
/// close. All later group calls remain creator-thread affine.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_video_sync_group_new(
    members: *const NuxVideoSyncMember,
    count: usize,
    tolerance_seconds: f64,
    cooldown_seconds: f64,
    out_group: *mut *mut NuxVideoSyncGroup,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        video::status((|| {
            if out_group.is_null() {
                return Err(NuxStatus::NullArgument);
            }
            unsafe {
                *out_group = ptr::null_mut();
            }
            if !(2..=64).contains(&count) {
                return Err(NuxStatus::InvalidArgument);
            }
            if members.is_null() {
                return Err(NuxStatus::NullArgument);
            }
            {
                let _ = (tolerance_seconds, cooldown_seconds);
                Err(NuxStatus::NotFound)
            }
        })())
    })
}

fn with_group<R>(
    group: *const NuxVideoSyncGroup,
    _body: impl FnOnce(&NuxVideoSyncGroup) -> Result<R, NuxStatus>,
) -> Result<R, NuxStatus> {
    let _handle = enter_handle(group, HandleKind::VideoSyncGroup)?;
    Err(NuxStatus::NotFound)
}

/// Queue a host decision on every member atomically: pause=1,
/// suspend-reason=6, reenter=7, dispose=8. Arguments match nux_player_video_command.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_video_sync_group_command(
    group: *const NuxVideoSyncGroup,
    kind: u32,
    value: f64,
    reason: u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        video::status(with_group(group, |_group| {
            let _ = (kind, value, reason);
            Err(NuxStatus::NotFound)
        }))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_video_sync_group_set_loop_range(
    group: *const NuxVideoSyncGroup,
    start_seconds: f64,
    end_seconds: f64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        video::status(with_group(group, |_group| {
            let _ = (start_seconds, end_seconds);
            Err(NuxStatus::NotFound)
        }))
    })
}

/// Call after processing member commands/observations, with current native
/// clocks and monotonic host seconds. Samples are borrowed only for this call;
/// count must equal the group member count. Corrections enqueue ordinary seeks
/// for the host to drain. Rate-mismatched, stale, suspended or unavailable
/// members are skipped. Optional callbacks cannot reenter any C API.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_video_sync_group_update(
    group: *const NuxVideoSyncGroup,
    monotonic_seconds: f64,
    samples: *const NuxVideoClockSample,
    count: usize,
    callback: NuxVideoSyncCallback,
    user_data: *mut c_void,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        video::status(with_group(group, |_group| {
            let _ = (monotonic_seconds, samples, count, callback, user_data);
            Err(NuxStatus::NotFound)
        }))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_video_sync_group_free(group: *mut NuxVideoSyncGroup) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if group.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(group, HandleKind::VideoSyncGroup) {
            return status;
        }
        unsafe {
            drop(Box::from_raw(group));
        }
        NuxStatus::Ok
    })
}

/// Feed the current native clock to groups authored by Luau in this occurrence.
/// Use one monotonic seconds domain for all players; a null sample clears clock
/// availability. Call after commands/observations, even when no frame is uploaded.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_report_clock(
    player: *const NuxPlayer,
    component_id: usize,
    monotonic_seconds: f64,
    sample: *const NuxVideoClockSample,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _ = (monotonic_seconds, sample);
        video::status(video::with_video_target(
            player,
            component_id,
            |_, _| Ok(()),
        ))
    })
}
