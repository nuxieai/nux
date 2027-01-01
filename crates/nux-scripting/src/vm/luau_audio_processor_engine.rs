//! Isolated Luau audio processor lanes and real-time-safe host-pull mixer.
//!
//! Only each processor's own safe VM (`safe.rs`) crosses threads: no main-VM
//! handle, host callback capture, registry TLS, or scene object ever does.
//! Static `.wav`/`.flac` clips remain 100% host-native; this engine owns only
//! real-time and offline Luau DSP synthesis/processing pulled directly by host
//! audio callbacks (`AVAudioSourceNode`, `AudioTrack`, `AudioWorklet`, and
//! offline `film.mp4` render).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock, TryLockError, Weak};
use std::time::Duration;

mod safe;
#[cfg(feature = "engine")]
pub(crate) use safe::{ModuleProbeOutcome, probe_module_bytecode};
use safe::SafeProcessor as Processor;

pub(super) use super::luau_audio_shared::{SharedRing, SharedSnapshot, SharedValue};
use crate::{vm_completions_queued, vm_completions_taken};

/// Monotonic timestamp usable on both native targets and `wasm32-unknown-unknown`.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct AudioInstant(
    #[cfg(not(target_arch = "wasm32"))] std::time::Instant,
    #[cfg(target_arch = "wasm32")] i64,
);

impl AudioInstant {
    pub(super) fn now() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self(std::time::Instant::now())
        }
        #[cfg(target_arch = "wasm32")]
        {
            Self(nux_kernels::engine_now_micros())
        }
    }

    pub(super) fn checked_add(self, duration: Duration) -> Option<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.0.checked_add(duration).map(Self)
        }
        #[cfg(target_arch = "wasm32")]
        {
            let micros = i64::try_from(duration.as_micros()).ok()?;
            self.0.checked_add(micros).map(Self)
        }
    }

    pub(super) fn elapsed(self) -> Duration {
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.0.elapsed()
        }
        #[cfg(target_arch = "wasm32")]
        {
            let delta = nux_kernels::engine_now_micros().saturating_sub(self.0);
            Duration::from_micros(u64::try_from(delta).unwrap_or(0))
        }
    }
}

/// Interleaved processor output format. Hosts and offline renders configure all three fields.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessorFormat {
    pub sample_rate: u32,
    pub channels: u32,
    pub max_frames: u32,
}

impl Default for ProcessorFormat {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
            max_frames: 1024,
        }
    }
}

impl ProcessorFormat {
    fn sanitized(self) -> Self {
        Self {
            sample_rate: self.sample_rate.max(1),
            channels: self.channels.clamp(1, 8),
            max_frames: self.max_frames.clamp(1, 65_536),
        }
    }
}

/// Maximum starting or running audio processor lanes owned by one mixer/player.
pub(crate) const MAX_MIXER_LANES: usize = 64;
/// Maximum output channels supported by pre-allocated mixer scratch buffers.
pub(crate) const MAX_MIXER_CHANNELS: usize = 8;
/// Fixed chunk size (frames) for real-time rendering so audio callbacks never
/// allocate or resize `lane_scratch` / `mix_scratch`.
const REALTIME_CHUNK_FRAMES: usize = 1024;
const SCRATCH_SAMPLES: usize = REALTIME_CHUNK_FRAMES * MAX_MIXER_CHANNELS;
const RETIRED_CAPACITY: usize = MAX_MIXER_LANES * 2;

const STARTING: u8 = 0;
const RUNNING: u8 = 1;
const STOPPED: u8 = 2;
const FAILED: u8 = 3;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The largest char boundary of `value` at or below `maximum`.
fn char_floor(value: &str, maximum: usize) -> usize {
    (0..=maximum.min(value.len()))
        .rev()
        .find(|end| value.is_char_boundary(*end))
        .unwrap_or(0)
}

fn truncate(value: &mut String, maximum: usize) {
    let end = char_floor(value, maximum);
    value.truncate(end);
}

// Lane console ring: 8 KiB, 2-byte record length, 1024-byte lines.
// One serialized VM writer never waits for the control-thread reader.
const LOG_BYTES: usize = 8192;
const LOG_LINE_BYTES: usize = 1024;

struct LogRing {
    bytes: Box<[AtomicU8]>,
    write: AtomicUsize,
    read: AtomicUsize,
    dropped: AtomicUsize,
    reader: Mutex<()>,
}

impl LogRing {
    fn new() -> Self {
        Self {
            bytes: (0..LOG_BYTES).map(|_| AtomicU8::new(0)).collect(),
            write: AtomicUsize::new(0),
            read: AtomicUsize::new(0),
            dropped: AtomicUsize::new(0),
            reader: Mutex::new(()),
        }
    }

    fn from(&self, at: usize) -> impl Iterator<Item = &AtomicU8> {
        let at = at % LOG_BYTES;
        let (front, back) = self.bytes.split_at_checked(at).unwrap_or_default();
        back.iter().chain(front)
    }

    fn push(&self, line: &str) {
        let write = self.write.load(Ordering::Relaxed);
        let read = self.read.load(Ordering::Acquire);
        let line = line
            .as_bytes()
            .get(..char_floor(line, LOG_LINE_BYTES))
            .unwrap_or_default();
        let length = line.len() as u16;
        let record = line.len().saturating_add(2);
        if record > LOG_BYTES.saturating_sub(write.wrapping_sub(read)) {
            self.dropped.fetch_add(1, Ordering::Relaxed);
            return;
        }
        for (slot, byte) in self
            .from(write)
            .zip(length.to_le_bytes().iter().chain(line))
        {
            slot.store(*byte, Ordering::Relaxed);
        }
        self.write
            .store(write.wrapping_add(record), Ordering::Release);
    }

    fn has_lines(&self) -> bool {
        self.write.load(Ordering::Acquire) != self.read.load(Ordering::Acquire)
            || self.dropped.load(Ordering::Acquire) != 0
    }

    fn take(&self) -> Vec<String> {
        let _reader = lock(&self.reader);
        let mut read = self.read.load(Ordering::Relaxed);
        let write = self.write.load(Ordering::Acquire);
        let mut result = Vec::new();
        while read != write {
            let mut bytes = self.from(read).map(|byte| byte.load(Ordering::Relaxed));
            let length = u16::from_le_bytes([
                bytes.next().unwrap_or_default(),
                bytes.next().unwrap_or_default(),
            ]);
            let line: Vec<u8> = bytes.take(usize::from(length)).collect();
            result.push(String::from_utf8_lossy(&line).into_owned());
            read = read.wrapping_add(usize::from(length).saturating_add(2));
        }
        self.read.store(read, Ordering::Release);
        let dropped = self.dropped.swap(0, Ordering::AcqRel);
        if dropped != 0 {
            result.push(format!(
                "processor dropped {dropped} console lines: it wrote more than 8 KB between two handovers"
            ));
        }
        result
    }
}

struct Shared {
    state: AtomicU8,
    cancelled: AtomicBool,
    error: OnceLock<String>,
    logs: LogRing,
    pending: AtomicBool,
    failure_reported: AtomicBool,
    retired: AtomicBool,
}

impl Shared {
    fn new(state: u8) -> Self {
        let result = Self {
            state: AtomicU8::new(state),
            cancelled: AtomicBool::new(false),
            error: OnceLock::new(),
            logs: LogRing::new(),
            pending: AtomicBool::new(false),
            failure_reported: AtomicBool::new(false),
            retired: AtomicBool::new(false),
        };
        if state == STARTING {
            result.notify();
        }
        result
    }

    fn notify(&self) {
        if self.retired.load(Ordering::Acquire) {
            return;
        }
        vm_completions_queued(1);
        if self.pending.swap(true, Ordering::AcqRel) {
            vm_completions_taken(1);
        }
        if self.retired.load(Ordering::Acquire) && self.pending.swap(false, Ordering::AcqRel) {
            vm_completions_taken(1);
        }
    }

    fn retire(&self) {
        self.retired.store(true, Ordering::Release);
        if self.pending.swap(false, Ordering::AcqRel) {
            vm_completions_taken(1);
        }
    }

    fn poll_notification(&self) -> bool {
        if self.state.load(Ordering::Acquire) == STARTING {
            return false;
        }
        if self.pending.swap(false, Ordering::AcqRel) {
            vm_completions_taken(1);
            true
        } else {
            false
        }
    }

    fn fail(&self, mut error: String) {
        truncate(&mut error, 1024);
        let _ = self.error.set(error);
        let mut cur = self.state.load(Ordering::Acquire);
        while cur < STOPPED {
            match self.state.compare_exchange_weak(
                cur,
                FAILED,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(next) => cur = next,
            }
        }
        self.notify();
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        if self.pending.swap(false, Ordering::AcqRel) {
            vm_completions_taken(1);
        }
    }
}

/// One live audio processor lane registered with an [`AudioProcessorMixer`].
struct LiveLane {
    shared: Arc<Shared>,
    processor: Mutex<Option<Processor>>,
    inactive_counted: AtomicBool,
}

impl LiveLane {
    fn new(shared: Arc<Shared>) -> Self {
        Self {
            shared,
            processor: Mutex::new(None),
            inactive_counted: AtomicBool::new(false),
        }
    }

    /// Decrements `mixer.active_count` at most once for this lane.
    fn mark_inactive(&self, mixer: &AudioProcessorMixer) {
        if !self.inactive_counted.swap(true, Ordering::AcqRel) {
            let mut cur = mixer.active_count.load(Ordering::Acquire);
            loop {
                let next = cur.saturating_sub(1);
                match mixer.active_count.compare_exchange_weak(
                    cur,
                    next,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => break,
                    Err(observed) => cur = observed,
                }
            }
        }
    }

