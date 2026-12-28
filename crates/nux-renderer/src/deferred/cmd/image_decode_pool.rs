//! Bounded parallel CPU image decoding for deferred command recording and replay.
//!
//! Two complementary paths share a single bounded worker pool (`<= 4` threads):
//! 1. **Speculative pre-decode (`PredecodeBatch`)**: When `DeferredSession` is
//!    bound to a real GPU backend (`Factory::supports_decoded_rgba8_upload`),
//!    `DeferredFactory::decode_image` kicks off background CPU decoding as soon
//!    as image bytes are registered (up to a bounded per-frame memory budget),
//!    overlapping decoding with app open, font/script/shader setup, and initial
//!    layout/draw recording.
//! 2. **Bounded-window batch decode (`BatchImagePredecoder`)**: During
//!    `replay_render_commands`, any remaining `RenderCmd::DecodeImage` batch
//!    (`>= 2` images, e.g. overflow beyond the speculative budget or direct
//!    frame replay) is decoded concurrently in a rolling window while GPU
//!    texture uploads execute strictly sequentially on the replay thread in
//!    exact command-stream order.
//!
//! All decoded pixel buffers are consumed once and dropped immediately after
//! GPU upload, and any unconsumed jobs are cancelled synchronously on
//! `PredecodeBatch` / `BatchImagePredecoder` drop (including abandoned
//! recordings and teardown drains).

use nux_image_codec::DecodedImageRgba;
#[cfg(not(target_arch = "wasm32"))]
use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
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

/// Per-batch decoded RGBA8 byte ceiling (64 MiB = 16 × 1024×1024 RGBA8 or
/// 4 × 2048×2048 RGBA8). Images above this speculative cap spill cleanly to
/// the rolling-window replay batch decoder so large galleries never pin all
/// decoded bitmaps in CPU RAM simultaneously.
#[cfg(not(target_arch = "wasm32"))]
const MAX_IN_FLIGHT_DECODED_BYTES: usize = 64 * 1024 * 1024;

/// Per-batch encoded payload copy ceiling (24 MiB).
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
pub(crate) fn decode_deferred_image_rgba(encoded: &[u8]) -> Option<DecodedImageRgba> {
    #[cfg(all(feature = "software-decoders", not(target_vendor = "apple")))]
    if encoded.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_source_png_rgba(encoded);
    }
    nux_image_codec::decode_image_rgba(encoded)
}

/// Outcome of claiming a pre-decoded image on the replay thread.
pub(crate) enum TakePredecoded {
    /// Image decoded cleanly into tightly-packed premultiplied RGBA8.
    Decoded(DecodedImageRgba),
    /// Decoding ran and rejected the payload; caller should store `None`
    /// without re-decoding the same corrupt bytes.
    DecodeFailed,
    /// Pre-decode was never queued, already consumed by an earlier replay of
    /// the same frame, or cancelled; caller should decode from the stream blob.
    Unavailable,
}

#[cfg(not(target_arch = "wasm32"))]
fn estimated_decoded_bytes(width: u32, height: u32, encoded: &[u8]) -> Option<usize> {
    let (w, h) = if width > 0 && height > 0 {
        (width, height)
    } else if let Some(dims) = nux_image_codec::peek_encoded_image_dimensions(encoded) {
        (dims.width, dims.height)
    } else {
        super::deferred_cmd::sniff_image_size(encoded)?
    };
    usize::try_from(w)
        .ok()?
        .checked_mul(usize::try_from(h).ok()?)?
        .checked_mul(4)
}

