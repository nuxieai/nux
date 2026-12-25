//! Host-pull audio processor integration seam for `nux-engine`.
//!
//! Keeps `nux-engine` completely free of `nux-scripting` / audio-decoder
//! dependencies while letting scripting backends attach a per-player
//! real-time-safe audio processor mixer shared by both `<canvas>` and
//! `<scene3d>` scripts, and letting native hosts (`AVAudioSourceNode`,
//! `AudioTrack`, `AudioWorklet`, offline `film.mp4` render) pull rendered PCM
//! frames without locking the main player thread.

#[cfg(feature = "scripting-luau")]
use std::sync::Arc;

/// Thread-safe host-pull interface to a player's active Luau audio processors.
///
/// Implementations must be safe to call concurrently from a real-time OS audio
/// render callback thread (non-blocking, zero main-thread locks).
pub trait ExternalAudioProcessorHost: Send + Sync {
    /// Number of currently running or starting audio processor lanes.
    /// Hosts can idle their output audio graph when this returns `0`.
    fn active_lane_count(&self) -> usize;

    /// Mix all active audio processor lanes into an interleaved `f32` buffer
    /// (`frames * channels` samples), sanitizing non-finite values and soft-clipping
    /// into `[-1.0, 1.0]`. Returns the number of frames written.
    fn render_interleaved(
        &self,
        out: &mut [f32],
        frames: usize,
        channels: usize,
        sample_rate: u32,
    ) -> usize;

    /// Mix all active audio processor lanes into planar per-channel `f32` buffers
    /// (zero-copy friendly for CoreAudio `AVAudioSourceNode` / `AudioWorklet`).
    /// Returns the number of frames written.
    fn render_planar(
        &self,
        channels: &mut [&mut [f32]],
        frames: usize,
        sample_rate: u32,
    ) -> usize;

    /// Configure the host output audio format for subsequently started lanes.
    fn configure_format(&self, sample_rate: u32, channels: u32, max_frames: u32);

    /// Enable or disable deterministic offline rendering mode (used by headless
    /// `film.mp4` exports and tests).
    fn set_offline(&self, enabled: bool, sample_rate: u32, channels: u32, max_frames: u32);

    /// Advance the deterministic offline audio frame clock reported by
    /// `Audio.time()` / `Audio.timeFrame()` while offline mode is active.
    fn set_offline_frame(&self, frame: u64);

    /// Immediately stop all active processor lanes (called on player close/drop).
    fn stop_all(&self);
}

/// Zero-cost fallback [`ExternalAudioProcessorHost`] used when no scripting
/// backend is attached or when `nux-capi` is built without the `scripting`
/// feature (Tier 1 slim builds).
#[derive(Debug, Default, Clone, Copy)]
pub struct NoopAudioProcessorHost;

impl ExternalAudioProcessorHost for NoopAudioProcessorHost {
    fn active_lane_count(&self) -> usize {
        0
    }

    fn render_interleaved(
        &self,
        out: &mut [f32],
        frames: usize,
        channels: usize,
        _sample_rate: u32,
    ) -> usize {
        if frames == 0 || channels == 0 {
            return 0;
        }
        let Some(max_frames) = out.len().checked_div(channels) else {
            return 0;
        };
        let written = frames.min(max_frames);
        let samples = written.saturating_mul(channels);
        if let Some(slice) = out.get_mut(..samples) {
            slice.fill(0.0);
        }
        written
    }

    fn render_planar(
        &self,
        channels: &mut [&mut [f32]],
        frames: usize,
        _sample_rate: u32,
    ) -> usize {
        if frames == 0 || channels.is_empty() {
            return 0;
        }
        let mut written = frames;
        for ch in channels.iter() {
            written = written.min(ch.len());
        }
        for ch in channels.iter_mut() {
            if let Some(slice) = ch.get_mut(..written) {
                slice.fill(0.0);
            }
        }
        written
    }

    fn configure_format(&self, _sample_rate: u32, _channels: u32, _max_frames: u32) {}

    fn set_offline(&self, _enabled: bool, _sample_rate: u32, _channels: u32, _max_frames: u32) {}

    fn set_offline_frame(&self, _frame: u64) {}

    fn stop_all(&self) {}
}

/// Per-`<scene3d>` VM ownership handle for Luau audio processors.
///
/// Dropping or disposing this scope immediately stops all audio processors
/// started by that `<scene3d>` controller.
#[cfg(feature = "scripting-luau")]
pub trait Scene3dAudioScope {
    /// Drain processor notifications, logs, sticky failures, and retired VMs
    /// on the main thread.
    fn poll(&mut self);

    /// Immediately stop and release all processors owned by this `<scene3d>` VM.
    fn dispose(&mut self);
}

/// Bridge supplied by an [`crate::script::ExternalScriptBackend`] so `<scene3d>`
/// VMs and the owning [`crate::player::EnginePlayer`] share one per-player
/// [`ExternalAudioProcessorHost`] mixer and compiled processor module registry.
#[cfg(feature = "scripting-luau")]
pub trait ExternalAudioProcessorInstaller {
    /// Register raw compiled Luau bytecode for a named script module so
    /// `Audio.start(name, ...)` and processor `require(...)` can resolve it.
    fn register_module(&self, name: &str, raw_bytecode: &[u8]);

    /// Install the frozen `Audio` global onto a freshly created `<scene3d>` Luau
    /// VM and return a lifecycle scope that stops its processors on teardown.
    fn install_on_scene3d_vm(
        &self,
        vm: &mut nux_luau_vm::Vm,
    ) -> Result<Box<dyn Scene3dAudioScope>, crate::script::ScriptError>;

    /// Return the thread-safe host-pull audio mixer handle for this player.
    fn mixer(&self) -> Arc<dyn ExternalAudioProcessorHost>;
}
