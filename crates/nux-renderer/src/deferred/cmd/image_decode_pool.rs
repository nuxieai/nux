//! Bounded parallel CPU image decoding for deferred command recording and replay.
//!
//! Two complementary paths share a single bounded worker pool (`<= 4` threads)
//! and a single unified in-flight memory budget (`64 MiB` decoded RGBA8,
//! `24 MiB` encoded payload copies):
//! 1. **Speculative pre-decode (`PredecodeBatch` / `PredecodeSnapshot`)**: When
//!    `DeferredSession` is bound to a real GPU backend
//!    (`Factory::supports_decoded_rgba8_upload`), `DeferredFactory::decode_image`
//!    kicks off background CPU decoding as soon as image bytes are registered
//!    (in FIFO order up to the unified budget), overlapping decoding with app
//!    open, font/script/shader setup, and initial layout/draw recording.
//!    Taking a frame snapshot freezes the active batch so later registrations on
//!    an un-reset session never become owned by an earlier snapshot.
//! 2. **Bounded-window batch decode (`BatchImagePredecoder`)**: Lazily
//!    initialized only when `replay_render_commands` actually encounters an
//!    un-predecoded `RenderCmd::DecodeImage` (zero scan cost on steady-state
//!    image-free frames), decoding remaining images concurrently in a rolling
//!    window while GPU texture uploads execute strictly sequentially on the
//!    replay thread in exact command-stream order.
//!
//! Decoded-byte budget leases stay held until GPU upload completes and the
//! returned [`TakenDecodedImage`] (or inline [`DecodedLease`]) is dropped.
//! Before any inline fallback decode runs, conflicting background jobs across
//! the pool (including any retained un-replayed frames) are evicted atomically
//! so peak decoded memory stays within the 64 MiB ceiling. Teardown (`Drop` on
//! `PredecodeBatch` / `BatchImagePredecoder`) cancels queued work and waits for
//! any actively running decode in that batch to finish and release its buffers
//! and leases.

use nux_image_codec::DecodedImageRgba;
#[cfg(all(test, not(target_arch = "wasm32")))]
use std::cell::Cell;
#[cfg(not(target_arch = "wasm32"))]
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError, Weak,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
};

/// Maximum concurrent CPU image decode worker threads.
/// Capped at 4 so mobile devices (6-core iOS / 4-8 core Android) get ~3.4x
/// multi-image decode speedup without starving UI/audio/GPU threads or
/// over-committing transient decoded pixel memory.
#[cfg(not(target_arch = "wasm32"))]
const MAX_DECODE_WORKERS: usize = 4;

/// Rolling in-flight job count for replay-time batch pre-decoding. Keeping two
/// extra slots queued ahead of the 4 workers prevents worker stalls while the
/// replay thread uploads a finished bitmap to the GPU.
#[cfg(not(target_arch = "wasm32"))]
const BATCH_PREDECODE_WINDOW: usize = MAX_DECODE_WORKERS + 2;

/// Unified decoded RGBA8 in-flight byte ceiling across speculative pre-decode,
/// rolling-window replay batches, and inline fallback decodes (64 MiB =
/// 16 × 1024×1024 RGBA8 or 4 × 2048×2048 RGBA8 or 1 × 4096×4096 RGBA8).
#[cfg(not(target_arch = "wasm32"))]
const MAX_IN_FLIGHT_DECODED_BYTES: usize = 64 * 1024 * 1024;

/// Unified encoded payload copy ceiling across all in-flight jobs (24 MiB).
#[cfg(not(target_arch = "wasm32"))]
const MAX_IN_FLIGHT_ENCODED_BYTES: usize = 24 * 1024 * 1024;

/// Returns `true` when `encoded` carries a KTX2 magic header under `rive-ktx2`
/// so deferred pre-decoding leaves compressed GPU block textures to
/// `Factory::decode_image`.
pub(crate) fn is_ktx2_bytes(encoded: &[u8]) -> bool {
    #[cfg(feature = "rive-ktx2")]
    {
        encoded.len() >= 12 && encoded.get(..4) == Some(&[0xab, 0x4b, 0x54, 0x58])
    }
    #[cfg(not(feature = "rive-ktx2"))]
    {
        let _ = encoded;
        false
    }
}