#[cfg(not(target_arch = "wasm32"))]
enum JobState {
    Pending(Vec<u8>),
    Running,
    Ready(Option<DecodedImageRgba>),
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
    fn new(encoded: Vec<u8>) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(JobState::Pending(encoded)),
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
            JobState::Pending(_) | JobState::Running | JobState::Ready(_)
        )
    }

    fn run(&self) {
        let encoded = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if self.cancelled.load(Ordering::Acquire) {
                if matches!(*guard, JobState::Pending(_)) {
                    *guard = JobState::Cancelled;
                }
                drop(guard);
                self.ready.notify_all();
                return;
            }
            match std::mem::replace(&mut *guard, JobState::Running) {
                JobState::Pending(bytes) => bytes,
                other => {
                    *guard = other;
                    return;
                }
            }
        };

        let mut running_guard = RunningResetGuard::new(self);
        let decoded = decode_deferred_image_rgba(&encoded);
        drop(encoded);

        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        if self.cancelled.load(Ordering::Acquire) {
            *guard = JobState::Cancelled;
            drop(decoded);
        } else {
            *guard = JobState::Ready(decoded);
        }
        running_guard.defuse();
        drop(guard);
        self.ready.notify_all();
    }

    fn take_or_decode_inline(&self) -> TakePredecoded {
        let pending_encoded = {
            let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            loop {
                match std::mem::replace(&mut *guard, JobState::Consumed) {
                    JobState::Ready(Some(bitmap)) => return TakePredecoded::Decoded(bitmap),
                    JobState::Ready(None) => return TakePredecoded::DecodeFailed,
                    JobState::Pending(bytes) => {
                        if self.cancelled.load(Ordering::Acquire) {
                            *guard = JobState::Cancelled;
                            drop(bytes);
                            return TakePredecoded::Unavailable;
                        }
                        *guard = JobState::Running;
                        break Some(bytes);
                    }
                    JobState::Running => {
                        *guard = JobState::Running;
                        guard = self
                            .ready
                            .wait(guard)
                            .unwrap_or_else(PoisonError::into_inner);
                    }
                    JobState::Cancelled => {
                        *guard = JobState::Cancelled;
                        return TakePredecoded::Unavailable;
                    }
                    JobState::Consumed => {
                        *guard = JobState::Consumed;
                        return TakePredecoded::Unavailable;
                    }
                }
            }
        };

        let Some(encoded) = pending_encoded else {
            return TakePredecoded::Unavailable;
        };
        let mut running_guard = RunningResetGuard::new(self);
        let decoded = decode_deferred_image_rgba(&encoded);
        drop(encoded);

        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        *guard = JobState::Consumed;
        running_guard.defuse();
        drop(guard);
        self.ready.notify_all();

        match decoded {
            Some(bitmap) => TakePredecoded::Decoded(bitmap),
            None => TakePredecoded::DecodeFailed,
        }
    }

    fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        let mut guard = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match *guard {
            JobState::Pending(_) | JobState::Ready(_) => {
                *guard = JobState::Cancelled;
            }
            JobState::Running | JobState::Cancelled | JobState::Consumed => {}
        }
        drop(guard);
        self.ready.notify_all();
    }
}

#[cfg(not(target_arch = "wasm32"))]
struct ImageDecodePool {
    queue: Mutex<VecDeque<Arc<DecodeJob>>>,
    wake: Condvar,
    worker_count: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl ImageDecodePool {
    fn global() -> &'static Self {
        static POOL: OnceLock<ImageDecodePool> = OnceLock::new();
        POOL.get_or_init(Self::new)
    }

    fn new() -> Self {
        let parallelism = thread::available_parallelism()
            .map(std::num::NonZeroUsize::get)
            .unwrap_or(MAX_DECODE_WORKERS);
        let worker_count = parallelism.clamp(1, MAX_DECODE_WORKERS);
        Self {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            worker_count,
        }
    }

