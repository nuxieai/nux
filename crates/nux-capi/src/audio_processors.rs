//! Host-pull C-ABI surface for Luau-authored audio processors.
//!
//! Exposes a real-time-safe, reference-counted [`NuxAudioMixer`] handle for
//! dedicated OS audio render threads (`AVAudioSourceNode`, `AudioTrack`,
//! `AudioWorklet`) alongside direct `nux_player_audio_processor_*` helpers
//! for main-thread configuration and deterministic offline rendering.

use std::mem::MaybeUninit;
use std::ptr;
use std::slice;
use std::sync::Arc;

use nux::engine::ExternalAudioProcessorHost;

use super::{HandleKind, NuxPlayer, NuxStatus, enter_handle, ffi_guard};

/// Maximum number of output channels accepted by the C-ABI planar renderer.
const MAX_AUDIO_CHANNELS: u32 = 8;

/// Thread-safe, reference-counted handle to a player's Luau audio processor
/// mixer.
///
/// Retain once on the player's owner thread via
/// [`nux_player_audio_processor_mixer_retain`], pass to the OS audio render
/// callback thread (`AVAudioSourceNode` / `AudioTrack` / `AudioWorklet`), and
/// release via [`nux_audio_mixer_release`] once the render callback is torn
/// down. Rendering never acquires the main player lock and remains memory-safe
/// even if `nux_player_free` runs concurrently on the main thread (stopped
/// lanes emit clean silence).
pub struct NuxAudioMixer {
    mixer: Arc<dyn ExternalAudioProcessorHost>,
}

fn render_interleaved_checked(
    mixer: &dyn ExternalAudioProcessorHost,
    out: *mut f32,
    frames: u32,
    channels: u32,
    sample_rate: u32,
) -> u32 {
    if out.is_null()
        || !out.is_aligned()
        || frames == 0
        || channels == 0
        || channels > MAX_AUDIO_CHANNELS
        || sample_rate == 0
    {
        return 0;
    }
    let Ok(frames_usize) = usize::try_from(frames) else {
        return 0;
    };
    let Ok(channels_usize) = usize::try_from(channels) else {
        return 0;
    };
    let Some(sample_count) = frames_usize.checked_mul(channels_usize) else {
        return 0;
    };
    let Some(byte_len) = sample_count.checked_mul(std::mem::size_of::<f32>()) else {
        return 0;
    };
    if byte_len > (isize::MAX as usize) {
        return 0;
    }
    // SAFETY: `out` is non-null, aligned for `f32`, and caller contract
    // guarantees at least `frames * channels` writable `f32` samples.
    let buf = unsafe { slice::from_raw_parts_mut(out, sample_count) };
    let written = mixer.render_interleaved(buf, frames_usize, channels_usize, sample_rate);
    u32::try_from(written).unwrap_or(0)
}

fn render_planar_checked(
    mixer: &dyn ExternalAudioProcessorHost,
    channels_out: *const *mut f32,
    channel_count: u32,
    frames: u32,
    sample_rate: u32,
) -> u32 {
    if channels_out.is_null()
        || !channels_out.is_aligned()
        || channel_count == 0
        || channel_count > MAX_AUDIO_CHANNELS
        || frames == 0
        || sample_rate == 0
    {
        return 0;
    }
    let Ok(ch_count) = usize::try_from(channel_count) else {
        return 0;
    };
    let Ok(frames_usize) = usize::try_from(frames) else {
        return 0;
    };
    let Some(byte_len) = frames_usize.checked_mul(std::mem::size_of::<f32>()) else {
        return 0;
    };
    if byte_len > (isize::MAX as usize) {
        return 0;
    }
    // SAFETY: `channels_out` is non-null, aligned for `*mut f32`, and caller
    // guarantees `channel_count` pointers.
    let ptrs = unsafe { slice::from_raw_parts(channels_out, ch_count) };
    // Reject null, misaligned, or overlapping channel buffers before
    // constructing `&mut [f32]` slices so a malformed host call cannot trigger
    // alignment or mutable aliasing UB.
    let mut ranges: [(usize, usize); MAX_AUDIO_CHANNELS as usize] =
        [(0, 0); MAX_AUDIO_CHANNELS as usize];
    for (idx, &ch_ptr) in ptrs.iter().enumerate() {
        if ch_ptr.is_null() || !ch_ptr.is_aligned() {
            return 0;
        }
        let start = ch_ptr as usize;
        let Some(end) = start.checked_add(byte_len) else {
            return 0;
        };
        for &(prev_start, prev_end) in ranges.get(..idx).unwrap_or(&[]) {
            if start < prev_end && prev_start < end {
                return 0;
            }
        }
        if let Some(slot) = ranges.get_mut(idx) {
            *slot = (start, end);
        }
    }
    // Build the `&mut [&mut [f32]]` slice table on the stack with zero heap
    // allocation so hard real-time OS audio callbacks never touch the allocator.
    let mut slices: [MaybeUninit<&mut [f32]>; MAX_AUDIO_CHANNELS as usize] =
        [const { MaybeUninit::uninit() }; MAX_AUDIO_CHANNELS as usize];
    for (slot, &ch_ptr) in slices.iter_mut().take(ch_count).zip(ptrs.iter()) {
        // SAFETY: non-null, aligned for `f32`, disjoint across all channels,
        // and bounded by `isize::MAX`.
        slot.write(unsafe { slice::from_raw_parts_mut(ch_ptr, frames_usize) });
    }
    // SAFETY: indices `0..ch_count` were just initialized above, and
    // `MaybeUninit<&mut [f32]>` has identical layout to `&mut [f32]`.
    let initialized =
        unsafe { slice::from_raw_parts_mut(slices.as_mut_ptr().cast::<&mut [f32]>(), ch_count) };
    let written = mixer.render_planar(initialized, frames_usize, sample_rate);
    u32::try_from(written).unwrap_or(0)
}