    /// Stops this lane and drops its processor VM on the caller's (control) thread.
    fn stop_and_drop_vm(&self, mixer: &AudioProcessorMixer) {
        self.shared.cancelled.store(true, Ordering::Release);
        let mut transitioned = false;
        let mut cur = self.shared.state.load(Ordering::Acquire);
        while cur < STOPPED {
            match self.shared.state.compare_exchange_weak(
                cur,
                STOPPED,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => {
                    transitioned = true;
                    break;
                }
                Err(next) => cur = next,
            }
        }
        if transitioned {
            self.shared.notify();
        }
        self.mark_inactive(mixer);
        // Drop the VM outside the processor mutex so any destructors run unlocked.
        let vm = lock(&self.processor).take();
        drop(vm);
        mixer.notify_init_change();
    }
}

/// Audio-thread-owned rendering buffers and active lane list.
/// Touched strictly via `try_lock()` on the real-time audio callback thread so
/// audio pull callbacks never block on main-thread lifecycle operations.
struct RenderState {
    lanes: Vec<Arc<LiveLane>>,
    lane_scratch: Vec<f32>,
    mix_scratch: Vec<f32>,
    /// Lanes removed on the audio thread whose VM must be dropped off the audio
    /// thread (moved into `mixer.retired` when uncontended).
    deferred_retired: Vec<Arc<LiveLane>>,
}

impl RenderState {
    fn new() -> Self {
        Self {
            lanes: Vec::with_capacity(MAX_MIXER_LANES),
            lane_scratch: vec![0.0; SCRATCH_SAMPLES],
            mix_scratch: vec![0.0; SCRATCH_SAMPLES],
            deferred_retired: Vec::with_capacity(RETIRED_CAPACITY),
        }
    }
}

/// Flush non-finite (`NaN`/`±Inf`) and subnormal (`|x| < f32::MIN_POSITIVE`)
/// lane samples to `+0.0` before summing so one buggy/hostile lane cannot
/// poison healthy lanes or trigger downstream denormal stalls.
#[inline]
fn sanitize_lane_sample(sample: f32) -> f32 {
    if !sample.is_finite() || sample.abs() < f32::MIN_POSITIVE {
        0.0
    } else {
        sample
    }
}

/// Sanitize non-finite/subnormal samples and apply a C1-smooth soft-knee
/// limiter into `[-1.0, 1.0]` with bit-exact unity gain inside `[-0.95, 0.95]`.
#[inline]
pub(crate) fn sanitize_and_soft_clip(sample: f32) -> f32 {
    if !sample.is_finite() || sample.abs() < f32::MIN_POSITIVE {
        return 0.0;
    }
    const KNEE: f32 = 0.95;
    const HEADROOM: f32 = 1.0 - KNEE;
    let abs = sample.abs();
    if abs <= KNEE {
        return sample;
    }
    let shaped = KNEE + HEADROOM * ((abs - KNEE) / HEADROOM).tanh();
    shaped.copysign(sample).clamp(-1.0, 1.0)
}

/// Accumulate `lane_scratch` (interleaved with `lane_channels`) into `mix_out`
/// (interleaved with `out_channels`) for `frames` frames, isolating non-finite
/// and subnormal samples per lane before summing.
fn accumulate_lane_interleaved(
    mix_out: &mut [f32],
    out_channels: usize,
    lane_scratch: &[f32],
    lane_channels: usize,
    frames: usize,
) {
    if out_channels == lane_channels {
        for (dst, &src) in mix_out.iter_mut().zip(lane_scratch.iter()) {
            *dst += sanitize_lane_sample(src);
        }
        return;
    }
    if lane_channels == 1 {
        for (frame_dst, &mono) in mix_out
            .chunks_exact_mut(out_channels)
            .take(frames)
            .zip(lane_scratch.iter())
        {
            let clean = sanitize_lane_sample(mono);
            for sample in frame_dst.iter_mut() {
                *sample += clean;
            }
        }
        return;
    }
    if lane_channels == 2 && out_channels == 1 {
        for (dst, &[l, r]) in mix_out
            .iter_mut()
            .take(frames)
            .zip(lane_scratch.as_chunks::<2>().0)
        {
            *dst += 0.5 * (sanitize_lane_sample(l) + sanitize_lane_sample(r));
        }
        return;
    }
    let copy_ch = out_channels.min(lane_channels);
    for (dst_frame, src_frame) in mix_out
        .chunks_exact_mut(out_channels)
        .take(frames)
        .zip(lane_scratch.chunks_exact(lane_channels))
    {
        for (dst, &src) in dst_frame
            .iter_mut()
            .take(copy_ch)
            .zip(src_frame.iter().take(copy_ch))
        {
            *dst += sanitize_lane_sample(src);
        }
    }
}

/// Real-time-safe host-pull mixer for Luau-authored audio processors.
///
/// One `AudioProcessorMixer` is owned per player/occurrence (`NuxPlayer` /
/// `EnginePlayer` / `ScriptVm`) and shared by both `<canvas>` and `<scene3d>`
/// scripts in that player. Host audio threads (`AVAudioSourceNode`,
/// `AudioTrack`, `AudioWorklet`) pull PCM via [`Self::render_interleaved`] or
/// [`Self::render_planar`] without blocking on main-thread script execution or
/// player teardown.
pub struct AudioProcessorMixer {
    format: Mutex<ProcessorFormat>,
    offline: AtomicBool,
    offline_frame: AtomicU64,
    clock_frame: AtomicU64,
    clock_sample_rate: AtomicU32,
    active_count: AtomicUsize,
    has_pending_attach: AtomicBool,
    pending_attach: Mutex<Vec<Arc<LiveLane>>>,
    /// Control-thread-only weak registry of all lanes belonging to this mixer
    /// so `stop_all` and offline `wait_starting` can observe starting lanes
    /// without touching `render_state`.
    tracked_lanes: Mutex<Vec<Weak<LiveLane>>>,
    /// Retired lanes dropped on the control thread rather than the audio thread.
    retired: Mutex<Vec<Arc<LiveLane>>>,
    render_state: Mutex<RenderState>,
    init_wait_mu: Mutex<()>,
    init_condvar: Condvar,
}

impl Default for AudioProcessorMixer {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioProcessorMixer {
    pub fn new() -> Self {
        let format = ProcessorFormat::default();
        Self {
            format: Mutex::new(format),
            offline: AtomicBool::new(false),
            offline_frame: AtomicU64::new(0),
            clock_frame: AtomicU64::new(0),
            clock_sample_rate: AtomicU32::new(format.sample_rate),
            active_count: AtomicUsize::new(0),
            has_pending_attach: AtomicBool::new(false),
            pending_attach: Mutex::new(Vec::with_capacity(MAX_MIXER_LANES)),
            tracked_lanes: Mutex::new(Vec::with_capacity(MAX_MIXER_LANES)),
            retired: Mutex::new(Vec::with_capacity(RETIRED_CAPACITY)),
            render_state: Mutex::new(RenderState::new()),
            init_wait_mu: Mutex::new(()),
            init_condvar: Condvar::new(),
        }
    }

    /// Configure the host audio output format (`sample_rate`, `channels`, `max_frames`)
    /// for subsequent `Audio.start` calls.
    pub fn configure_format(&self, sample_rate: u32, channels: u32, max_frames: u32) {
        let format = ProcessorFormat {
            sample_rate,
            channels,
            max_frames,
        }
        .sanitized();
        *lock(&self.format) = format;
        self.clock_sample_rate
            .store(format.sample_rate, Ordering::Release);
    }

    /// Enable or disable per-mixer deterministic offline render mode (e.g. `film.mp4`).
    /// Both enabling and disabling reset this mixer's offline frame clock.
    pub fn set_offline(&self, enabled: bool, format: ProcessorFormat) {
        let sanitized = format.sanitized();
        *lock(&self.format) = sanitized;
        self.clock_sample_rate
            .store(sanitized.sample_rate, Ordering::Release);
        self.offline_frame.store(0, Ordering::Release);
        self.offline.store(enabled, Ordering::Release);
    }

    pub fn is_offline(&self) -> bool {
        self.offline.load(Ordering::Acquire)
    }

    pub fn set_offline_frame(&self, frame: u64) {
        self.offline_frame.store(frame, Ordering::Release);
    }

    /// Return `(frame, sample_rate)` only while offline rendering is enabled on this mixer.
    pub fn offline_clock(&self) -> Option<(u64, u32)> {
        self.is_offline().then(|| {
            (
                self.offline_frame.load(Ordering::Acquire),
                self.clock_sample_rate.load(Ordering::Acquire).max(1),
            )
        })
    }

    /// Effective processor startup format for this mixer.
    pub fn format(&self) -> ProcessorFormat {
        *lock(&self.format)
    }

    /// Current `(frame, sample_rate)` reported by `Audio.time()`, `Audio.timeFrame()`,
    /// and `Audio.sampleRate()`.
    pub fn clock(&self) -> (u64, u32) {
        let rate = self.clock_sample_rate.load(Ordering::Acquire).max(1);
        let frame = if self.offline.load(Ordering::Acquire) {
            self.offline_frame.load(Ordering::Acquire)
        } else {
            self.clock_frame.load(Ordering::Acquire)
        };
        (frame, rate)
    }

    /// Number of starting or running audio processor lanes currently owned by
    /// this mixer. Hosts can poll this lock-free count to auto-idle/pause audio
    /// output when `0` processors are active.
    pub fn active_lane_count(&self) -> usize {
        self.active_count.load(Ordering::Acquire)
    }

    /// Atomically reserve one lane slot against `MAX_MIXER_LANES` across all
    /// `<canvas>` and `<scene3d>` nodes sharing this mixer.
    fn try_register_lane(&self, lane: &Arc<LiveLane>) -> Result<(), String> {
        let mut cur = self.active_count.load(Ordering::Acquire);
        loop {
            if cur >= MAX_MIXER_LANES {
                return Err(format!(
                    "Audio.start: at most {MAX_MIXER_LANES} processors may run at once"
                ));
            }
            match self.active_count.compare_exchange_weak(
                cur,
                cur.saturating_add(1),
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => break,
                Err(observed) => cur = observed,
            }
        }
        let mut tracked = lock(&self.tracked_lanes);
        tracked.retain(|weak| weak.strong_count() != 0);
        tracked.push(Arc::downgrade(lane));
        Ok(())
    }