    fn ensure_workers_started(&'static self) {
        static STARTED: OnceLock<()> = OnceLock::new();
        STARTED.get_or_init(|| {
            if self.worker_count <= 1 {
                return;
            }
            for worker_idx in 0..self.worker_count {
                let name = format!("nux-img-decode-{worker_idx}");
                let _ = thread::Builder::new().name(name).spawn(move || {
                    self.worker_loop();
                });
            }
        });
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

    fn submit(&'static self, job: Arc<DecodeJob>) {
        if self.worker_count <= 1 {
            return;
        }
        self.ensure_workers_started();
        let mut queue = self.queue.lock().unwrap_or_else(PoisonError::into_inner);
        queue.push_back(job);
        drop(queue);
        self.wake.notify_one();
    }
}

/// Per-frame speculative pre-decode batch owned via `Arc` by `DeferredFactory`
/// and shared into `DeferredFrame` on snapshot. When the last `Arc` drops
/// (after replay, frame discard, or factory teardown), all unconsumed jobs are
/// cancelled and their encoded/decoded buffers are released synchronously.
#[cfg(not(target_arch = "wasm32"))]
struct QueuedPredecode {
    job: Arc<DecodeJob>,
    decoded_bytes: usize,
    encoded_bytes: usize,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
struct PredecodeBatchState {
    jobs: HashMap<(u32, u32), QueuedPredecode>,
    decoded_bytes: usize,
    encoded_bytes: usize,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct PredecodeBatch {
    state: Mutex<PredecodeBatchState>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PredecodeBatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Attempt to enqueue speculative background CPU decoding for an image
    /// recorded in the current frame. Returns `true` if queued, or `false` if
    /// skipped (KTX2, unknown size, single-core host, or memory budget reached).
    pub(crate) fn enqueue(
        &self,
        id: u32,
        generation: u32,
        width: u32,
        height: u32,
        encoded: &[u8],
    ) -> bool {
        if encoded.is_empty() || is_ktx2_bytes(encoded) {
            return false;
        }
        let pool = ImageDecodePool::global();
        if pool.worker_count <= 1 {
            return false;
        }
        let Some(expected_decoded) = estimated_decoded_bytes(width, height, encoded) else {
            return false;
        };
        let encoded_len = encoded.len();
        let job = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(next_decoded) = state.decoded_bytes.checked_add(expected_decoded) else {
                return false;
            };
            let Some(next_encoded) = state.encoded_bytes.checked_add(encoded_len) else {
                return false;
            };
            if next_decoded > MAX_IN_FLIGHT_DECODED_BYTES
                || next_encoded > MAX_IN_FLIGHT_ENCODED_BYTES
            {
                return false;
            }
            let job = DecodeJob::new(encoded.to_vec());
            state.decoded_bytes = next_decoded;
            state.encoded_bytes = next_encoded;
            if let Some(prev) = state.jobs.insert(
                (id, generation),
                QueuedPredecode {
                    job: Arc::clone(&job),
                    decoded_bytes: expected_decoded,
                    encoded_bytes: encoded_len,
                },
            ) {
                state.decoded_bytes = state.decoded_bytes.saturating_sub(prev.decoded_bytes);
                state.encoded_bytes = state.encoded_bytes.saturating_sub(prev.encoded_bytes);
                prev.job.cancel();
            }
            job
        };
        pool.submit(job);
        true
    }

    pub(crate) fn has_active(&self, id: u32, generation: u32) -> bool {
        let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        state
            .jobs
            .get(&(id, generation))
            .is_some_and(|entry| entry.job.is_active())
    }

