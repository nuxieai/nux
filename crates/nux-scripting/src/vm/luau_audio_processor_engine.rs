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

#[derive(Clone, Copy)]
struct OfflineRender {
    on: bool,
    format: ProcessorFormat,
    frame: u64,
}

static OFFLINE_RENDER: Mutex<OfflineRender> = Mutex::new(OfflineRender {
    on: false,
    format: ProcessorFormat {
        sample_rate: 48_000,
        channels: 2,
        max_frames: 1024,
    },
    frame: 0,
});

fn offline_state() -> OfflineRender {
    *lock(&OFFLINE_RENDER)
}

/// Process-wide offline render mode for standalone `ScriptVm` hosts.
/// Configuring either enabled or disabled mode resets its clock.
pub(super) fn set_render_offline(on: bool, format: ProcessorFormat) {
    *lock(&OFFLINE_RENDER) = OfflineRender {
        on,
        format: ProcessorFormat {
            sample_rate: format.sample_rate.max(1),
            channels: format.channels.max(1),
            max_frames: format.max_frames.max(1),
        },
        frame: 0,
    };
}

pub(super) fn render_offline() -> bool {
    offline_state().on
}

pub(super) fn set_offline_frame(frame: u64) {
    lock(&OFFLINE_RENDER).frame = frame;
}

pub(super) fn offline_clock() -> Option<(u64, u32)> {
    let state = offline_state();
    state.on.then_some((state.frame, state.format.sample_rate))
}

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
    fn new(format: ProcessorFormat) -> Self {
        let initial_samples = (format.max_frames as usize).saturating_mul(format.channels as usize);
        Self {
            lanes: Vec::new(),
            lane_scratch: vec![0.0; initial_samples],
            mix_scratch: vec![0.0; initial_samples],
            deferred_retired: Vec::new(),
        }
    }
}