    fn attach_ready_lane(&self, lane: Arc<LiveLane>) {
        lock(&self.pending_attach).push(lane);
        self.has_pending_attach.store(true, Ordering::Release);
        self.notify_init_change();
    }

    fn notify_init_change(&self) {
        let _guard = lock(&self.init_wait_mu);
        self.init_condvar.notify_all();
    }

    fn has_starting_lanes(&self) -> bool {
        let tracked = lock(&self.tracked_lanes);
        tracked.iter().any(|weak| {
            weak.upgrade()
                .is_some_and(|lane| lane.shared.state.load(Ordering::Acquire) == STARTING)
        })
    }

    /// Wait until all currently `STARTING` lanes finish initializing (or fail/stop),
    /// bounded by `timeout`. Used only in deterministic offline render mode — never
    /// called on real-time audio threads.
    pub fn wait_for_starting_lanes(&self, timeout: Duration) {
        let deadline = AudioInstant::now().checked_add(timeout);
        let mut guard = lock(&self.init_wait_mu);
        while self.has_starting_lanes() {
            let Some(end) = deadline else {
                break;
            };
            let now = AudioInstant::now();
            if now >= end {
                break;
            }
            let wait = {
                #[cfg(not(target_arch = "wasm32"))]
                {
                    end.0.saturating_duration_since(now.0)
                }
                #[cfg(target_arch = "wasm32")]
                {
                    Duration::from_micros(u64::try_from(end.0.saturating_sub(now.0)).unwrap_or(0))
                }
            }
            .min(Duration::from_millis(5));
            let (next_guard, _) = self
                .init_condvar
                .wait_timeout(guard, wait)
                .unwrap_or_else(|e| e.into_inner());
            guard = next_guard;
        }
    }

    /// Drop any lanes retired by the audio thread on the caller's (control) thread,
    /// preserving `self.retired`'s pre-allocated capacity for future audio callbacks.
    pub fn drain_retired(&self) {
        let mut drained = Vec::new();
        {
            let mut retired = lock(&self.retired);
            drained.extend(retired.drain(..));
        }
        for lane in drained {
            let vm = lock(&lane.processor).take();
            drop(vm);
        }
    }

    /// Immediately stop all active and starting lanes on this mixer.
    pub fn stop_all(&self) {
        let pending: Vec<Arc<LiveLane>> = {
            let mut q = lock(&self.pending_attach);
            self.has_pending_attach.store(false, Ordering::Release);
            q.drain(..).collect()
        };
        let tracked: Vec<Arc<LiveLane>> = {
            let mut list = lock(&self.tracked_lanes);
            list.drain(..).filter_map(|w| w.upgrade()).collect()
        };
        for lane in tracked {
            lane.stop_and_drop_vm(self);
        }
        for lane in pending {
            lane.stop_and_drop_vm(self);
        }
        self.drain_retired();
        if let Ok(mut state) = self.render_state.try_lock() {
            state.lanes.clear();
            state.deferred_retired.clear();
        }
    }

    fn advance_clock(&self, frames: usize, sample_rate: u32, offline: bool) {
        if sample_rate > 0 {
            self.clock_sample_rate.store(sample_rate, Ordering::Release);
        }
        let delta = u64::try_from(frames).unwrap_or(u64::MAX);
        if offline {
            self.offline_frame.fetch_add(delta, Ordering::AcqRel);
        } else {
            self.clock_frame.fetch_add(delta, Ordering::AcqRel);
        }
    }

    fn flush_deferred_retired(&self, deferred_retired: &mut Vec<Arc<LiveLane>>) {
        if deferred_retired.is_empty() {
            return;
        }
        if let Ok(mut retired) = self.retired.try_lock() {
            while retired.len() < retired.capacity() {
                let Some(lane) = deferred_retired.pop() else {
                    break;
                };
                retired.push(lane);
            }
        }
    }

    /// Core mix pass into `mix_out` (length `actual_frames * channels`, already
    /// zeroed, with `actual_frames <= REALTIME_CHUNK_FRAMES`). Zero heap
    /// allocations occur on the audio callback thread.
    #[allow(clippy::too_many_arguments)]
    fn mix_into_interleaved(
        &self,
        lanes: &mut Vec<Arc<LiveLane>>,
        lane_scratch: &mut [f32],
        deferred_retired: &mut Vec<Arc<LiveLane>>,
        mix_out: &mut [f32],
        actual_frames: usize,
        channels: usize,
        start_frame: u64,
        offline: bool,
    ) {
        // Free retired slots before attaching newly ready lanes so rapid
        // stop/start turnover never exhausts pre-allocated `lanes` capacity.
        self.flush_deferred_retired(deferred_retired);
        let mut sweep_idx = 0usize;
        while sweep_idx < lanes.len() {
            let is_dead = lanes
                .get(sweep_idx)
                .is_some_and(|lane| lane.shared.state.load(Ordering::Acquire) != RUNNING);
            if is_dead && deferred_retired.len() < deferred_retired.capacity() {
                let lane = lanes.swap_remove(sweep_idx);
                lane.mark_inactive(self);
                deferred_retired.push(lane);
            } else {
                sweep_idx = sweep_idx.saturating_add(1);
            }
        }

        if self.has_pending_attach.load(Ordering::Acquire) {
            let pending_guard = if offline {
                Some(lock(&self.pending_attach))
            } else {
                match self.pending_attach.try_lock() {
                    Ok(g) => Some(g),
                    Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
                    Err(TryLockError::WouldBlock) => None,
                }
            };
            if let Some(mut pending) = pending_guard {
                let mut drained_all = true;
                while let Some(lane) = pending.last() {
                    if lane.shared.state.load(Ordering::Acquire) != RUNNING {
                        if deferred_retired.len() < deferred_retired.capacity() {
                            if let Some(dead) = pending.pop() {
                                dead.mark_inactive(self);
                                deferred_retired.push(dead);
                            }
                            continue;
                        }
                        drained_all = false;
                        break;
                    }
                    if lanes.len() < lanes.capacity() {
                        if let Some(ready) = pending.pop() {
                            lanes.push(ready);
                        }
                    } else {
                        drained_all = false;
                        break;
                    }
                }
                if drained_all {
                    self.has_pending_attach.store(false, Ordering::Release);
                }
            }
        }

        let frames_u32 = u32::try_from(actual_frames).unwrap_or(u32::MAX);
        let mut idx = 0usize;
        while idx < lanes.len() {
            let remove = {
                let Some(lane) = lanes.get(idx) else {
                    break;
                };
                if lane.shared.state.load(Ordering::Acquire) != RUNNING {
                    lane.mark_inactive(self);
                    true
                } else {
                    let proc_guard = if offline {
                        Some(lock(&lane.processor))
                    } else {
                        match lane.processor.try_lock() {
                            Ok(g) => Some(g),
                            Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
                            Err(TryLockError::WouldBlock) => None,
                        }
                    };
                    if let Some(mut guard) = proc_guard {
                        if let Some(vm) = guard.as_mut() {
                            let lane_channels = vm.channels as usize;
                            if lane_channels > 0
                                && let Some(lane_samples) =
                                    actual_frames.checked_mul(lane_channels)
                                && let Some(scratch) = lane_scratch.get_mut(..lane_samples)
                            {
                                vm.render(scratch, frames_u32, start_frame);
                                accumulate_lane_interleaved(
                                    mix_out,
                                    channels,
                                    scratch,
                                    lane_channels,
                                    actual_frames,
                                );
                            }
                            if lane.shared.state.load(Ordering::Acquire) != RUNNING {
                                lane.mark_inactive(self);
                                true
                            } else {
                                false
                            }
                        } else {
                            lane.mark_inactive(self);
                            true
                        }
                    } else {
                        // Control thread is stopping/dropping this lane; emit silence.
                        false
                    }
                }
            };
            if remove && deferred_retired.len() < deferred_retired.capacity() {
                let lane = lanes.swap_remove(idx);
                deferred_retired.push(lane);
            } else {
                idx = idx.saturating_add(1);
            }
        }

        self.flush_deferred_retired(deferred_retired);

        for sample in mix_out.iter_mut() {
            *sample = sanitize_and_soft_clip(*sample);
        }
    }

    /// Pull `frames` interleaved PCM frames (`channels` channels) into `out`.
    /// Returns the number of frames rendered (clamped to `out.len() / channels`).
    ///
    /// Safe to invoke directly from real-time OS audio callbacks: never blocks
    /// on main-thread locks or allocates on the heap in real-time mode, sums all
    /// active lanes with per-lane NaN/Inf/subnormal isolation, and soft-clips
    /// peaks smoothly into `[-1.0, 1.0]`.
    pub fn render_interleaved(
        &self,
        out: &mut [f32],
        frames: usize,
        channels: usize,
        sample_rate: u32,
    ) -> usize {
        if frames == 0 || channels == 0 || out.is_empty() {
            return 0;
        }
        let Some(max_fit) = out.len().checked_div(channels) else {
            return 0;
        };
        let actual_frames = frames.min(max_fit).min(u32::MAX as usize);
        let Some(sample_count) = actual_frames.checked_mul(channels) else {
            return 0;
        };
        let Some(out_slice) = out.get_mut(..sample_count) else {
            return 0;
        };
        out_slice.fill(0.0);
        if actual_frames == 0 {
            return 0;
        }

        let offline = self.offline.load(Ordering::Acquire);
        if offline {
            self.wait_for_starting_lanes(Duration::from_secs(5));
        }
        let start_frame = if offline {
            self.offline_frame.load(Ordering::Acquire)
        } else {
            self.clock_frame.load(Ordering::Acquire)
        };

        if self.active_count.load(Ordering::Acquire) == 0
            && !self.has_pending_attach.load(Ordering::Acquire)
        {
            self.advance_clock(actual_frames, sample_rate, offline);
            return actual_frames;
        }

        let state_guard = if offline {
            Some(lock(&self.render_state))
        } else {
            match self.render_state.try_lock() {
                Ok(g) => Some(g),
                Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
                Err(TryLockError::WouldBlock) => None,
            }
        };
        if let Some(mut state) = state_guard {
            let state = &mut *state;
            let mut offset = 0usize;
            while offset < actual_frames {
                let chunk = actual_frames
                    .saturating_sub(offset)
                    .min(REALTIME_CHUNK_FRAMES);
                let sample_start = offset.saturating_mul(channels);
                let sample_end = sample_start.saturating_add(chunk.saturating_mul(channels));
                if let Some(out_chunk) = out_slice.get_mut(sample_start..sample_end) {
                    self.mix_into_interleaved(
                        &mut state.lanes,
                        &mut state.lane_scratch,
                        &mut state.deferred_retired,
                        out_chunk,
                        chunk,
                        channels,
                        start_frame.wrapping_add(u64::try_from(offset).unwrap_or(u64::MAX)),
                        offline,
                    );
                }
                offset = offset.saturating_add(chunk);
            }
        }
        self.advance_clock(actual_frames, sample_rate, offline);
        actual_frames
    }