    pub(crate) fn take(&self, id: u32, generation: u32) -> TakePredecoded {
        let entry = {
            let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(entry) = state.jobs.remove(&(id, generation)) {
                state.decoded_bytes = state.decoded_bytes.saturating_sub(entry.decoded_bytes);
                state.encoded_bytes = state.encoded_bytes.saturating_sub(entry.encoded_bytes);
                Some(entry)
            } else {
                None
            }
        };
        match entry {
            Some(entry) => entry.job.take_or_decode_inline(),
            None => TakePredecoded::Unavailable,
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
    pub(crate) fn decoded_bytes_reserved(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .decoded_bytes
    }

    #[cfg(test)]
    pub(crate) fn wait_all_finished_for_test(&self) {
        let jobs: Vec<Arc<DecodeJob>> = {
            let state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            state.jobs.values().map(|e| Arc::clone(&e.job)).collect()
        };
        for job in jobs {
            let mut guard = job.state.lock().unwrap_or_else(PoisonError::into_inner);
            while matches!(*guard, JobState::Pending(_) | JobState::Running) {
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
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        for (_, entry) in state.jobs.drain() {
            entry.job.cancel();
        }
        state.decoded_bytes = 0;
        state.encoded_bytes = 0;
    }
}

/// Zero-overhead no-op placeholder on `wasm32` where `std::thread` is unavailable.
#[cfg(target_arch = "wasm32")]
#[derive(Default)]
pub struct PredecodeBatch;

#[cfg(target_arch = "wasm32")]
impl PredecodeBatch {
    pub fn new() -> Self {
        Self
    }

    pub(crate) fn enqueue(
        &self,
        _id: u32,
        _generation: u32,
        _width: u32,
        _height: u32,
        _encoded: &[u8],
    ) -> bool {
        false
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
/// during the replay pre-scan.
pub(crate) struct BatchDecodeDescriptor<'a> {
    pub ordinal: usize,
    pub width: u32,
    pub height: u32,
    pub encoded: &'a [u8],
}

#[cfg(not(target_arch = "wasm32"))]
struct ActiveBatchJob {
    ordinal: usize,
    decoded_bytes: usize,
    encoded_bytes: usize,
    job: Arc<DecodeJob>,
}

/// Rolling-window parallel batch pre-decoder for `replay_render_commands`.
/// Keeps up to `BATCH_PREDECODE_WINDOW` jobs (bounded by both decoded and
/// encoded byte ceilings) in flight on `ImageDecodePool::global()`, sliding
/// forward as the replay thread uploads and frees each completed image.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) struct BatchImagePredecoder<'a> {
    descriptors: Vec<BatchDecodeDescriptor<'a>>,
    next_to_submit: usize,
    active: VecDeque<ActiveBatchJob>,
    in_flight_decoded: usize,
    in_flight_encoded: usize,
}

#[cfg(not(target_arch = "wasm32"))]
impl<'a> BatchImagePredecoder<'a> {
    pub(crate) fn start(descriptors: Vec<BatchDecodeDescriptor<'a>>) -> Option<Self> {
        if descriptors.len() < 2 || ImageDecodePool::global().worker_count <= 1 {
            return None;
        }
        let mut batch = Self {
            descriptors,
            next_to_submit: 0,
            active: VecDeque::with_capacity(BATCH_PREDECODE_WINDOW),
            in_flight_decoded: 0,
            in_flight_encoded: 0,
        };
        batch.refill_window();
        Some(batch)
    }

    fn refill_window(&mut self) {
        let pool = ImageDecodePool::global();
        while self.active.len() < BATCH_PREDECODE_WINDOW
            && self.next_to_submit < self.descriptors.len()
        {
            let Some(desc) = self.descriptors.get(self.next_to_submit) else {
                break;
            };
            let Some(decoded_bytes) = estimated_decoded_bytes(desc.width, desc.height, desc.encoded)
            else {
                // Unrecognized/invalid header: skip pool copy and let replay
                // fail cleanly inline without blocking later valid images.
                self.next_to_submit = self.next_to_submit.saturating_add(1);
                continue;
            };
            let encoded_bytes = desc.encoded.len();
            if decoded_bytes > MAX_IN_FLIGHT_DECODED_BYTES
                || encoded_bytes > MAX_IN_FLIGHT_ENCODED_BYTES
            {
                // Single oversized payload: avoid copying and decode inline
                // when the replay cursor reaches it.
                self.next_to_submit = self.next_to_submit.saturating_add(1);
                continue;
            }
            let next_decoded = self.in_flight_decoded.saturating_add(decoded_bytes);
            let next_encoded = self.in_flight_encoded.saturating_add(encoded_bytes);
            if !self.active.is_empty()
                && (next_decoded > MAX_IN_FLIGHT_DECODED_BYTES
                    || next_encoded > MAX_IN_FLIGHT_ENCODED_BYTES)
            {
                break;
            }
            let job = DecodeJob::new(desc.encoded.to_vec());
            pool.submit(Arc::clone(&job));
            self.in_flight_decoded = next_decoded;
            self.in_flight_encoded = next_encoded;
            self.active.push_back(ActiveBatchJob {
                ordinal: desc.ordinal,
                decoded_bytes,
                encoded_bytes,
                job,
            });
            self.next_to_submit = self.next_to_submit.saturating_add(1);
        }
    }

    pub(crate) fn take(&mut self, ordinal: usize) -> TakePredecoded {
        while let Some(front) = self.active.front() {
            if front.ordinal < ordinal {
                if let Some(stale) = self.active.pop_front() {
                    self.in_flight_decoded =
                        self.in_flight_decoded.saturating_sub(stale.decoded_bytes);
                    self.in_flight_encoded =
                        self.in_flight_encoded.saturating_sub(stale.encoded_bytes);
                    stale.job.cancel();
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
        let outcome = if self
            .active
            .front()
            .is_some_and(|entry| entry.ordinal == ordinal)
        {
            if let Some(entry) = self.active.pop_front() {
                let outcome = entry.job.take_or_decode_inline();
                self.in_flight_decoded = self.in_flight_decoded.saturating_sub(entry.decoded_bytes);
                self.in_flight_encoded = self.in_flight_encoded.saturating_sub(entry.encoded_bytes);
                outcome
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
        };
        self.refill_window();
        outcome
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for BatchImagePredecoder<'_> {
    fn drop(&mut self) {
        while let Some(entry) = self.active.pop_front() {
            entry.job.cancel();
        }
        self.in_flight_decoded = 0;
        self.in_flight_encoded = 0;
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) struct BatchImagePredecoder<'a>(std::marker::PhantomData<&'a [u8]>);

#[cfg(target_arch = "wasm32")]
impl<'a> BatchImagePredecoder<'a> {
    pub(crate) fn start(_descriptors: Vec<BatchDecodeDescriptor<'a>>) -> Option<Self> {
        None
    }

    pub(crate) fn take(&mut self, _ordinal: usize) -> TakePredecoded {
        TakePredecoded::Unavailable
    }
}