/// Pure-Rust PNG decoder matching `ExactBitmapDecoder` on non-Apple targets.
#[cfg(all(feature = "software-decoders", not(target_vendor = "apple")))]
#[allow(dead_code)]
pub(crate) fn decode_source_png_rgba(encoded: &[u8]) -> Option<DecodedImageRgba> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(encoded));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut decoded = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut decoded).ok()?;
    decoded.truncate(info.buffer_size());
    let mut pixels = match (info.color_type, info.bit_depth) {
        (png::ColorType::Rgba, png::BitDepth::Eight) => decoded,
        (png::ColorType::Rgb, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(decoded.len().checked_div(3)?.checked_mul(4)?);
            for rgb in decoded.chunks_exact(3) {
                if let [r, g, b] = *rgb {
                    out.extend_from_slice(&[r, g, b, 255]);
                }
            }
            out
        }
        (png::ColorType::Grayscale, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(decoded.len().checked_mul(4)?);
            for gray in decoded {
                out.extend_from_slice(&[gray, gray, gray, 255]);
            }
            out
        }
        (png::ColorType::GrayscaleAlpha, png::BitDepth::Eight) => {
            let mut out = Vec::with_capacity(decoded.len().checked_mul(2)?);
            for ga in decoded.chunks_exact(2) {
                if let [gray, alpha] = *ga {
                    out.extend_from_slice(&[gray, gray, gray, alpha]);
                }
            }
            out
        }
        _ => return None,
    };
    for pixel in pixels.chunks_exact_mut(4) {
        if let [r, g, b, a] = pixel {
            let alpha = u16::from(*a);
            let premul = |c: u8| -> u8 {
                let prod = u16::from(c).saturating_mul(alpha).saturating_add(127);
                (prod / 255) as u8
            };
            *r = premul(*r);
            *g = premul(*g);
            *b = premul(*b);
        }
    }
    Some(DecodedImageRgba {
        width: info.width,
        height: info.height,
        pixels,
    })
}

/// Canonical CPU image decode matching the backend's `BitmapDecoderContract`
/// implementation on every platform.
#[allow(dead_code)]
pub(crate) fn decode_deferred_image_rgba(encoded: &[u8]) -> Option<DecodedImageRgba> {
    #[cfg(all(feature = "software-decoders", not(target_vendor = "apple")))]
    if encoded.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_source_png_rgba(encoded);
    }
    nux_image_codec::decode_image_rgba(encoded)
}

/// RAII lease on the pool's decoded-byte budget. Dropping it releases the
/// reservation and wakes any inline fallback waiting on memory headroom.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct DecodedLease {
    pool: &'static ImageDecodePool,
    bytes: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for DecodedLease {
    fn drop(&mut self) {
        if self.bytes > 0 {
            self.pool.release_decoded(self.bytes);
        }
    }
}

/// RAII lease on the pool's encoded-byte copy budget. Dropped immediately once
/// a worker finishes decoding or a job is cancelled.
#[cfg(not(target_arch = "wasm32"))]
struct EncodedLease {
    pool: &'static ImageDecodePool,
    bytes: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for EncodedLease {
    fn drop(&mut self) {
        if self.bytes > 0 {
            self.pool.release_encoded(self.bytes);
        }
    }
}

/// A pre-decoded RGBA8 bitmap paired with its decoded-byte budget lease so the
/// pool's memory ceiling stays enforced until GPU texture upload finishes and
/// the bitmap is dropped.
pub(crate) struct TakenDecodedImage {
    pub bitmap: DecodedImageRgba,
    #[cfg(not(target_arch = "wasm32"))]
    _decoded_lease: DecodedLease,
}

/// Outcome of claiming a pre-decoded image on the replay thread.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) enum TakePredecoded {
    /// Image decoded cleanly into tightly-packed premultiplied RGBA8.
    Decoded(TakenDecodedImage),
    /// Decoding ran and rejected the payload; caller should store `None`
    /// without re-decoding the same corrupt bytes.
    DecodeFailed,
    /// Pre-decode was never queued, already consumed by an earlier replay of
    /// the same frame, or cancelled; caller should decode from the stream blob.
    Unavailable,
}

/// Returns `true` when background worker threads are configured and running on
/// this platform (always `false` on `wasm32`, single-core hosts, or if OS
/// thread creation failed).
pub(crate) fn has_background_decode_workers() -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    {
        ImageDecodePool::current().try_ensure_workers_started()
    }
    #[cfg(target_arch = "wasm32")]
    {
        false
    }
}