    /// Pull `frames` planar (non-interleaved) PCM frames directly into host
    /// per-channel buffers (e.g. CoreAudio `AVAudioSourceNode` `AudioBufferList`).
    /// Returns the number of frames rendered without allocating on the audio thread.
    pub fn render_planar(
        &self,
        channels_out: &mut [&mut [f32]],
        frames: usize,
        sample_rate: u32,
    ) -> usize {
        let ch_count = channels_out.len();
        if ch_count == 0 || frames == 0 {
            return 0;
        }
        let actual_frames = channels_out
            .iter()
            .fold(frames, |min_f, ch| min_f.min(ch.len()))
            .min(u32::MAX as usize);
        if actual_frames == 0 {
            return 0;
        }
        for ch in channels_out.iter_mut() {
            if let Some(slice) = ch.get_mut(..actual_frames) {
                slice.fill(0.0);
            }
        }

        let offline = self.offline.load(Ordering::Acquire);
        if offline {
            self.wait_for_starting_lanes(Duration::from_secs(5));
        }
        let start_frame = if offline {
            self.offline_frame.load(Ordering::Acquire)
        } else {
            self.clock_frame.load(Ordering::Acquire)
        };

        if self.active_count.load(Ordering::Acquire) == 0
            && !self.has_pending_attach.load(Ordering::Acquire)
        {
            self.advance_clock(actual_frames, sample_rate, offline);
            return actual_frames;
        }

        let state_guard = if offline {
            Some(lock(&self.render_state))
        } else {
            match self.render_state.try_lock() {
                Ok(g) => Some(g),
                Err(TryLockError::Poisoned(e)) => Some(e.into_inner()),
                Err(TryLockError::WouldBlock) => None,
            }
        };
        if let Some(mut state) = state_guard {
            let state = &mut *state;
            let chunk_cap = state
                .mix_scratch
                .len()
                .checked_div(ch_count)
                .unwrap_or(0)
                .min(REALTIME_CHUNK_FRAMES);
            if chunk_cap > 0 {
                let mut offset = 0usize;
                while offset < actual_frames {
                    let chunk = actual_frames.saturating_sub(offset).min(chunk_cap);
                    let sample_count = chunk.saturating_mul(ch_count);
                    if let Some(mix_slice) = state.mix_scratch.get_mut(..sample_count) {
                        mix_slice.fill(0.0);
                        self.mix_into_interleaved(
                            &mut state.lanes,
                            &mut state.lane_scratch,
                            &mut state.deferred_retired,
                            mix_slice,
                            chunk,
                            ch_count,
                            start_frame.wrapping_add(u64::try_from(offset).unwrap_or(u64::MAX)),
                            offline,
                        );
                        for (local_frame, frame_samples) in
                            mix_slice.chunks_exact(ch_count).enumerate()
                        {
                            let dst_frame = offset.saturating_add(local_frame);
                            for (ch_slice, &sample) in
                                channels_out.iter_mut().zip(frame_samples.iter())
                            {
                                if let Some(slot) = ch_slice.get_mut(dst_frame) {
                                    *slot = sample;
                                }
                            }
                        }
                    }
                    offset = offset.saturating_add(chunk);
                }
            }
        }
        self.advance_clock(actual_frames, sample_rate, offline);
        actual_frames
    }
}

impl Drop for AudioProcessorMixer {
    fn drop(&mut self) {
        self.stop_all();
    }
}

struct Owner {
    shared: Arc<Shared>,
    mixer: Arc<AudioProcessorMixer>,
    lane: Arc<LiveLane>,
    offline: bool,
    format: ProcessorFormat,
}

impl Owner {
    fn stop(&self) {
        self.lane.stop_and_drop_vm(&self.mixer);
    }
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg(panic = "unwind")]
fn init_processor_contained(
    shared: Arc<Shared>,
    name: String,
    modules: BTreeMap<String, Arc<[u8]>>,
    input: SharedValue,
    sample_rate: u32,
    channels: u32,
    max_frames: u32,
    hard_blocks: u32,
    memory_limit: usize,
) -> Result<Processor, String> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        Processor::new(
            shared,
            name,
            modules,
            input,
            sample_rate,
            channels,
            max_frames,
            hard_blocks,
            memory_limit,
        )
    })) {
        Ok(result) => result,
        Err(_) => Err("audio processor initialization panicked".into()),
    }
}

#[allow(clippy::too_many_arguments)]
#[cfg(not(panic = "unwind"))]
fn init_processor_contained(
    shared: Arc<Shared>,
    name: String,
    modules: BTreeMap<String, Arc<[u8]>>,
    input: SharedValue,
    sample_rate: u32,
    channels: u32,
    max_frames: u32,
    hard_blocks: u32,
    memory_limit: usize,
) -> Result<Processor, String> {
    Processor::new(
        shared,
        name,
        modules,
        input,
        sample_rate,
        channels,
        max_frames,
        hard_blocks,
        memory_limit,
    )
}

#[derive(Clone)]
pub struct ProcessorHandle(Arc<Owner>);

impl ProcessorHandle {
    pub(super) fn start(
        mixer: Arc<AudioProcessorMixer>,
        name: String,
        modules: BTreeMap<String, Arc<[u8]>>,
        input: SharedValue,
        hard_blocks: u32,
        memory_limit: usize,
    ) -> Result<Self, String> {
        if !modules.contains_key(&name) {
            return Err(format!("unknown audio processor module {name}"));
        }
        let offline = mixer.is_offline();
        let format = mixer.format();
        let hard_blocks = if offline { 0 } else { hard_blocks };
        let shared = Arc::new(Shared::new(STARTING));
        let lane = Arc::new(LiveLane::new(shared.clone()));
        mixer.try_register_lane(&lane)?;
        let owner = Arc::new(Owner {
            shared: shared.clone(),
            mixer: mixer.clone(),
            lane: lane.clone(),
            offline,
            format,
        });
        let weak = Arc::downgrade(&owner);
        let init_result = submit_initialization(Box::new(move || {
            if shared.cancelled.load(Ordering::Acquire) {
                lane.mark_inactive(&mixer);
                mixer.notify_init_change();
                return;
            }
            let result = init_processor_contained(
                shared.clone(),
                name,
                modules,
                input,
                format.sample_rate,
                format.channels,
                format.max_frames,
                hard_blocks,
                memory_limit,
            );
            match result {
                Ok(vm) => {
                    let mut vm = Some(vm);
                    let attached = if let Some(owner) = weak.upgrade() {
                        let mut slot = lock(&owner.lane.processor);
                        if shared
                            .state
                            .compare_exchange(
                                STARTING,
                                RUNNING,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            )
                            .is_ok()
                        {
                            *slot = vm.take();
                            drop(slot);
                            shared.notify();
                            mixer.attach_ready_lane(owner.lane.clone());
                            true
                        } else {
                            drop(slot);
                            false
                        }
                    } else {
                        false
                    };
                    if !attached {
                        drop(vm);
                        lane.mark_inactive(&mixer);
                        mixer.notify_init_change();
                    }
                }
                Err(error) => {
                    shared.fail(error);
                    lane.mark_inactive(&mixer);
                    mixer.notify_init_change();
                }
            }
        }));
        if let Err(err) = init_result {
            owner.lane.stop_and_drop_vm(&owner.mixer);
            return Err(err);
        }
        Ok(Self(owner))
    }

    /// Format captured when this lane started; later host configuration changes
    /// do not change an already initialized processor.
    pub fn format(&self) -> ProcessorFormat {
        self.0.format
    }

    pub fn is_offline(&self) -> bool {
        self.0.offline
    }

    /// Pull this offline lane directly, without mixing other lanes.
    /// A starting/stopped/failed lane produces silence. Hosts wait for running
    /// when they need initialization to finish, and advance the offline clock
    /// explicitly after pulling all lanes for a block.
    pub fn render_offline(
        &self,
        output: &mut [f32],
        frames: u32,
        start_frame: u64,
    ) -> Result<(), String> {
        if !self.0.offline {
            return Err("processor belongs to the realtime audio mixer".into());
        }
        let expected = (frames as usize)
            .checked_mul(self.0.format.channels as usize)
            .ok_or("offline audio output size overflow")?;
        if output.len() != expected {
            return Err("offline audio output does not match processor format".into());
        }
        output.fill(0.0);
        if let Some(vm) = lock(&self.0.lane.processor).as_mut() {
            vm.render(output, frames, start_frame);
            if self.0.shared.state.load(Ordering::Acquire) != RUNNING {
                self.0.lane.mark_inactive(&self.0.mixer);
            }
        }
        Ok(())
    }