/// Retain a thread-safe [`NuxAudioMixer`] handle for this player's Luau audio
/// processors. Must be called on the player's owner thread. The caller owns one
/// reference and must release it with [`nux_audio_mixer_release`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_audio_processor_mixer_retain(
    player: *const NuxPlayer,
    out_mixer: *mut *const NuxAudioMixer,
) -> NuxStatus {
    if out_mixer.is_null() {
        return NuxStatus::NullArgument;
    }
    if !out_mixer.is_aligned() {
        return NuxStatus::InvalidArgument;
    }
    // Zero out-parameter BEFORE entering `ffi_guard` so even a `ReentrantCall`
    // short-circuit never leaves caller storage uninitialized.
    unsafe { *out_mixer = ptr::null() };
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = match enter_handle(player, HandleKind::Player) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        let handle = Arc::into_raw(Arc::new(NuxAudioMixer {
            mixer: Arc::clone(&player.audio_mixer),
        }));
        unsafe { *out_mixer = handle };
        NuxStatus::Ok
    })
}

/// Add one reference to a live [`NuxAudioMixer`]. Safe from any thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_audio_mixer_retain(mixer: *const NuxAudioMixer) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if mixer.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe {
            Arc::increment_strong_count(mixer);
        }
        NuxStatus::Ok
    })
}

/// Release one reference to a [`NuxAudioMixer`]. Null is a no-op. Safe from any
/// thread (avoid calling on a hard real-time audio thread if it may be the
/// final reference).
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_audio_mixer_release(mixer: *const NuxAudioMixer) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if !mixer.is_null() {
            unsafe {
                drop(Arc::from_raw(mixer));
            }
        }
        NuxStatus::Ok
    })
}

/// Number of active or starting Luau audio processor lanes on `mixer`.
/// Lock-free and real-time safe from any thread; hosts can idle their output
/// audio graph when this returns `0`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_audio_mixer_active_count(mixer: *const NuxAudioMixer) -> u32 {
    ffi_guard(0, || {
        let Some(mixer) = (unsafe { mixer.as_ref() }) else {
            return 0;
        };
        u32::try_from(mixer.mixer.active_lane_count()).unwrap_or(u32::MAX)
    })
}

/// Pull interleaved `f32` PCM frames (`frames * channels` samples, clamped to
/// `[-1.0, 1.0]` with non-finite values sanitized) from all active processor
/// lanes on `mixer`. Real-time safe from any thread; never locks the player.
/// Returns the number of frames written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_audio_mixer_render_interleaved(
    mixer: *const NuxAudioMixer,
    out: *mut f32,
    frames: u32,
    channels: u32,
    sample_rate: u32,
) -> u32 {
    ffi_guard(0, || {
        let Some(mixer) = (unsafe { mixer.as_ref() }) else {
            return 0;
        };
        render_interleaved_checked(mixer.mixer.as_ref(), out, frames, channels, sample_rate)
    })
}

/// Pull planar `f32` PCM frames (`channel_count` non-overlapping buffers of at
/// least `frames` samples each) from all active processor lanes on `mixer`.
/// Zero-copy friendly for CoreAudio `AVAudioSourceNode` and `AudioWorklet`.
/// Real-time safe from any thread; never locks the player. Returns the number
/// of frames written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_audio_mixer_render_planar(
    mixer: *const NuxAudioMixer,
    channels_out: *const *mut f32,
    channel_count: u32,
    frames: u32,
    sample_rate: u32,
) -> u32 {
    ffi_guard(0, || {
        let Some(mixer) = (unsafe { mixer.as_ref() }) else {
            return 0;
        };
        render_planar_checked(
            mixer.mixer.as_ref(),
            channels_out,
            channel_count,
            frames,
            sample_rate,
        )
    })
}