/// Sanitize non-finite samples and apply a C1-smooth soft-knee limiter into
/// `[-1.0, 1.0]` with bit-exact unity gain inside `[-0.95, 0.95]`.
#[inline]
pub(crate) fn sanitize_and_soft_clip(sample: f32) -> f32 {
    if !sample.is_finite() {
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
/// (interleaved with `out_channels`) for `frames` frames.
fn accumulate_lane_interleaved(
    mix_out: &mut [f32],
    out_channels: usize,
    lane_scratch: &[f32],
    lane_channels: usize,
    frames: usize,
) {
    if out_channels == lane_channels {
        for (dst, &src) in mix_out.iter_mut().zip(lane_scratch.iter()) {
            *dst += src;
        }
        return;
    }
    if lane_channels == 1 {
        for (frame_dst, &mono) in mix_out
            .chunks_exact_mut(out_channels)
            .take(frames)
            .zip(lane_scratch.iter())
        {
            for sample in frame_dst.iter_mut() {
                *sample += mono;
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
            *dst += 0.5 * (l + r);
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
            *dst += src;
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
            pending_attach: Mutex::new(Vec::new()),
            tracked_lanes: Mutex::new(Vec::new()),
            retired: Mutex::new(Vec::new()),
            render_state: Mutex::new(RenderState::new(format)),
            init_wait_mu: Mutex::new(()),
            init_condvar: Condvar::new(),
        }
    }

    /// Configure the host audio output format (`sample_rate`, `channels`, `max_frames`)
    /// for subsequent `Audio.start` calls and pre-reserve render scratch buffers
    /// on the control thread so steady-state audio callbacks do zero allocations.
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
        if let Ok(mut state) = self.render_state.try_lock() {
            let needed = (format.max_frames as usize).saturating_mul(format.channels as usize);
            if state.lane_scratch.len() < needed {
                state.lane_scratch.resize(needed, 0.0);
            }
            if state.mix_scratch.len() < needed {
                state.mix_scratch.resize(needed, 0.0);
            }
        }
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
        if let Ok(mut state) = self.render_state.try_lock() {
            let needed = (sanitized.max_frames as usize).saturating_mul(sanitized.channels as usize);
            if state.lane_scratch.len() < needed {
                state.lane_scratch.resize(needed, 0.0);
            }
            if state.mix_scratch.len() < needed {
                state.mix_scratch.resize(needed, 0.0);
            }
        }
    }

    pub fn is_offline(&self) -> bool {
        self.offline.load(Ordering::Acquire) || render_offline()
    }

    pub fn set_offline_frame(&self, frame: u64) {
        self.offline_frame.store(frame, Ordering::Release);
    }

    /// Effective processor startup format (honoring per-mixer or process-wide offline format).
    pub fn format(&self) -> ProcessorFormat {
        if self.offline.load(Ordering::Acquire) {
            return *lock(&self.format);
        }
        let global = offline_state();
        if global.on {
            return global.format;
        }
        *lock(&self.format)
    }

    /// Current `(frame, sample_rate)` reported by `Audio.time()`, `Audio.timeFrame()`,
    /// and `Audio.sampleRate()`.
    pub fn clock(&self) -> (u64, u32) {
        if self.offline.load(Ordering::Acquire) {
            return (
                self.offline_frame.load(Ordering::Acquire),
                self.clock_sample_rate.load(Ordering::Acquire).max(1),
            );
        }
        if let Some((frame, rate)) = offline_clock() {
            return (frame, rate.max(1));
        }
        (
            self.clock_frame.load(Ordering::Acquire),
            self.clock_sample_rate.load(Ordering::Acquire).max(1),
        )
    }

    /// Number of starting or running audio processor lanes currently owned by
    /// this mixer. Hosts can poll this lock-free count to auto-idle/pause audio
    /// output when `0` processors are active.
    pub fn active_lane_count(&self) -> usize {
        self.active_count.load(Ordering::Acquire)
    }

    fn register_lane(&self, lane: &Arc<LiveLane>) {
        self.active_count.fetch_add(1, Ordering::AcqRel);
        let mut tracked = lock(&self.tracked_lanes);
        tracked.retain(|weak| weak.strong_count() != 0);
        tracked.push(Arc::downgrade(lane));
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

    /// Drop any lanes retired by the audio thread on the caller's (control) thread.
    pub fn drain_retired(&self) {
        let drained = {
            let mut retired = lock(&self.retired);
            std::mem::take(&mut *retired)
        };
        for lane in drained {
            let vm = lock(&lane.processor).take();
            drop(vm);
        }
    }

    /// Immediately stop all active and starting lanes on this mixer.
    pub fn stop_all(&self) {
        let pending = {
            let mut q = lock(&self.pending_attach);
            self.has_pending_attach.store(false, Ordering::Release);
            std::mem::take(&mut *q)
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

    /// Core mix pass into `mix_out` (length `actual_frames * channels`, already zeroed).
    fn mix_into_interleaved(
        &self,
        state: &mut RenderState,
        mix_out: &mut [f32],
        actual_frames: usize,
        channels: usize,
        start_frame: u64,
        offline: bool,
    ) {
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
                state.lanes.append(&mut *pending);
                self.has_pending_attach.store(false, Ordering::Release);
            }
        }

        let frames_u32 = u32::try_from(actual_frames).unwrap_or(u32::MAX);
        let mut idx = 0usize;
        while idx < state.lanes.len() {
            let remove = {
                let Some(lane) = state.lanes.get(idx) else {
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
                            {
                                if state.lane_scratch.len() < lane_samples {
                                    state.lane_scratch.resize(lane_samples, 0.0);
                                }
                                if let Some(scratch) = state.lane_scratch.get_mut(..lane_samples) {
                                    vm.render(scratch, frames_u32, start_frame);
                                    accumulate_lane_interleaved(
                                        mix_out,
                                        channels,
                                        scratch,
                                        lane_channels,
                                        actual_frames,
                                    );
                                }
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
            if remove {
                let lane = state.lanes.swap_remove(idx);
                state.deferred_retired.push(lane);
            } else {
                idx = idx.saturating_add(1);
            }
        }

        if !state.deferred_retired.is_empty()
            && let Ok(mut retired) = self.retired.try_lock()
        {
            retired.append(&mut state.deferred_retired);
        }

        for sample in mix_out.iter_mut() {
            *sample = sanitize_and_soft_clip(*sample);
        }
    }

    /// Pull `frames` interleaved PCM frames (`channels` channels) into `out`.
    /// Returns the number of frames rendered (clamped to `out.len() / channels`).
    ///
    /// Safe to invoke directly from real-time OS audio callbacks: never blocks
    /// on main-thread locks in real-time mode, sums all active lanes, sanitizes
    /// NaN/Inf to silence, and soft-clips peaks smoothly into `[-1.0, 1.0]`.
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
            self.mix_into_interleaved(
                &mut state,
                out_slice,
                actual_frames,
                channels,
                start_frame,
                offline,
            );
        }
        self.advance_clock(actual_frames, sample_rate, offline);
        actual_frames
    }

    /// Pull `frames` planar (non-interleaved) PCM frames directly into host
    /// per-channel buffers (e.g. CoreAudio `AVAudioSourceNode` `AudioBufferList`).
    /// Returns the number of frames rendered.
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

        let Some(sample_count) = actual_frames.checked_mul(ch_count) else {
            self.advance_clock(actual_frames, sample_rate, offline);
            return actual_frames;
        };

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
            if state.mix_scratch.len() < sample_count {
                state.mix_scratch.resize(sample_count, 0.0);
            }
            // Temporarily move `mix_scratch` out so `lane_scratch` and `mix_scratch`
            // are disjoint borrows during `mix_into_interleaved` with zero allocation.
            let mut mix_scratch = std::mem::take(&mut state.mix_scratch);
            if let Some(mix_slice) = mix_scratch.get_mut(..sample_count) {
                mix_slice.fill(0.0);
                self.mix_into_interleaved(
                    &mut state,
                    mix_slice,
                    actual_frames,
                    ch_count,
                    start_frame,
                    offline,
                );
                for (frame_idx, frame_samples) in mix_slice.chunks_exact(ch_count).enumerate() {
                    for (ch_slice, &sample) in
                        channels_out.iter_mut().zip(frame_samples.iter())
                    {
                        if let Some(slot) = ch_slice.get_mut(frame_idx) {
                            *slot = sample;
                        }
                    }
                }
            }
            state.mix_scratch = mix_scratch;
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
        mixer.register_lane(&lane);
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
                    if let Some(owner) = weak.upgrade() {
                        let mut slot = lock(&owner.lane.processor);
                        if shared.state.load(Ordering::Acquire) == STARTING {
                            *slot = Some(vm);
                            drop(slot);
                            let _ = shared.state.compare_exchange(
                                STARTING,
                                RUNNING,
                                Ordering::AcqRel,
                                Ordering::Acquire,
                            );
                            shared.notify();
                            mixer.attach_ready_lane(owner.lane.clone());
                        } else {
                            drop(slot);
                            lane.mark_inactive(&mixer);
                            mixer.notify_init_change();
                        }
                    } else {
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
pub(super) static AUDIO_TEST_LOCK: Mutex<()> = Mutex::new(());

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
        broken.render(&mut out, 64, 0);
        assert!(out.iter().all(|v| *v == 0.0));
        assert!(broken.finished());
        assert!(broken.shared().error.get().unwrap().contains("budget"));
        good.render(&mut out, 64, 0);
        assert!(out.iter().all(|v| *v == 0.25));
        assert!(!good.finished());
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

    struct ResetOffline;
    impl Drop for ResetOffline {
        fn drop(&mut self) {
            set_render_offline(false, ProcessorFormat::default());
        }
    }

    #[test]
    fn mixer_sums_lanes_sanitizes_nan_soft_clips_and_renders_planar() {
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
            // -0.25 + NaN = NaN -> sanitized to 0.0
            assert_eq!(pair[1], 0.0, "right NaN must be sanitized");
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
    fn offline_host_format_clock_and_rendering_follow_upstream() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let _reset = ResetOffline;
        set_render_offline(
            true,
            ProcessorFormat {
                sample_rate: 22050,
                channels: 1,
                max_frames: 17,
            },
        );
        assert_eq!(offline_clock(), Some((0, 22050)));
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
        let mixer = Arc::new(AudioProcessorMixer::new());
        let handle = ProcessorHandle::start(
            mixer,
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
        assert_eq!(offline_clock(), Some((0, 22050)));
        set_offline_frame(22050);
        let vm = super::super::ScriptVm::new();
        vm.install_rive_globals().unwrap();
        let (time, frame, rate): (f64, f64, u32) = vm
            .lua()
            .load("return Audio.time(),Audio.timeFrame(),Audio.sampleRate()")
            .eval()
            .unwrap();
        assert_eq!((time, frame, rate), (1.0, 22050.0, 22050));
        set_render_offline(
            true,
            ProcessorFormat {
                sample_rate: 0,
                channels: 0,
                max_frames: 0,
            },
        );
        assert_eq!(offline_clock(), Some((0, 1)));
        assert_eq!(
            offline_state().format,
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
        set_render_offline(false, ProcessorFormat::default());
        assert_eq!(offline_clock(), None);
        assert_eq!(offline_state().frame, 0);
    }

    #[test]
    fn offline_block_has_no_deadline_even_after_warmup() {
        let _guard = AUDIO_TEST_LOCK.lock().unwrap();
        let _reset = ResetOffline;
        set_render_offline(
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
            Arc::new(AudioProcessorMixer::new()),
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
}