    pub fn state(&self) -> &'static str {
        match self.0.shared.state.load(Ordering::Acquire) {
            STARTING => "starting",
            RUNNING => "running",
            STOPPED => "stopped",
            _ => "failed",
        }
    }

    pub fn error(&self) -> Option<String> {
        self.0.shared.error.get().cloned()
    }

    pub(super) fn strong_count(&self) -> usize {
        Arc::strong_count(&self.0)
    }

    pub(super) fn has_logs(&self) -> bool {
        self.0.shared.logs.has_lines()
    }

    pub(super) fn has_pending_work(&self) -> bool {
        !self.0.shared.retired.load(Ordering::Acquire)
            && (self.state() == "starting" || self.0.shared.pending.load(Ordering::Acquire))
    }

    pub(super) fn abandon_notifications(&self) {
        self.0.shared.retire();
    }

    pub(super) fn poll_notification(&self) -> bool {
        self.0.shared.poll_notification()
    }

    pub(super) fn take_failure(&self) -> Option<String> {
        let error = self.0.shared.error.get()?;
        if self.0.shared.failure_reported.swap(true, Ordering::AcqRel) {
            None
        } else {
            Some(error.clone())
        }
    }

    pub(super) fn is_unreferenced_terminal(&self) -> bool {
        self.strong_count() == 1
            && matches!(self.state(), "stopped" | "failed")
            && !self.has_pending_work()
            && !self.has_logs()
            && (self.0.shared.error.get().is_none()
                || self.0.shared.failure_reported.load(Ordering::Acquire))
    }

    pub(super) fn take_logs(&self) -> Vec<String> {
        self.0.shared.logs.take()
    }

    pub fn stop(&self) {
        self.0.stop();
    }
}

type InitJob = Box<dyn FnOnce() + Send>;
/// Processor initializations that may wait for the `luau-audio-init` thread,
/// process-wide.
#[cfg(not(target_arch = "wasm32"))]
const MAX_QUEUED_INITIALIZATIONS: usize = 256;