/// Number of active or starting Luau audio processor lanes on `player`.
/// Lock-free read of the player's immutable audio mixer (does not acquire the
/// player mutex). For cross-thread audio callbacks that may race
/// `nux_player_free`, retain a [`NuxAudioMixer`] via
/// [`nux_player_audio_processor_mixer_retain`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_audio_processor_active_count(
    player: *const NuxPlayer,
) -> u32 {
    ffi_guard(0, || {
        let Some(player) = (unsafe { player.as_ref() }) else {
            return 0;
        };
        u32::try_from(player.audio_mixer.active_lane_count()).unwrap_or(u32::MAX)
    })
}

/// Configure the host output audio format used for subsequently started Luau
/// audio processors on `player`. Must be called on the player's owner thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_audio_processor_configure(
    player: *mut NuxPlayer,
    sample_rate: u32,
    channels: u32,
    max_frames: u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = match enter_handle(player, HandleKind::Player) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if sample_rate == 0 || channels == 0 || channels > MAX_AUDIO_CHANNELS || max_frames == 0 {
            return NuxStatus::InvalidArgument;
        }
        player
            .audio_mixer
            .configure_format(sample_rate, channels, max_frames);
        NuxStatus::Ok
    })
}

/// Enable or disable deterministic offline audio processor rendering on
/// `player` (used by headless preview/video renderers and tests). When
/// `enabled` is `true`, `sample_rate`, `channels` (`1..=8`), and `max_frames`
/// must be non-zero. Must be called on the player's owner thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_audio_processor_set_offline(
    player: *mut NuxPlayer,
    enabled: bool,
    sample_rate: u32,
    channels: u32,
    max_frames: u32,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = match enter_handle(player, HandleKind::Player) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        if enabled
            && (sample_rate == 0
                || channels == 0
                || channels > MAX_AUDIO_CHANNELS
                || max_frames == 0)
        {
            return NuxStatus::InvalidArgument;
        }
        let sr = if sample_rate == 0 { 48_000 } else { sample_rate };
        let ch = if channels == 0 {
            2
        } else {
            channels.min(MAX_AUDIO_CHANNELS)
        };
        let mf = if max_frames == 0 { 128 } else { max_frames };
        player.audio_mixer.set_offline(enabled, sr, ch, mf);
        NuxStatus::Ok
    })
}

/// Set the deterministic offline audio frame clock reported to `Audio.time()`
/// and `Audio.timeFrame()` while offline mode is active. Must be called on the
/// player's owner thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_audio_processor_set_offline_frame(
    player: *mut NuxPlayer,
    frame: u64,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        let _call = match enter_handle(player, HandleKind::Player) {
            Ok(guard) => guard,
            Err(status) => return status,
        };
        let Some(player) = (unsafe { player.as_ref() }) else {
            return NuxStatus::NullArgument;
        };
        player.audio_mixer.set_offline_frame(frame);
        NuxStatus::Ok
    })
}

/// Pull interleaved `f32` PCM frames directly from `player`'s audio mixer
/// without locking the player. For cross-thread audio callbacks that may race
/// `nux_player_free`, prefer retaining a [`NuxAudioMixer`] via
/// [`nux_player_audio_processor_mixer_retain`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_audio_processor_render_interleaved(
    player: *const NuxPlayer,
    out: *mut f32,
    frames: u32,
    channels: u32,
    sample_rate: u32,
) -> u32 {
    ffi_guard(0, || {
        let Some(player) = (unsafe { player.as_ref() }) else {
            return 0;
        };
        render_interleaved_checked(
            player.audio_mixer.as_ref(),
            out,
            frames,
            channels,
            sample_rate,
        )
    })
}

/// Pull planar `f32` PCM frames directly from `player`'s audio mixer without
/// locking the player. For cross-thread audio callbacks that may race
/// `nux_player_free`, prefer retaining a [`NuxAudioMixer`] via
/// [`nux_player_audio_processor_mixer_retain`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_audio_processor_render_planar(
    player: *const NuxPlayer,
    channels_out: *const *mut f32,
    channel_count: u32,
    frames: u32,
    sample_rate: u32,
) -> u32 {
    ffi_guard(0, || {
        let Some(player) = (unsafe { player.as_ref() }) else {
            return 0;
        };
        render_planar_checked(
            player.audio_mixer.as_ref(),
            channels_out,
            channel_count,
            frames,
            sample_rate,
        )
    })
}