/// Enforce the unified 64 MiB decoded-byte ceiling atomically before any inline
/// fallback decode on the replay thread: evict (cancel + drain) conflicting
/// rolling-window, speculative, and pool-wide outstanding jobs until
/// `in_flight_decoded + needed` fits within the ceiling, then hold an RAII
/// [`DecodedLease`] through the inline decode and GPU upload.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn prepare_inline_decoded_budget(
    encoded: &[u8],
    predecoded: Option<&PredecodeSnapshot>,
    batch_predecoder: Option<&mut BatchImagePredecoder<'_>>,
) -> Option<DecodedLease> {
    let needed = header_decoded_bytes(encoded)?;
    let pool = ImageDecodePool::current();
    let headroom = needed.min(MAX_IN_FLIGHT_DECODED_BYTES);
    if pool.in_flight_decoded().saturating_add(headroom) > MAX_IN_FLIGHT_DECODED_BYTES {
        if let Some(batch) = batch_predecoder {
            batch.evict_until_budget_fits(headroom);
        }
    }
    if pool.in_flight_decoded().saturating_add(headroom) > MAX_IN_FLIGHT_DECODED_BYTES {
        if let Some(snapshot) = predecoded {
            snapshot.evict_until_budget_fits(headroom);
        }
    }
    Some(pool.acquire_inline_decoded(needed))
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct DecodedLease;

#[cfg(target_arch = "wasm32")]
pub(crate) fn prepare_inline_decoded_budget(
    _encoded: &[u8],
    _predecoded: Option<&PredecodeSnapshot>,
    _batch_predecoder: Option<&mut BatchImagePredecoder<'_>>,
) -> Option<DecodedLease> {
    None
}

/// Always derive the decoded RGBA8 byte footprint from the actual encoded image
/// header rather than trusting `DecodeImagePod` metadata (which external
/// `replay_render_commands` callers can supply independently of the blob).
#[cfg(not(target_arch = "wasm32"))]
fn header_decoded_bytes(encoded: &[u8]) -> Option<usize> {
    let (w, h) = if let Some(dims) = nux_image_codec::peek_encoded_image_dimensions(encoded) {
        (dims.width, dims.height)
    } else {
        super::deferred_cmd::sniff_image_size(encoded)?
    };
    if w == 0 || h == 0 {
        return None;
    }
    usize::try_from(w)
        .ok()?
        .checked_mul(usize::try_from(h).ok()?)?
        .checked_mul(4)
}

#[cfg(not(target_arch = "wasm32"))]
enum JobState {
    Pending {
        encoded: Vec<u8>,
        encoded_lease: EncodedLease,
        decoded_lease: DecodedLease,
    },
    Running,
    Ready(Option<TakenDecodedImage>),
    Cancelled,
    Consumed,
}

#[cfg(not(target_arch = "wasm32"))]
struct DecodeJob {
    state: Mutex<JobState>,
    ready: Condvar,
    cancelled: AtomicBool,
}

#[cfg(not(target_arch = "wasm32"))]
struct RunningResetGuard<'a> {
    job: &'a DecodeJob,
    completed: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> RunningResetGuard<'a> {
    fn new(job: &'a DecodeJob) -> Self {
        Self {
            job,
            completed: false,
        }
    }

    fn defuse(&mut self) {
        self.completed = true;
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for RunningResetGuard<'_> {
    fn drop(&mut self) {
        if !self.completed {
            let mut guard = self
                .job
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if matches!(*guard, JobState::Running) {
                *guard = JobState::Cancelled;
            }
            drop(guard);
            self.job.ready.notify_all();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl DecodeJob {
    fn new(encoded: Vec<u8>, encoded_lease: EncodedLease, decoded_lease: DecodedLease) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(JobState::Pending {
                encoded,
                encoded_lease,
                decoded_lease,
            }),
            ready: Condvar::new(),
            cancelled: AtomicBool::new(false),
        })
    }

    fn is_active(&self) -> bool {
        if self.cancelled.load(Ordering::Acquire) {
            return false;
        }
        let guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        matches!(
            *guard,
            JobState::Pending { .. } | JobState::Running | JobState::Ready(_)
        )
    }

    fn run(&self) {
        // Declare the panic guard *before* moving out encoded/lease ownership
        // so that on unwind, `encoded`, `encoded_lease`, and `decoded_lease`
        // drop BEFORE `RunningResetGuard::drop` publishes `Cancelled` and wakes
        // any teardown `wait_if_running` barrier.
        let mut running_guard = RunningResetGuard::new(self);
        let (encoded, encoded_lease, decoded_lease) = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if self.cancelled.load(Ordering::Acquire) {
                // Leave `Pending` cleanup exclusively to `cancel()` so teardown
                // never observes `Cancelled` while a worker still holds buffers
                // or budget leases to drop outside the lock.
                running_guard.defuse();
                return;
            }
            match std::mem::replace(&mut *guard, JobState::Running) {
                JobState::Pending {
                    encoded,
                    encoded_lease,
                    decoded_lease,
                } => (encoded, encoded_lease, decoded_lease),
                other => {
                    *guard = other;
                    running_guard.defuse();
                    return;
                }
            }
        };

        let decoded = decode_deferred_image_rgba(&encoded);
        drop(encoded);
        drop(encoded_lease);

        let ready_value = decoded.map(|bitmap| TakenDecodedImage {
            bitmap,
            _decoded_lease: decoded_lease,
        });

        // If cancelled while running, keep state `Running` until pixels and the
        // decoded budget lease are completely dropped outside `job.state`, so
        // any teardown `wait_if_running` barrier observes 0 retained bytes as
        // soon as it returns.
        if self.cancelled.load(Ordering::Acquire) {
            drop(ready_value);
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            *guard = JobState::Cancelled;
            running_guard.defuse();
            drop(guard);
            self.ready.notify_all();
            return;
        }

        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if self.cancelled.load(Ordering::Acquire) {
            drop(guard);
            drop(ready_value);
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            *guard = JobState::Cancelled;
            running_guard.defuse();
            drop(guard);
            self.ready.notify_all();
            return;
        }
        *guard = JobState::Ready(ready_value);
        running_guard.defuse();
        drop(guard);
        self.ready.notify_all();
    }

    fn take_or_decode_inline(&self) -> TakePredecoded {
        let mut running_guard = RunningResetGuard::new(self);
        let pending = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                match *guard {
                    JobState::Pending { .. } if self.cancelled.load(Ordering::Acquire) => {
                        // Leave `Pending` cleanup exclusively to `cancel()`.
                        running_guard.defuse();
                        return TakePredecoded::Unavailable;
                    }
                    JobState::Running => {
                        guard = self
                            .ready
                            .wait(guard)
                            .unwrap_or_else(PoisonError::into_inner);
                        continue;
                    }
                    JobState::Cancelled | JobState::Consumed => {
                        running_guard.defuse();
                        return TakePredecoded::Unavailable;
                    }
                    JobState::Ready(_) | JobState::Pending { .. } => {}
                }
                match std::mem::replace(&mut *guard, JobState::Consumed) {
                    JobState::Ready(Some(taken)) => {
                        running_guard.defuse();
                        return TakePredecoded::Decoded(taken);
                    }
                    JobState::Ready(None) => {
                        running_guard.defuse();
                        return TakePredecoded::DecodeFailed;
                    }
                    JobState::Pending {
                        encoded,
                        encoded_lease,
                        decoded_lease,
                    } => {
                        *guard = JobState::Running;
                        break Some((encoded, encoded_lease, decoded_lease));
                    }
                    other => {
                        *guard = other;
                        running_guard.defuse();
                        return TakePredecoded::Unavailable;
                    }
                }
            }
        };

        let Some((encoded, encoded_lease, decoded_lease)) = pending else {
            running_guard.defuse();
            return TakePredecoded::Unavailable;
        };
        let decoded = decode_deferred_image_rgba(&encoded);
        drop(encoded);
        drop(encoded_lease);

        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = JobState::Consumed;
        running_guard.defuse();
        drop(guard);
        self.ready.notify_all();

        match decoded {
            Some(bitmap) => TakePredecoded::Decoded(TakenDecodedImage {
                bitmap,
                _decoded_lease: decoded_lease,
            }),
            None => TakePredecoded::DecodeFailed,
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let dropped = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            match *guard {
                JobState::Pending { .. } | JobState::Ready(_) => {
                    Some(std::mem::replace(&mut *guard, JobState::Cancelled))
                }
                JobState::Running | JobState::Cancelled | JobState::Consumed => None,
            }
        };
        // Drop leases and buffers strictly outside `self.state` to keep lock
        // nesting depth at 1.
        drop(dropped);
        self.ready.notify_all();
    }

    fn wait_if_running(&self) {
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        while matches!(*guard, JobState::Running) {
            guard = self
                .ready
                .wait(guard)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct PoolBudget {
    in_flight_decoded: usize,
    in_flight_encoded: usize,
    evictable: Vec<Weak<DecodeJob>>,
}

#[cfg(not(target_arch = "wasm32"))]
struct ImageDecodePool {
    queue: Mutex<VecDeque<Arc<DecodeJob>>>,
    wake: Condvar,
    budget: Mutex<PoolBudget>,
    budget_freed: Condvar,
    spawn_lock: Mutex<()>,
    active_workers: AtomicUsize,
    worker_count: usize,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
thread_local! {
    static TEST_POOL_OVERRIDE: Cell<Option<&'static ImageDecodePool>> = const { Cell::new(None) };
}

#[cfg(not(target_arch = "wasm32"))]
impl ImageDecodePool {
    fn global() -> &'static Self {
        static POOL: OnceLock<ImageDecodePool> = OnceLock::new();
        POOL.get_or_init(Self::new)
    }

    fn current() -> &'static Self {
        #[cfg(test)]
        if let Some(pool) = TEST_POOL_OVERRIDE.with(Cell::get) {
            return pool;
        }
        Self::global()
    }

    fn new() -> Self {
        let parallelism = thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(MAX_DECODE_WORKERS);
        let worker_count = parallelism.clamp(1, MAX_DECODE_WORKERS);
        Self {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            budget: Mutex::new(PoolBudget::default()),
            budget_freed: Condvar::new(),
            spawn_lock: Mutex::new(()),
            active_workers: AtomicUsize::new(0),
            worker_count,
        }
    }

    fn try_ensure_workers_started(&'static self) -> bool {
        if self.worker_count <= 1 {
            return false;
        }
        if self.active_workers.load(Ordering::Acquire) > 0 {
            return true;
        }
        let _spawn_guard = self
            .spawn_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.active_workers.load(Ordering::Acquire) > 0 {
            return true;
        }
        let mut spawned = 0usize;
        for worker_idx in 0..self.worker_count {
            let name = format!("nux-img-decode-{worker_idx}");
            if thread::Builder::new()
                .name(name)
                .spawn(move || {
                    self.worker_loop();
                })
                .is_ok()
            {
                spawned = spawned.saturating_add(1);
            }
        }
        self.active_workers.store(spawned, Ordering::Release);
        spawned > 0
    }

    fn worker_loop(&'static self) {
        loop {
            let job = {
                let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
                while queue.is_empty() {
                    queue = self
                        .wake
                        .wait(queue)
                        .unwrap_or_else(PoisonError::into_inner);
                }
                queue.pop_front()
            };
            if let Some(job) = job {
                #[cfg(target_vendor = "apple")]
                objc2::rc::autoreleasepool(|_| job.run());
                #[cfg(not(target_vendor = "apple"))]
                job.run();
            }
        }
    }

    /// Atomically reserve decoded/encoded budget, build a [`DecodeJob`], and
    /// register it in the pool-wide eviction list before submission.
    fn try_create_job(
        &'static self,
        decoded_bytes: usize,
        encoded: &[u8],
    ) -> Option<Arc<DecodeJob>> {
        let encoded_bytes = encoded.len();
        if decoded_bytes > MAX_IN_FLIGHT_DECODED_BYTES
            || encoded_bytes > MAX_IN_FLIGHT_ENCODED_BYTES
        {
            return None;
        }
        let (decoded_lease, encoded_lease) = {
            let mut budget = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
            let next_decoded = budget.in_flight_decoded.checked_add(decoded_bytes)?;
            let next_encoded = budget.in_flight_encoded.checked_add(encoded_bytes)?;
            if next_decoded > MAX_IN_FLIGHT_DECODED_BYTES
                || next_encoded > MAX_IN_FLIGHT_ENCODED_BYTES
            {
                return None;
            }
            budget.in_flight_decoded = next_decoded;
            budget.in_flight_encoded = next_encoded;
            (
                DecodedLease {
                    pool: self,
                    bytes: decoded_bytes,
                },
                EncodedLease {
                    pool: self,
                    bytes: encoded_bytes,
                },
            )
        };
        let job = DecodeJob::new(encoded.to_vec(), encoded_lease, decoded_lease);
        let mut budget = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
        if budget.evictable.len() >= 64 {
            budget.evictable.retain(|weak| weak.strong_count() > 0);
        }
        budget.evictable.push(Arc::downgrade(&job));
        drop(budget);
        self.budget_freed.notify_all();
        Some(job)
    }

    /// Atomically enforce `in_flight_decoded + headroom <= MAX_IN_FLIGHT_DECODED_BYTES`
    /// across ALL outstanding frames/replays before admitting an inline decode,
    /// evicting background jobs from any live batch or waiting for concurrent
    /// inline uploads to release their leases.
    fn acquire_inline_decoded(&'static self, decoded_bytes: usize) -> DecodedLease {
        let headroom = decoded_bytes.min(MAX_IN_FLIGHT_DECODED_BYTES);
        let mut budget = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
        loop {
            if budget.in_flight_decoded.saturating_add(headroom) <= MAX_IN_FLIGHT_DECODED_BYTES {
                budget.in_flight_decoded = budget.in_flight_decoded.saturating_add(decoded_bytes);
                return DecodedLease {
                    pool: self,
                    bytes: decoded_bytes,
                };
            }
            let mut victim = None;
            while let Some(weak) = budget.evictable.pop() {
                if let Some(job) = weak.upgrade() {
                    victim = Some(job);
                    break;
                }
            }
            if let Some(job) = victim {
                // Cancel and drain strictly outside `self.budget` to keep lock
                // nesting depth at 1.
                drop(budget);
                job.cancel();
                job.wait_if_running();
                budget = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
                continue;
            }
            budget = self
                .budget_freed
                .wait(budget)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }

    fn in_flight_decoded(&self) -> usize {
        self.budget
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .in_flight_decoded
    }

    fn release_decoded(&'static self, bytes: usize) {
        let mut budget = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
        budget.in_flight_decoded = budget.in_flight_decoded.saturating_sub(bytes);
        drop(budget);
        self.budget_freed.notify_all();
    }

    fn release_encoded(&'static self, bytes: usize) {
        let mut budget = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
        budget.in_flight_encoded = budget.in_flight_encoded.saturating_sub(bytes);
    }

    fn submit(&'static self, job: Arc<DecodeJob>) -> bool {
        if !self.try_ensure_workers_started() {
            return false;
        }
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.push_back(job);
        drop(queue);
        self.wake.notify_one();
        true
    }

    #[cfg(test)]
    fn in_flight_bytes(&self) -> (usize, usize) {
        let budget = self.budget.lock().unwrap_or_else(PoisonError::into_inner);
        (budget.in_flight_decoded, budget.in_flight_encoded)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) struct IsolatedTestPoolGuard {
    prev: Option<&'static ImageDecodePool>,
}

#[cfg(all(test, not(target_arch = "wasm32")))]
impl Drop for IsolatedTestPoolGuard {
    fn drop(&mut self) {
        TEST_POOL_OVERRIDE.with(|slot| slot.set(self.prev));
    }
}

/// Bind the current test thread to a module-isolated `ImageDecodePool` so
/// exact byte-budget assertions cannot race with unrelated parallel unit tests
/// executing against `ImageDecodePool::global()`.
#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn enter_isolated_test_pool() -> IsolatedTestPoolGuard {
    static ISOLATED: OnceLock<ImageDecodePool> = OnceLock::new();
    let pool = ISOLATED.get_or_init(ImageDecodePool::new);
    let prev = TEST_POOL_OVERRIDE.with(|slot| slot.replace(Some(pool)));
    IsolatedTestPoolGuard { prev }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(crate) fn pool_in_flight_bytes_for_test() -> (usize, usize) {
    ImageDecodePool::current().in_flight_bytes()
}

/// Per-segment speculative pre-decode batch owned via `Arc` by
/// `DeferredFactory` and frozen at `snapshot_frame` time so subsequent
/// registrations on an un-reset session never mutate an earlier snapshot.
/// When the last `Arc` drops (after replay, frame discard, or factory
/// teardown), all unconsumed jobs are cancelled and any actively running decode
/// in this batch finishes and drops its buffers and budget leases before `Drop`
/// returns.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct PredecodeBatchState {
    jobs: HashMap<(u32, u32), Arc<DecodeJob>>,
    order: Vec<(u32, u32)>,
    frozen: bool,
    budget_saturated: bool,
}

#[cfg(not(target_arch = "wasm32"))]
pub struct PredecodeBatch {
    pool: &'static ImageDecodePool,
    state: Mutex<PredecodeBatchState>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for PredecodeBatch {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl PredecodeBatch {
    pub fn new() -> Self {
        Self {
            pool: ImageDecodePool::current(),
            state: Mutex::new(PredecodeBatchState::default()),
        }
    }

    pub(crate) fn freeze(&self) {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .frozen = true;
    }

    pub(crate) fn is_frozen(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .frozen
    }

    pub(crate) fn is_budget_saturated(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .budget_saturated
    }

    /// Attempt to enqueue speculative background CPU decoding for an image
    /// recorded in the current frame. Returns `true` if queued, or `false` if
    /// skipped (batch frozen, KTX2, unknown header, no background workers, or
    /// FIFO budget already saturated).
    pub(crate) fn enqueue(&self, id: u32, generation: u32, encoded: &[u8]) -> bool {
        if encoded.is_empty() || is_ktx2_bytes(encoded) {
            return false;
        }
        {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.frozen || state.budget_saturated {
                return false;
            }
        }
        let pool = self.pool;
        if !pool.try_ensure_workers_started() {
            return false;
        }
        let Some(expected_decoded) = header_decoded_bytes(encoded) else {
            return false;
        };
        let Some(job) = pool.try_create_job(expected_decoded, encoded) else {
            // Preserve FIFO admission order: once an image cannot fit the
            // unified budget, stop admitting later speculative images behind it
            // so replay can reclaim earlier images cleanly without overshoot.
            self.state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .budget_saturated = true;
            return false;
        };
        let replaced = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.frozen || state.budget_saturated {
                drop(state);
                job.cancel();
                return false;
            }
            if !pool.submit(Arc::clone(&job)) {
                drop(state);
                job.cancel();
                return false;
            }
            state.order.push((id, generation));
            state.jobs.insert((id, generation), job)
        };
        if let Some(prev) = replaced {
            prev.cancel();
            prev.wait_if_running();
        }
        true
    }

    pub(crate) fn has_active(&self, id: u32, generation: u32) -> bool {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .jobs
            .get(&(id, generation))
            .is_some_and(|job| job.is_active())
    }

    pub(crate) fn take(&self, id: u32, generation: u32) -> TakePredecoded {
        let job = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.jobs.remove(&(id, generation))
        };
        match job {
            Some(job) => job.take_or_decode_inline(),
            None => TakePredecoded::Unavailable,
        }
    }

    /// Evict unconsumed jobs (newest/farthest first) synchronously until
    /// `pool.in_flight_decoded() + headroom <= MAX_IN_FLIGHT_DECODED_BYTES`
    /// or no jobs remain in this batch.
    fn evict_until_budget_fits(&self, headroom: usize) {
        let pool = self.pool;
        while pool.in_flight_decoded().saturating_add(headroom) > MAX_IN_FLIGHT_DECODED_BYTES {
            let next_job = {
                let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
                let mut found = None;
                while let Some(key) = state.order.pop() {
                    if let Some(job) = state.jobs.remove(&key) {
                        found = Some(job);
                        break;
                    }
                }
                found
            };
            let Some(job) = next_job else {
                break;
            };
            job.cancel();
            job.wait_if_running();
        }
    }

    pub fn len(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .jobs
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[cfg(test)]
    pub(crate) fn wait_all_finished_for_test(&self) {
        let jobs: Vec<Arc<DecodeJob>> = {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.jobs.values().cloned().collect()
        };
        for job in jobs {
            let mut guard = job.state.lock().unwrap_or_else(PoisonError::into_inner);
            while matches!(*guard, JobState::Pending { .. } | JobState::Running) {
                guard = job
                    .ready
                    .wait(guard)
                    .unwrap_or_else(PoisonError::into_inner);
            }
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for PredecodeBatch {
    fn drop(&mut self) {
        let jobs: Vec<Arc<DecodeJob>> = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.order.clear();
            state.jobs.drain().map(|(_, job)| job).collect()
        };
        for job in &jobs {
            job.cancel();
        }
        for job in &jobs {
            job.wait_if_running();
        }
    }
}

/// Immutable snapshot of frozen [`PredecodeBatch`] segments belonging to a
/// single captured `DeferredFrame`. Subsequent registrations on the originating
/// `DeferredSession` allocate a fresh batch and can never mutate or leak into
/// this snapshot.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Default)]
pub struct PredecodeSnapshot {
    batches: Vec<Arc<PredecodeBatch>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PredecodeSnapshot {
    pub(crate) fn from_batches(batches: Vec<Arc<PredecodeBatch>>) -> Option<Self> {
        if batches.is_empty() {
            None
        } else {
            Some(Self { batches })
        }
    }

    pub(crate) fn has_active(&self, id: u32, generation: u32) -> bool {
        self.batches
            .iter()
            .any(|batch| batch.has_active(id, generation))
    }

    pub(crate) fn take(&self, id: u32, generation: u32) -> TakePredecoded {
        for batch in &self.batches {
            match batch.take(id, generation) {
                TakePredecoded::Unavailable => continue,
                other => return other,
            }
        }
        TakePredecoded::Unavailable
    }

    fn evict_until_budget_fits(&self, headroom: usize) {
        for batch in self.batches.iter().rev() {
            batch.evict_until_budget_fits(headroom);
            if batch.pool.in_flight_decoded().saturating_add(headroom)
                <= MAX_IN_FLIGHT_DECODED_BYTES
            {
                break;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.batches
            .iter()
            .fold(0usize, |acc, batch| acc.saturating_add(batch.len()))
    }

    pub fn is_empty(&self) -> bool {
        self.batches.iter().all(|batch| batch.is_empty())
    }

    #[cfg(test)]
    pub(crate) fn wait_all_finished_for_test(&self) {
        for batch in &self.batches {
            batch.wait_all_finished_for_test();
        }
    }

    #[cfg(test)]
    pub(crate) fn weak_batches_for_test(&self) -> Vec<Weak<PredecodeBatch>> {
        self.batches.iter().map(Arc::downgrade).collect()
    }
}

/// Zero-overhead no-op placeholders on `wasm32` where `std::thread` is unavailable.
#[cfg(target_arch = "wasm32")]
#[derive(Default)]
pub struct PredecodeBatch;

#[cfg(target_arch = "wasm32")]
impl PredecodeBatch {
    pub fn new() -> Self {
        Self
    }

    pub(crate) fn freeze(&self) {}

    pub(crate) fn is_frozen(&self) -> bool {
        true
    }

    pub(crate) fn is_budget_saturated(&self) -> bool {
        false
    }

    pub(crate) fn enqueue(&self, _id: u32, _generation: u32, _encoded: &[u8]) -> bool {
        false
    }

    pub fn len(&self) -> usize {
        0
    }

    pub fn is_empty(&self) -> bool {
        true
    }
}

#[cfg(target_arch = "wasm32")]
#[derive(Clone, Default)]
pub struct PredecodeSnapshot;

#[cfg(target_arch = "wasm32")]
impl PredecodeSnapshot {
    pub(crate) fn from_batches(_batches: Vec<std::sync::Arc<PredecodeBatch>>) -> Option<Self> {
        None
    }

    pub(crate) fn has_active(&self, _id: u32, _generation: u32) -> bool {
        false
    }

    pub(crate) fn take(&self, _id: u32, _generation: u32) -> TakePredecoded {
        TakePredecoded::Unavailable
    }

    pub fn len(&self) -> usize {
        0
    }

    pub fn is_empty(&self) -> bool {
        true
    }
}

/// Descriptor for one un-predecoded `RenderCmd::DecodeImage` entry discovered
/// during the lazy tail-scan after encountering the first un-predecoded image.
#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
pub(crate) struct BatchDecodeDescriptor<'a> {
    pub ordinal: usize,
    pub encoded: &'a [u8],
}

#[cfg(not(target_arch = "wasm32"))]
struct ActiveBatchJob {
    ordinal: usize,
    desc_idx: usize,
    job: Arc<DecodeJob>,
}

/// Rolling-window parallel batch pre-decoder for `replay_render_commands`.
/// Shares the unified decoded/encoded budget on `ImageDecodePool::current()`
/// with `PredecodeBatch`; callers must invoke [`Self::refill_window`] strictly
/// after uploading and dropping each claimed [`TakenDecodedImage`] so decoded
/// memory stays within the hard ceiling during GPU upload.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct BatchImagePredecoder<'a> {
    pool: &'static ImageDecodePool,
    descriptors: Vec<BatchDecodeDescriptor<'a>>,
    next_to_submit: usize,
    active: VecDeque<ActiveBatchJob>,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> BatchImagePredecoder<'a> {
    pub(crate) fn start(descriptors: Vec<BatchDecodeDescriptor<'a>>) -> Option<Self> {
        let pool = ImageDecodePool::current();
        if descriptors.is_empty() || !pool.try_ensure_workers_started() {
            return None;
        }
        let mut batch = Self {
            pool,
            descriptors,
            next_to_submit: 0,
            active: VecDeque::with_capacity(BATCH_PREDECODE_WINDOW),
        };
        batch.refill_window();
        Some(batch)
    }

    pub(crate) fn refill_window(&mut self) {
        let pool = self.pool;
        while self.active.len() < BATCH_PREDECODE_WINDOW
            && self.next_to_submit < self.descriptors.len()
        {
            let desc_idx = self.next_to_submit;
            let Some(desc) = self.descriptors.get(desc_idx) else {
                break;
            };
            let Some(decoded_bytes) = header_decoded_bytes(desc.encoded) else {
                // Unrecognized/invalid header: skip pool copy and let replay
                // fail cleanly inline without blocking later valid images.
                self.next_to_submit = self.next_to_submit.saturating_add(1);
                continue;
            };
            let encoded_bytes = desc.encoded.len();
            if decoded_bytes > MAX_IN_FLIGHT_DECODED_BYTES
                || encoded_bytes > MAX_IN_FLIGHT_ENCODED_BYTES
            {
                // Treat known inline-only oversized images as admission
                // barriers so we do not speculatively decode later images only
                // for this image's inline decode to evict and redo them.
                break;
            }
            let Some(job) = pool.try_create_job(decoded_bytes, desc.encoded) else {
                // Unified pool budget currently full; wait until an in-flight
                // speculative or batch image completes upload and releases its
                // lease.
                break;
            };
            if !pool.submit(Arc::clone(&job)) {
                job.cancel();
                break;
            }
            self.active.push_back(ActiveBatchJob {
                ordinal: desc.ordinal,
                desc_idx,
                job,
            });
            self.next_to_submit = self.next_to_submit.saturating_add(1);
        }
    }

    /// Evict farthest-future active batch jobs (and rewind `next_to_submit` so
    /// they can be re-queued after the inline decode drops its lease) until
    /// `pool.in_flight_decoded() + headroom <= MAX_IN_FLIGHT_DECODED_BYTES`.
    fn evict_until_budget_fits(&mut self, headroom: usize) {
        let pool = self.pool;
        while pool.in_flight_decoded().saturating_add(headroom) > MAX_IN_FLIGHT_DECODED_BYTES {
            let Some(entry) = self.active.pop_back() else {
                break;
            };
            entry.job.cancel();
            entry.job.wait_if_running();
            self.next_to_submit = self.next_to_submit.min(entry.desc_idx);
        }
    }

    pub(crate) fn take(&mut self, ordinal: usize) -> TakePredecoded {
        while let Some(front) = self.active.front() {
            if front.ordinal < ordinal {
                if let Some(stale) = self.active.pop_front() {
                    stale.job.cancel();
                    stale.job.wait_if_running();
                }
            } else {
                break;
            }
        }
        while let Some(desc) = self.descriptors.get(self.next_to_submit) {
            if desc.ordinal < ordinal {
                self.next_to_submit = self.next_to_submit.saturating_add(1);
            } else {
                break;
            }
        }
        if self
            .active
            .front()
            .is_some_and(|entry| entry.ordinal == ordinal)
        {
            if let Some(entry) = self.active.pop_front() {
                entry.job.take_or_decode_inline()
            } else {
                TakePredecoded::Unavailable
            }
        } else {
            if self
                .descriptors
                .get(self.next_to_submit)
                .is_some_and(|desc| desc.ordinal == ordinal)
            {
                self.next_to_submit = self.next_to_submit.saturating_add(1);
            }
            TakePredecoded::Unavailable
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for BatchImagePredecoder<'_> {
    fn drop(&mut self) {
        let entries: Vec<ActiveBatchJob> = self.active.drain(..).collect();
        for entry in &entries {
            entry.job.cancel();
        }
        for entry in &entries {
            entry.job.wait_if_running();
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct BatchImagePredecoder<'a>(std::marker::PhantomData<&'a [u8]>);

#[cfg(target_arch = "wasm32")]
impl<'a> BatchImagePredecoder<'a> {
    pub(crate) fn start(_descriptors: Vec<BatchDecodeDescriptor<'a>>) -> Option<Self> {
        None
    }

    pub(crate) fn refill_window(&mut self) {}

    pub(crate) fn take(&mut self, _ordinal: usize) -> TakePredecoded {
        TakePredecoded::Unavailable
    }
}