#[cfg(not(target_arch = "wasm32"))]
struct InitQueue {
    sender: std::sync::mpsc::SyncSender<InitJob>,
    bound: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl InitQueue {
    fn spawn(bound: usize) -> Result<Self, String> {
        let (sender, receiver) = std::sync::mpsc::sync_channel::<InitJob>(bound);
        std::thread::Builder::new()
            .name("luau-audio-init".into())
            .spawn(move || {
                while let Ok(job) = receiver.recv() {
                    job();
                }
            })
            .map_err(|error| format!("cannot initialize audio processor worker: {error}"))?;
        Ok(Self { sender, bound })
    }

    fn submit(&self, job: InitJob) -> Result<(), String> {
        self.sender.try_send(job).map_err(|error| match error {
            std::sync::mpsc::TrySendError::Full(_) => format!(
                "Audio.start: at most {} processors may wait to initialize at once",
                self.bound
            ),
            std::sync::mpsc::TrySendError::Disconnected(_) => {
                "audio processor initialization worker stopped".into()
            }
        })
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn submit_initialization(job: InitJob) -> Result<(), String> {
    static QUEUE: OnceLock<Result<InitQueue, String>> = OnceLock::new();
    QUEUE
        .get_or_init(|| InitQueue::spawn(MAX_QUEUED_INITIALIZATIONS))
        .as_ref()
        .map_err(Clone::clone)?
        .submit(job)
}

#[cfg(target_arch = "wasm32")]
fn submit_initialization(job: InitJob) -> Result<(), String> {
    job();
    Ok(())
}

#[cfg(all(test, feature = "compiler"))]
mod tests {
    use super::super::luau_audio_shared::{SharedBlob, SharedRegion};
    use super::*;
    use std::time::Instant;

    fn compile(source: &str) -> Arc<[u8]> {
        crate::luau::compile_raw(source.as_bytes()).into()
    }
    fn shared() -> Arc<Shared> {
        Arc::new(Shared::new(RUNNING))
    }
    fn processor(source: &str, input: SharedValue) -> Processor {
        processor_with_hard_blocks(source, input, 2)
    }
    fn processor_with_hard_blocks(source: &str, input: SharedValue, hard_blocks: u32) -> Processor {
        let mut vm = Processor::new(
            shared(),
            "processor".into(),
            BTreeMap::from([("processor".into(), compile(source))]),
            input,
            48_000,
            2,
            1024,
            hard_blocks,
            16 * 1024 * 1024,
        )
        .unwrap();
        vm.warm = true;
        vm
    }

    #[test]
    fn the_initialization_queue_refuses_jobs_past_its_bound() {
        let queue = InitQueue::spawn(4).unwrap();
        let (release, blocked) = std::sync::mpsc::channel::<()>();
        let (started, running) = std::sync::mpsc::channel::<()>();
        queue
            .submit(Box::new(move || {
                started.send(()).unwrap();
                let _ = blocked.recv();
            }))
            .unwrap();
        running.recv().unwrap();
        let ran = Arc::new(AtomicUsize::new(0));
        for _ in 0..4 {
            let ran = ran.clone();
            queue
                .submit(Box::new(move || {
                    ran.fetch_add(1, Ordering::SeqCst);
                }))
                .unwrap();
        }
        let error = queue.submit(Box::new(|| {})).unwrap_err();
        assert_eq!(
            error,
            "Audio.start: at most 4 processors may wait to initialize at once"
        );
        release.send(()).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while ran.load(Ordering::SeqCst) != 4 {
            assert!(Instant::now() < deadline, "queued jobs did not run");
            std::thread::yield_now();
        }
        assert!(queue.submit(Box::new(|| {})).is_ok());
    }

    #[test]
    fn authored_pcm_and_shared_controls_survive_callback_thread_migration() {
        let messages = Arc::new(SharedRing::new(4096).unwrap());
        let meter = Arc::new(SharedSnapshot::new(4096).unwrap());
        let mut vm = processor(
            r#"
            return {
                init=function(self,rate,maxFrames,channels,input)
                    assert(rate==48000 and maxFrames==1024 and channels==2)
                    self.link=input; self.gain=0; self.next={gain=0}
                end,
                process=function(self,out,frames,start)
                    while self.link.messages:receiveInto(self.next) do self.gain=self.next.gain end
                    for i=0,frames-1 do
                        buffer.writef32(out,i*8,self.gain)
                        buffer.writef32(out,i*8+4,-self.gain)
                    end
                    self.link.meter:publish({frames=frames,start=start,gain=self.gain})
                end,
            }
        "#,
            SharedValue::Object(BTreeMap::from([
                ("messages".into(), SharedValue::Ring(messages.clone())),
                ("meter".into(), SharedValue::Snapshot(meter.clone())),
            ])),
        );
        assert!(
            messages
                .send(SharedValue::Object(BTreeMap::from([(
                    "gain".into(),
                    SharedValue::Number(0.25)
                )])))
                .unwrap()
        );
        vm = std::thread::spawn(move || {
            let mut out = [0.0; 128];
            vm.render(&mut out, 64, 123);
            assert!(out.as_chunks::<2>().0.iter().all(|&p| p == [0.25, -0.25]));
            vm
        })
        .join()
        .unwrap();
        assert!(
            messages
                .send(SharedValue::Object(BTreeMap::from([(
                    "gain".into(),
                    SharedValue::Number(0.5)
                )])))
                .unwrap()
        );
        let mut out = [0.0; 128];
        vm.render(&mut out, 64, 187);
        assert!(out.as_chunks::<2>().0.iter().all(|&p| p == [0.5, -0.5]));
        let (_, SharedValue::Object(values)) = meter.latest().unwrap() else {
            panic!("snapshot missing")
        };
        assert!(matches!(
            values.get("start"),
            Some(SharedValue::Number(187.0))
        ));
    }

    /// Renders 64-frame blocks until the processor stops; returns how many.
    fn blocks_until_stopped(vm: &mut Processor) -> u64 {
        let mut out = [1.0; 128];
        for block in 0..100 {
            vm.render(&mut out, 64, block * 64);
            assert!(out.iter().all(|v| *v == 0.0));
            if vm.finished() {
                return block + 1;
            }
        }
        panic!("the processor was not stopped");
    }

    #[test]
    fn a_script_that_never_finishes_is_stopped_for_good() {
        let mut vm = processor(
            "return {process=function() while true do end end}",
            SharedValue::Nil,
        );
        let started = Instant::now();
        assert_eq!(blocks_until_stopped(&mut vm), 8);
        // Eight 3 ms deadlines, with room for a busy machine.
        assert!(started.elapsed() < Duration::from_secs(2));
        assert!(vm.shared().error.get().unwrap().contains("budget"));
        let mut out = [1.0; 128];
        vm.render(&mut out, 64, 0);
        assert!(out.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_script_late_in_every_other_block_is_stopped() {
        let mut vm = processor(
            "return {process=function(self,out,n,start) if start%128==0 then while true do end end end}",
            SharedValue::Nil,
        );
        assert!(blocks_until_stopped(&mut vm) < 20);
        assert!(vm.shared().error.get().unwrap().contains("budget"));
    }

    #[test]
    fn caught_execution_deadline_still_fails_only_its_processor() {
        let mut broken = processor(
            "return {process=function() pcall(function() while true do end end) end}",
            SharedValue::Nil,
        );
        let mut good = processor(
            "return {process=function(self,out,n) for i=0,n*2-1 do buffer.writef32(out,i*4,0.25) end end}",
            SharedValue::Nil,
        );
        let mut out = [1.0; 128];
        assert_eq!(blocks_until_stopped(&mut broken), 8);
        assert!(broken.shared().error.get().unwrap().contains("budget"));
        good.render(&mut out, 64, 0);
        assert!(out.iter().all(|v| *v == 0.25));
        assert!(!good.finished());
    }

    /// Plays its last control message as a level, counts the blocks it
    /// finished and publishes both.
    const VOICE: &str = "return {init=function(self,_,_,_,input) self.controls=input.controls;self.meter=input.meter;self.msg={};self.level=0;self.blocks=0 end,process=function(self,out,n,start) while self.controls:receiveInto(self.msg) do self.level=self.msg.level end;for i=0,n*2-1 do buffer.writef32(out,i*4,self.level) end;self.blocks+=1;self.meter:publish({blocks=self.blocks,start=start}) end}";

    fn level(value: f64) -> SharedValue {
        SharedValue::Object(BTreeMap::from([(
            "level".into(),
            SharedValue::Number(value),
        )]))
    }

    fn voice() -> (Processor, Arc<SharedRing>, Arc<SharedSnapshot>) {
        let controls = Arc::new(SharedRing::new(2048).unwrap());
        let meter = Arc::new(SharedSnapshot::new(1024).unwrap());
        // A wide deadline, so only the stalls in these tests miss it.
        let vm = processor_with_hard_blocks(
            VOICE,
            SharedValue::Object(BTreeMap::from([
                ("controls".into(), SharedValue::Ring(controls.clone())),
                ("meter".into(), SharedValue::Snapshot(meter.clone())),
            ])),
            5,
        );
        (vm, controls, meter)
    }

    fn metered(meter: &SharedSnapshot, field: &str) -> f64 {
        let (_, value) = meter.latest_for_processor().unwrap().unwrap();
        let SharedValue::Object(fields) = value else {
            panic!("the meter is not a record")
        };
        let Some(SharedValue::Number(value)) = fields.get(field) else {
            panic!("the meter has no {field}")
        };
        *value
    }

    #[test]
    fn a_stalled_voice_carries_on_where_it_was() {
        let (mut vm, controls, meter) = voice();
        let mut out = [0.0; 1024];
        assert!(controls.send(level(0.25)).unwrap());
        vm.render(&mut out, 512, 0);
        assert!(out.iter().all(|v| *v == 0.25));

        vm.stall_next_block(Duration::from_millis(120));
        vm.render(&mut out, 512, 512);
        assert!(!vm.finished(), "{:?}", vm.shared().error.get());
        assert!(out.iter().all(|v| *v == 0.0));
        assert_eq!(metered(&meter, "blocks"), 1.0);

        // The level set before the stall, without being sent again.
        vm.render(&mut out, 512, 1024);
        assert!(out.iter().all(|v| *v == 0.25));
        assert_eq!(metered(&meter, "blocks"), 2.0);
        assert_eq!(metered(&meter, "start"), 1024.0);

        assert!(controls.send(level(0.5)).unwrap());
        vm.render(&mut out, 512, 1536);
        assert!(out.iter().all(|v| *v == 0.5));
    }

    #[test]
    fn a_message_waiting_at_a_stall_is_read_by_the_next_block() {
        // Each script keeps its message only for the block that reads it.
        for receive in [
            "local m=self.controls:receive()",
            "local m={};self.controls:receiveInto(m)",
        ] {
            let controls = Arc::new(SharedRing::new(2048).unwrap());
            let mut vm = processor_with_hard_blocks(
                &format!("return {{init=function(self,_,_,_,input) self.controls=input.controls end,process=function(self,out,n) {receive};local level=m and m.level or 0;for i=0,n*2-1 do buffer.writef32(out,i*4,level) end end}}"),
                SharedValue::Object(BTreeMap::from([(
                    "controls".into(),
                    SharedValue::Ring(controls.clone()),
                )])),
                5,
            );
            let mut out = [0.0; 1024];
            assert!(controls.send(level(0.25)).unwrap());
            vm.stall_next_block(Duration::from_millis(120));
            vm.render(&mut out, 512, 0);
            assert!(out.iter().all(|v| *v == 0.0));
            vm.render(&mut out, 512, 512);
            assert!(out.iter().all(|v| *v == 0.25), "{receive}");
        }
    }

    #[test]
    fn a_voice_that_stalls_now_and_then_is_never_stopped() {
        let (mut vm, controls, _) = voice();
        assert!(controls.send(level(0.25)).unwrap());
        let mut out = [0.0; 1024];
        for block in 0..120 {
            let stalls = block % 10 == 9;
            if stalls {
                vm.stall_next_block(Duration::from_millis(60));
            }
            vm.render(&mut out, 512, block * 512);
            assert!(!vm.finished(), "{:?}", vm.shared().error.get());
            let heard = if stalls { 0.0 } else { 0.25 };
            assert!(out.iter().all(|v| *v == heard), "block {block}");
        }
    }

    #[test]
    fn a_block_that_finishes_late_is_heard() {
        // Few enough interrupts that none of them reads the clock.
        let mut vm = processor(
            "return {process=function(self,out) buffer.writef32(out,0,0.25) end}",
            SharedValue::Nil,
        );
        let mut out = [0.0; 128];
        vm.stall_next_block(Duration::from_millis(25));
        vm.render(&mut out, 64, 0);
        assert_eq!(out[0], 0.25);
        assert!(!vm.finished());
        // Late every time, it is still stopped.
        let mut blocks = 1;
        while !vm.finished() {
            vm.stall_next_block(Duration::from_millis(25));
            vm.render(&mut out, 64, 0);
            blocks += 1;
        }
        assert_eq!(blocks, 8);
    }

    #[test]
    fn a_module_load_cut_off_by_a_stall_is_tried_again() {
        let mut vm = Processor::new(
            shared(),
            "processor".into(),
            BTreeMap::from([
                (
                    "processor".into(),
                    compile("local level;return {process=function(self,out,n) level=level or require('level');for i=0,n*2-1 do buffer.writef32(out,i*4,level) end end}"),
                ),
                (
                    "level".into(),
                    compile("local sum=0;for i=1,256 do sum+=i end;return 0.25"),
                ),
            ]),
            SharedValue::Nil,
            48_000,
            2,
            1024,
            20,
            16 * 1024 * 1024,
        )
        .unwrap();
        vm.warm = true;
        let mut out = [0.0; 128];
        vm.stall_next_block(Duration::from_millis(60));
        vm.render(&mut out, 64, 0);
        assert!(out.iter().all(|v| *v == 0.0));
        vm.render(&mut out, 64, 64);
        assert!(!vm.finished(), "{:?}", vm.shared().error.get());
        assert!(out.iter().all(|v| *v == 0.25));
    }

    #[test]
    fn per_sample_loops_do_not_read_the_clock_per_iteration() {
        // 1024 frames of ten voices: what a small synth costs per block.
        let mut vm = processor(
            "return {process=function(self,out,n) for i=0,n-1 do local s=0;for v=1,10 do s+=v*0.01 end;buffer.writef32(out,i*8,s);buffer.writef32(out,i*8+4,s) end end}",
            SharedValue::Nil,
        );
        let before = vm.clock_reads();
        let mut out = vec![0.0; 2048];
        vm.render(&mut out, 1024, 0);
        assert!(!vm.finished(), "{:?}", vm.shared().error.get());
        assert!(out.iter().all(|v| (*v - 0.55).abs() < 1e-6));
        let reads = vm.clock_reads() - before;
        // Over 11,000 loop iterations; two reads belong to the block's end.
        assert!((2..=300).contains(&reads), "{reads} clock reads");
    }

    #[test]
    fn failed_chunk_preserves_preceding_successful_chunk() {
        let mut vm = processor(
            "return {process=function(self,out,n,start) if start>=1024 then error('bad block') end for i=0,n*2-1 do buffer.writef32(out,i*4,0.125) end end}",
            SharedValue::Nil,
        );
        let mut out = vec![0.0; 4096];
        vm.render(&mut out, 2048, 0);
        assert!(out[..2048].iter().all(|v| *v == 0.125));
        assert!(out[2048..].iter().all(|v| *v == 0.0));
        assert!(vm.finished());
    }

    #[test]
    fn caught_memory_exhaustion_is_terminal() {
        let mut vm = processor(
            "return {process=function(self,out,n) pcall(function() buffer.create(32*1024*1024) end) end}",
            SharedValue::Nil,
        );
        let mut out = [1.0; 128];
        vm.render(&mut out, 64, 0);
        assert!(out.iter().all(|v| *v == 0.0));
        assert!(vm.finished());
        assert!(vm.shared().error.get().unwrap().contains("memory"));
    }

    #[test]
    fn precompiled_dependency_is_loaded_and_cached_in_isolated_vm() {
        let mut vm = Processor::new(
            shared(),
            "processor".into(),
            BTreeMap::from([
                ("processor".into(), compile("local a=require('helper');local b=require('helper');assert(a==b);return {process=function(self,out,n)for i=0,n*2-1 do buffer.writef32(out,i*4,a.value)end end}")),
                ("helper".into(), compile("return {value=0.25}")),
            ]),
            SharedValue::Nil,
            48000,
            2,
            1024,
            2,
            16 * 1024 * 1024,
        )
        .unwrap();
        let mut out = [0.0; 128];
        vm.render(&mut out, 64, 0);
        assert!(out.iter().all(|v| *v == 0.25));
    }

    #[test]
    fn receive_into_clears_previous_fields_and_array_tail() {
        let ring = Arc::new(SharedRing::new(4096).unwrap());
        let mut vm = processor(
            r#"
            return {
                init=function(self,rate,maxFrames,channels,input)
                    self.ring=input;self.next={obsolete=99,[1]=10,[2]=20};self.calls=0
                end,
                process=function(self,out,n,start)
                    assert(self.ring:receiveInto(self.next))
                    assert(self.next.obsolete==nil and self.next[1]==nil and self.next[2]==nil)
                    if self.calls==0 then assert(self.next.fresh==7) else assert(self.next.fresh==nil) end
                    self.calls+=1
                end,
            }
        "#,
            SharedValue::Ring(ring.clone()),
        );
        assert!(
            ring.send(SharedValue::Object(BTreeMap::from([(
                "fresh".into(),
                SharedValue::Number(7.0)
            )])))
            .unwrap()
        );
        let mut out = [0.0; 128];
        vm.render(&mut out, 64, 0);
        assert!(!vm.finished(), "{:?}", vm.shared().error.get());
        assert!(ring.send(SharedValue::Object(BTreeMap::new())).unwrap());
        vm.render(&mut out, 64, 64);
        assert!(!vm.finished(), "{:?}", vm.shared().error.get());
    }

    #[test]
    fn processor_message_past_the_value_limit_is_a_script_error() {
        let ring = Arc::new(SharedRing::new(16).unwrap());
        let mut vm = Processor::new(
            shared(),
            "processor".into(),
            BTreeMap::from([(
                "processor".into(),
                compile(
                    r#"
            return {
                init=function(self,rate,maxFrames,channels,input) self.ring=input end,
                process=function(self,out,n,start)
                    local leaf = {}
                    for i = 1, 2048 do leaf[i] = true end
                    local root = {}
                    for i = 1, 2049 do root[i] = leaf end
                    local ok, err = pcall(self.ring.send, self.ring, root)
                    assert(not ok and string.find(tostring(err), "4194304 values"), tostring(err))
                    assert(self.ring:send({leaf}) == false)
                end,
            }
        "#,
                ),
            )]),
            SharedValue::Ring(ring.clone()),
            48_000,
            2,
            1024,
            0,
            16 * 1024 * 1024,
        )
        .unwrap();
        let mut out = [0.0; 128];
        vm.render(&mut out, 64, 0);
        assert!(!vm.finished(), "{:?}", vm.shared().error.get());
    }

    #[test]
    fn bounded_logs_drop_whole_lines_and_failure_keeps_first() {
        let shared = Shared::new(RUNNING);
        let line = "💛".repeat(300);
        for _ in 0..20 {
            shared.logs.push(&line);
        }
        let logs = shared.logs.take();
        assert_eq!(logs.len(), 8);
        for text in &logs[..7] {
            assert_eq!(text.len(), 1024);
            assert_eq!(text, "💛".repeat(256).as_str());
        }
        assert!(logs[7].contains("dropped 13 console lines"));
        assert!(!shared.logs.has_lines());
        shared.fail(line.clone());
        shared.fail("second error".into());
        assert_eq!(shared.error.get().unwrap(), &"💛".repeat(256));
        assert!(shared.pending.load(Ordering::Acquire));
        assert!(shared.poll_notification());
        assert!(!shared.poll_notification());
    }

    #[test]
    fn pending_initialization_is_not_acknowledged_until_state_changes() {
        let shared = Shared::new(STARTING);
        assert!(!shared.poll_notification());
        assert!(shared.pending.load(Ordering::Acquire));
        shared.state.store(RUNNING, Ordering::Release);
        shared.notify();
        assert!(shared.poll_notification());
        assert!(!shared.pending.load(Ordering::Acquire));
    }

    #[test]
    fn retired_owner_cannot_leave_a_notification_for_a_dropped_vm() {
        let shared = Arc::new(Shared::new(STARTING));
        let worker = shared.clone();
        let background = std::thread::spawn(move || {
            for _ in 0..10000 {
                worker.notify();
            }
        });
        shared.retire();
        background.join().unwrap();
        assert!(!shared.pending.load(Ordering::Acquire));
        shared.state.store(RUNNING, Ordering::Release);
        shared.notify();
        shared.fail("late init failure".into());
        assert!(!shared.pending.load(Ordering::Acquire));
    }

    #[test]
    fn mixer_sums_lanes_isolates_nan_soft_clips_and_renders_planar() {
        let mixer = Arc::new(AudioProcessorMixer::new());
        assert_eq!(mixer.active_lane_count(), 0);
        let lane_a = ProcessorHandle::start(
            mixer.clone(),
            "a".into(),
            BTreeMap::from([(
                "a".into(),
                compile("return {process=function(self,out,n) for i=0,n-1 do buffer.writef32(out,i*8,0.6); buffer.writef32(out,i*8+4,-0.25) end end}"),
            )]),
            SharedValue::Nil,
            2,
            16 * 1024 * 1024,
        )
        .unwrap();
        let lane_b = ProcessorHandle::start(
            mixer.clone(),
            "b".into(),
            BTreeMap::from([(
                "b".into(),
                compile("return {process=function(self,out,n) for i=0,n-1 do buffer.writef32(out,i*8,0.8); buffer.writef32(out,i*8+4,0/0) end end}"),
            )]),
            SharedValue::Nil,
            2,
            16 * 1024 * 1024,
        )
        .unwrap();
        assert_eq!(mixer.active_lane_count(), 2);
        let deadline = Instant::now() + Duration::from_secs(5);
        while (lane_a.state() == "starting" || lane_b.state() == "starting")
            && Instant::now() < deadline
        {
            std::thread::yield_now();
        }
        assert_eq!(lane_a.state(), "running");
        assert_eq!(lane_b.state(), "running");

        let mut interleaved = vec![0.0f32; 128];
        let rendered = mixer.render_interleaved(&mut interleaved, 64, 2, 48_000);
        assert_eq!(rendered, 64);
        for pair in interleaved.as_chunks::<2>().0 {
            // 0.6 + 0.8 = 1.4 -> soft-clipped cleanly into (0.95, 1.0]
            assert!(pair[0] > 0.95 && pair[0] <= 1.0, "left soft clip: {}", pair[0]);
            // Lane B's NaN is isolated per lane to 0.0, so healthy lane A (-0.25) survives intact!
            assert!(
                (pair[1] - (-0.25)).abs() < 1e-6,
                "right lane A must survive lane B NaN, got {}",
                pair[1]
            );
        }

        // Stop lane_b (NaN lane), verify planar render produces exact unity-gain lane_a.
        lane_b.stop();
        assert_eq!(mixer.active_lane_count(), 1);
        let mut left = vec![0.0f32; 64];
        let mut right = vec![0.0f32; 64];
        let planar_frames = {
            let mut planes: [&mut [f32]; 2] = [&mut left, &mut right];
            mixer.render_planar(&mut planes, 64, 48_000)
        };
        assert_eq!(planar_frames, 64);
        assert!(left.iter().all(|&s| (s - 0.6).abs() < 1e-6));
        assert!(right.iter().all(|&s| (s - (-0.25)).abs() < 1e-6));

        lane_a.stop();
        assert_eq!(mixer.active_lane_count(), 0);
        interleaved.fill(1.0);
        assert_eq!(mixer.render_interleaved(&mut interleaved, 64, 2, 48_000), 64);
        assert!(interleaved.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn offline_host_format_clock_and_rendering_are_per_vm_isolated() {
        let vm = super::super::ScriptVm::new();
        let other_vm = super::super::ScriptVm::new();
        vm.install_rive_globals().unwrap();
        other_vm.install_rive_globals().unwrap();
        vm.set_audio_render_offline(
            true,
            ProcessorFormat {
                sample_rate: 22050,
                channels: 1,
                max_frames: 17,
            },
        );
        assert_eq!(vm.audio_offline_clock(), Some((0, 22050)));
        assert!(!other_vm.audio_render_offline());
        assert_eq!(other_vm.audio_offline_clock(), None);
        let module = compile(
            r#"return {
            init=function(self,rate,maxFrames,channels,input)
                assert(rate==22050 and maxFrames==17 and channels==1)
            end,
            process=function(self,out,n,start)
                for i=0,n-1 do buffer.writef32(out,i*4,(start+i)/1000) end
            end,
        }"#,
        );
        let mixer = vm.audio_processor_mixer();
        let handle = ProcessorHandle::start(
            mixer.clone(),
            "offline".into(),
            BTreeMap::from([("offline".into(), module)]),
            SharedValue::Nil,
            999,
            16 * 1024 * 1024,
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while handle.state() == "starting" && Instant::now() < end {
            std::thread::yield_now();
        }
        assert_eq!(handle.state(), "running", "{:?}", handle.error());
        assert!(handle.is_offline());
        assert_eq!(
            lock(&handle.0.lane.processor)
                .as_ref()
                .unwrap()
                .hard_blocks,
            0
        );
        let mut out = vec![0.0; 40];
        handle.render_offline(&mut out, 40, 50).unwrap();
        for (i, value) in out.iter().enumerate() {
            assert!((*value - (50 + i) as f32 / 1000.0).abs() < 1e-7);
        }
        assert_eq!(vm.audio_offline_clock(), Some((0, 22050)));
        vm.set_audio_offline_frame(22050);
        let (time, frame, rate): (f64, f64, u32) = vm
            .lua()
            .load("return Audio.time(),Audio.timeFrame(),Audio.sampleRate()")
            .eval()
            .unwrap();
        assert_eq!((time, frame, rate), (1.0, 22050.0, 22050));
        // Second VM remains completely unaffected by VM 1's offline mode.
        let (other_time, other_frame, other_rate): (f64, f64, u32) = other_vm
            .lua()
            .load("return Audio.time(),Audio.timeFrame(),Audio.sampleRate()")
            .eval()
            .unwrap();
        assert_eq!((other_time, other_frame, other_rate), (0.0, 0.0, 48_000));

        vm.set_audio_render_offline(
            true,
            ProcessorFormat {
                sample_rate: 0,
                channels: 0,
                max_frames: 0,
            },
        );
        assert_eq!(vm.audio_offline_clock(), Some((0, 1)));
        assert_eq!(
            mixer.format(),
            ProcessorFormat {
                sample_rate: 1,
                channels: 1,
                max_frames: 1
            }
        );
        assert_eq!(
            handle.format(),
            ProcessorFormat {
                sample_rate: 22050,
                channels: 1,
                max_frames: 17
            }
        );
        handle.stop();
        out.fill(1.0);
        handle.render_offline(&mut out, 40, 90).unwrap();
        assert!(out.iter().all(|v| *v == 0.0));
        assert!(handle.render_offline(&mut out, 39, 90).is_err());
        vm.set_audio_render_offline(false, ProcessorFormat::default());
        assert_eq!(vm.audio_offline_clock(), None);
        assert_eq!(mixer.clock(), (0, 48_000));
    }

    #[test]
    fn offline_block_has_no_deadline_even_after_warmup() {
        let mixer = Arc::new(AudioProcessorMixer::new());
        mixer.set_offline(
            true,
            ProcessorFormat {
                sample_rate: 48000,
                channels: 1,
                max_frames: 1,
            },
        );
        let module = compile(
            "return {process=function(self,out,n,start) local finish=os.clock()+0.01;while os.clock()<finish do end;buffer.writef32(out,0,0.25) end}",
        );
        let handle = ProcessorHandle::start(
            mixer,
            "offline".into(),
            BTreeMap::from([("offline".into(), module)]),
            SharedValue::Nil,
            1,
            16 * 1024 * 1024,
        )
        .unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while handle.state() == "starting" && Instant::now() < end {
            std::thread::yield_now();
        }
        assert_eq!(handle.state(), "running", "{:?}", handle.error());
        let mut out = [0.0];
        handle.render_offline(&mut out, 1, 0).unwrap();
        handle.render_offline(&mut out, 1, 1).unwrap();
        assert_eq!(out, [0.25]);
        assert_eq!(handle.state(), "running", "{:?}", handle.error());
        handle.stop();
    }

    #[test]
    fn processor_reads_blob_and_region_atomic_words() {
        let budget = Arc::new(super::super::luau_audio_shared::SharedBudget::default());
        let blob = Arc::new(SharedBlob::with_budget(&[7, 8, 9, 10], budget.clone()).unwrap());
        let region = Arc::new(SharedRegion::with_budget(8, budget).unwrap());
        let mut vm = processor(
            r#"return {
            init=function(self,rate,maxFrames,channels,input)
                self.blob=input.blob;self.region=input.region
                assert(self.blob.size==4 and self.region.size==8 and not self.region.poisoned)
                self.copy=self.blob:toBuffer();buffer.writeu8(self.copy,0,99)
                assert(self.blob:read(1,self.copy)==3)
                assert(buffer.readu8(self.copy,0)==8)
                assert(buffer.readu8(self.copy,1)==9)
                assert(buffer.readu8(self.copy,2)==10)
                self.region:atomicStore(0,12)
            end,
            process=function(self,out,n,start)
                assert(self.region:atomicAdd(0,3)==12)
                assert(self.region:atomicCas(0,15,21)==15)
                assert(self.region:atomicLoad(0)==21)
                for i=0,n*2-1 do buffer.writef32(out,i*4,0.25) end
            end,
        }"#,
            SharedValue::Object(BTreeMap::from([
                ("blob".into(), SharedValue::Blob(blob.clone())),
                ("region".into(), SharedValue::Region(region.clone())),
            ])),
        );
        let mut out = [0.0; 128];
        vm.render(&mut out, 64, 0);
        assert_eq!(
            vm.shared().state.load(Ordering::Acquire),
            RUNNING,
            "{:?}",
            vm.shared().error.get()
        );
        assert_eq!(region.atomic_load(0).unwrap(), 21);
        assert!(out.iter().all(|v| *v == 0.25));
        let mut original = [0; 4];
        assert_eq!(blob.read(0, &mut original), 4);
        assert_eq!(original, [7, 8, 9, 10]);
    }

    #[test]
    fn processor_cannot_catch_and_continue_after_region_lock_or_handle_transfer() {
        let budget = Arc::new(super::super::luau_audio_shared::SharedBudget::default());
        let region = Arc::new(SharedRegion::with_budget(8, budget).unwrap());
        for source in [
            "return {init=function(self,r,m,c,input)self.input=input end,process=function(self,out,n,start)pcall(function()self.input.region:tryExclusive(function()end)end)end}",
            "return {init=function(self,r,m,c,input)self.input=input end,process=function(self,out,n,start)pcall(function()self.input.ring:send({region=self.input.region})end)end}",
        ] {
            let ring = Arc::new(SharedRing::new(4096).unwrap());
            let mut vm = processor(
                source,
                SharedValue::Object(BTreeMap::from([
                    ("region".into(), SharedValue::Region(region.clone())),
                    ("ring".into(), SharedValue::Ring(ring.clone())),
                ])),
            );
            let mut out = [1.0; 128];
            vm.render(&mut out, 64, 0);
            assert!(vm.finished());
            assert!(out.iter().all(|v| *v == 0.0));
            assert!(vm.shared().error.get().unwrap().contains("processor"));
            assert!(ring.receive().is_none());
        }
    }

    #[test]
    fn mixer_chunks_large_renders_without_reallocating_scratch_and_isolates_subnormals_and_inf() {
        let mixer = Arc::new(AudioProcessorMixer::new());
        let cap_before = {
            let state = lock(&mixer.render_state);
            (
                state.lanes.capacity(),
                state.lane_scratch.capacity(),
                state.mix_scratch.capacity(),
                state.deferred_retired.capacity(),
            )
        };
        let bad = ProcessorHandle::start(
            mixer.clone(),
            "bad".into(),
            BTreeMap::from([(
                "bad".into(),
                compile(
                    r#"
                    return {
                        process = function(self, out, n, start)
                            local zero = 0
                            for i = 0, n - 1 do
                                local r = (start + i) % 4
                                local v = 1e-42
                                if r == 0 then
                                    v = zero / zero
                                elseif r == 1 then
                                    v = 1 / zero
                                elseif r == 2 then
                                    v = -1 / zero
                                end
                                buffer.writef32(out, i * 8, v)
                                buffer.writef32(out, i * 8 + 4, v)
                            end
                        end,
                    }
                    "#,
                ),
            )]),
            SharedValue::Nil,
            0,
            16 * 1024 * 1024,
        )
        .unwrap();
        let good = ProcessorHandle::start(
            mixer.clone(),
            "good".into(),
            BTreeMap::from([(
                "good".into(),
                compile(
                    r#"
                    return {
                        process = function(self, out, n, start)
                            for i = 0, n - 1 do
                                local sample = ((start + i) % 100) / 200.0
                                buffer.writef32(out, i * 8, sample)
                                buffer.writef32(out, i * 8 + 4, -sample)
                            end
                        end,
                    }
                    "#,
                ),
            )]),
            SharedValue::Nil,
            0,
            16 * 1024 * 1024,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while (bad.state() == "starting" || good.state() == "starting") && Instant::now() < deadline
        {
            std::thread::yield_now();
        }
        assert_eq!(bad.state(), "running", "bad error: {:?}", bad.error());
        assert_eq!(good.state(), "running", "good error: {:?}", good.error());

        // Render 4096 frames (> REALTIME_CHUNK_FRAMES = 1024) in both interleaved and planar modes.
        let mut interleaved = vec![0.0f32; 4096 * 2];
        assert_eq!(mixer.render_interleaved(&mut interleaved, 4096, 2, 48_000), 4096);
        for i in 0..4096usize {
            let expected = (i % 100) as f32 / 200.0;
            assert!(
                (interleaved[i * 2] - expected).abs() < 1e-6,
                "frame {i} left mismatch: got {}, expected {expected}",
                interleaved[i * 2]
            );
            assert!(
                (interleaved[i * 2 + 1] - (-expected)).abs() < 1e-6,
                "frame {i} right mismatch: got {}, expected {}",
                interleaved[i * 2 + 1],
                -expected
            );
        }

        let mut left = vec![0.0f32; 3000];
        let mut right = vec![0.0f32; 3000];
        let planar_written = {
            let mut planes: [&mut [f32]; 2] = [&mut left, &mut right];
            mixer.render_planar(&mut planes, 3000, 48_000)
        };
        assert_eq!(planar_written, 3000);
        for i in 0..3000usize {
            let expected = ((4096 + i) % 100) as f32 / 200.0;
            assert!((left[i] - expected).abs() < 1e-6);
            assert!((right[i] - (-expected)).abs() < 1e-6);
        }

        // Stop good lane so only NaN/Inf/subnormal lane remains -> output must be exact +0.0 (no subnormals).
        good.stop();
        let mut solo = vec![1.0f32; 64 * 2];
        assert_eq!(mixer.render_interleaved(&mut solo, 64, 2, 48_000), 64);
        assert!(solo.iter().all(|&s| s == 0.0 && !s.is_subnormal()));

        bad.stop();
        mixer.drain_retired();

        // Scratch & lane capacities must never have grown on the audio callback path.
        let cap_after = {
            let state = lock(&mixer.render_state);
            (
                state.lanes.capacity(),
                state.lane_scratch.capacity(),
                state.mix_scratch.capacity(),
                state.deferred_retired.capacity(),
            )
        };
        assert_eq!(cap_before, cap_after, "audio render must not reallocate scratch/lane vecs");
    }

    #[test]
    fn rapid_start_stop_race_never_leaks_active_lanes_or_vms() {
        let mixer = Arc::new(AudioProcessorMixer::new());
        let module = compile(
            "return { init = function(self) for _ = 1, 200 do end end, process = function(self, out, n) for i = 0, n*2-1 do buffer.writef32(out, i*4, 0.25) end end }",
        );
        for _ in 0..48 {
            let h = ProcessorHandle::start(
                mixer.clone(),
                "race".into(),
                BTreeMap::from([("race".into(), module.clone())]),
                SharedValue::Nil,
                2,
                8 * 1024 * 1024,
            )
            .unwrap();
            h.stop();
            assert_eq!(h.state(), "stopped");
            let mut buf = [1.0f32; 32];
            mixer.render_interleaved(&mut buf, 16, 2, 48_000);
            mixer.drain_retired();
        }
        // Let any in-flight init callbacks drain on the init thread.
        mixer.wait_for_starting_lanes(Duration::from_secs(5));
        mixer.drain_retired();
        assert_eq!(mixer.active_lane_count(), 0);
        let mut buf = [1.0f32; 64];
        assert_eq!(mixer.render_interleaved(&mut buf, 32, 2, 48_000), 32);
        assert!(buf.iter().all(|&s| s == 0.0));
    }
}
