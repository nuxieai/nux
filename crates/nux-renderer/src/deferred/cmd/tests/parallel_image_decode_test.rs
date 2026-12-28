//! Regression and parity tests for bounded parallel CPU image decoding in
//! `DeferredFactory` (speculative pre-decode) and `DeferredReplayer`
//! (rolling-window batch decode).

use super::super::{
    command_stream::CommandByteStream,
    deferred_cmd::replay_render_commands,
    deferred_replayer::{DeferredFrameSink, DeferredReplayer, snapshot_frame, take_frame},
    deferred_session::DeferredSession,
    image_decode_pool::{
        IsolatedTestPoolGuard, decode_deferred_image_rgba, enter_isolated_test_pool,
        pool_in_flight_bytes_for_test,
    },
    render_commands::{DecodeImagePod, RenderCmd},
    render_replay::{ReplayFilter, ReplayHooks, RendererOwner, ResourceTable},
};
use nux_render_api::*;
use std::{
    any::Any,
    cell::RefCell,
    rc::Rc,
    sync::{Mutex, PoisonError},
    thread::{self, ThreadId},
    time::Instant,
};

static TEST_POOL_GUARD: Mutex<()> = Mutex::new(());

fn lock_isolated_test_pool() -> (std::sync::MutexGuard<'static, ()>, IsolatedTestPoolGuard) {
    let lock = TEST_POOL_GUARD
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    let scope = enter_isolated_test_pool();
    (lock, scope)
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(rgba).expect("png data");
    drop(writer);
    out
}

fn make_gradient_png(width: u32, height: u32, seed: u8) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for y in 0..height {
        for x in 0..width {
            let r = ((x.wrapping_mul(3) + u32::from(seed) * 17) & 0xff) as u8;
            let g = ((y.wrapping_mul(5) + u32::from(seed) * 31) & 0xff) as u8;
            let b = (((x ^ y) + u32::from(seed) * 53) & 0xff) as u8;
            let a = if (x + y + u32::from(seed)) % 7 == 0 {
                128
            } else {
                255
            };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }
    encode_rgba_png(width, height, &rgba)
}

fn make_solid_png(width: u32, height: u32, color: [u8; 4]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
    for _ in 0..(width as usize * height as usize) {
        rgba.extend_from_slice(&color);
    }
    encode_rgba_png(width, height, &rgba)
}

/// Build a PNG with a valid signature, IHDR, and IEND framing (so header
/// preflight accepts it) whose IDAT zlib stream is truncated/corrupt (so full
/// decode rejects it).
fn make_valid_header_corrupt_idat_png(width: u32, height: u32) -> Vec<u8> {
    let mut valid = make_gradient_png(width, height, 9);
    // Corrupt bytes inside the first IDAT chunk payload while keeping IHDR and
    // IEND intact.
    let mut offset = 8usize;
    while offset + 12 <= valid.len() {
        let len = u32::from_be_bytes(valid[offset..offset + 4].try_into().unwrap()) as usize;
        let chunk_type = &valid[offset + 4..offset + 8];
        if chunk_type == b"IDAT" && len >= 4 {
            let payload = offset + 8;
            valid[payload] ^= 0xff;
            valid[payload + 1] ^= 0xff;
            valid[payload + 2] ^= 0xff;
            break;
        }
        offset += 12 + len;
    }
    valid
}

#[derive(Clone)]
struct CapturedImage {
    id: usize,
    width: u32,
    height: u32,
    size_state: RenderImageSizeState,
}

impl RenderImage for CapturedImage {
    fn image_size_state(&self) -> &RenderImageSizeState {
        &self.size_state
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn width(&self) -> u32 {
        self.size_state.visible_width(self.width)
    }
    fn height(&self) -> u32 {
        self.size_state.visible_height(self.height)
    }
    fn retain_image(&self) -> Rc<dyn RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        self.id
    }
}

#[derive(Debug, PartialEq, Eq)]
struct UploadedRecord {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
    upload_thread: ThreadId,
}

struct CapturingUploadFactory {
    inner: NullFactory,
    allow_predecoded_upload: bool,
    next_id: usize,
    decode_calls: usize,
    upload_calls: usize,
    records: Vec<UploadedRecord>,
}

impl CapturingUploadFactory {
    fn new(allow_predecoded_upload: bool) -> Self {
        Self {
            inner: NullFactory::new(),
            allow_predecoded_upload,
            next_id: 1,
            decode_calls: 0,
            upload_calls: 0,
            records: Vec::new(),
        }
    }
}

impl Factory for CapturingUploadFactory {
    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        self.inner
            .make_render_buffer(buffer_type, flags, size_in_bytes)
    }
    fn make_linear_gradient(
        &mut self,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.inner
            .make_linear_gradient(sx, sy, ex, ey, colors, stops)
    }
    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        radius: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.inner
            .make_radial_gradient(cx, cy, radius, colors, stops)
    }
    fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        self.inner.make_render_path(path, fill_rule)
    }
    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        self.inner.make_empty_render_path()
    }
    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        self.inner.make_render_paint()
    }
    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.decode_calls += 1;
        let decoded = decode_deferred_image_rgba(data).ok_or(ImageDecodeError)?;
        let id = self.next_id;
        self.next_id += 1;
        self.records.push(UploadedRecord {
            width: decoded.width,
            height: decoded.height,
            pixels: decoded.pixels,
            upload_thread: thread::current().id(),
        });
        Ok(Box::new(CapturedImage {
            id,
            width: decoded.width,
            height: decoded.height,
            size_state: RenderImageSizeState::default(),
        }))
    }
    fn supports_decoded_rgba8_upload(&self) -> bool {
        self.allow_predecoded_upload
    }
    fn upload_decoded_rgba8_image(
        &mut self,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.upload_calls += 1;
        let id = self.next_id;
        self.next_id += 1;
        self.records.push(UploadedRecord {
            width,
            height,
            pixels: pixels.to_vec(),
            upload_thread: thread::current().id(),
        });
        Ok(Box::new(CapturedImage {
            id,
            width,
            height,
            size_state: RenderImageSizeState::default(),
        }))
    }
}

struct CapturingSink {
    factory: PersistentFactory<CapturingUploadFactory>,
}

impl CapturingSink {
    fn new(allow_predecoded_upload: bool) -> Self {
        Self {
            factory: PersistentFactory::new(CapturingUploadFactory::new(allow_predecoded_upload)),
        }
    }
}

impl DeferredFrameSink for CapturingSink {
    fn factory(&mut self) -> PersistentFactoryContext {
        self.factory.persistent_context().unwrap()
    }
    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        None
    }
    fn ore_context(&mut self) -> Option<OreContextHandle> {
        None
    }
    fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
        Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
    }
}

struct NullRenderer;
impl Renderer for NullRenderer {
    fn save(&mut self) {}
    fn restore(&mut self) {}
    fn transform(&mut self, _transform: Mat2D) {}
    fn draw_path(&mut self, _path: &dyn RenderPath, _paint: &dyn RenderPaint) {}
    fn clip_path(&mut self, _path: &dyn RenderPath) {}
    fn draw_image(
        &mut self,
        _image: Option<&dyn RenderImage>,
        _sampler: ImageSampler,
        _blend_mode: BlendMode,
        _opacity: f32,
    ) {
    }
    fn draw_image_mesh(
        &mut self,
        _image: Option<&dyn RenderImage>,
        _sampler: ImageSampler,
        _vertices: Option<&dyn RenderBuffer>,
        _uv_coords: Option<&dyn RenderBuffer>,
        _indices: Option<&dyn RenderBuffer>,
        _vertex_count: u32,
        _index_count: u32,
        _blend_mode: BlendMode,
        _opacity: f32,
    ) {
    }
    fn modulate_opacity(&mut self, _opacity: f32) {}
}

#[test]
fn multi_image_batch_decode_matches_serial_pixels_and_deterministic_order() {
    let _guard = lock_isolated_test_pool();
    let pngs: Vec<Vec<u8>> = (0..8u8)
        .map(|i| make_gradient_png(64 + u32::from(i) * 8, 48 + u32::from(i) * 4, i + 1))
        .collect();

    let mut session = DeferredSession::with_caps(Default::default());
    let _handles: Vec<_> = pngs
        .iter()
        .map(|bytes| session.decode_image(bytes).expect("record PNG"))
        .collect();
    let frame = take_frame(&mut session);
    assert!(frame.predecoded_images.is_none());

    // Serial baseline (`supports_decoded_rgba8_upload() == false`).
    let mut serial_sink = CapturingSink::new(false);
    let mut serial_replayer = DeferredReplayer::default();
    serial_replayer.replay_frame(&frame, &mut serial_sink);

    // Parallel batch replay (`supports_decoded_rgba8_upload() == true`, Lever 1).
    let mut parallel_sink = CapturingSink::new(true);
    let mut parallel_replayer = DeferredReplayer::default();
    parallel_replayer.replay_frame(&frame, &mut parallel_sink);

    let serial_factory = serial_sink.factory.borrow();
    let parallel_factory = parallel_sink.factory.borrow();
    assert_eq!(serial_factory.decode_calls, 8);
    assert_eq!(serial_factory.upload_calls, 0);
    if thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1 {
        // Image #0 decodes inline on the replay thread while images #1..#7
        // decode concurrently on worker threads and upload via
        // `upload_decoded_rgba8_image`.
        assert_eq!(parallel_factory.decode_calls, 1);
        assert_eq!(parallel_factory.upload_calls, 7);
    }
    assert_eq!(serial_factory.records, parallel_factory.records);
    let replay_thread = thread::current().id();
    assert!(
        parallel_factory
            .records
            .iter()
            .all(|record| record.upload_thread == replay_thread),
        "all GPU uploads must happen deterministically on the replay thread"
    );
    assert_eq!(parallel_replayer.gpu_census().images, 8);
}

#[test]
fn speculative_predecode_at_registration_matches_serial_and_drains_on_replay() {
    let _guard = lock_isolated_test_pool();
    let pngs: Vec<Vec<u8>> = (0..8u8)
        .map(|i| make_gradient_png(48 + u32::from(i) * 4, 32 + u32::from(i) * 4, i + 20))
        .collect();

    let mut serial_sink = CapturingSink::new(false);
    let mut parallel_sink = CapturingSink::new(true);

    let mut session = DeferredSession::with_caps(Default::default());
    session.bind_render_context(parallel_sink.factory.persistent_context());
    let handles: Vec<_> = pngs
        .iter()
        .map(|bytes| session.decode_image(bytes).expect("record PNG"))
        .collect();

    let multi_core = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1;
    if multi_core {
        assert_eq!(session.pending_predecode_len(), 8);
        if let Some(snapshot) = session.snapshot_predecoded_images() {
            snapshot.wait_all_finished_for_test();
        }
    }

    let frame = take_frame(&mut session);
    assert_eq!(
        session.pending_predecode_len(),
        0,
        "take_frame reset must release factory ownership of the frame's predecode batch"
    );

    let mut parallel_replayer = DeferredReplayer::default();
    parallel_replayer.replay_frame(&frame, &mut parallel_sink);

    if multi_core {
        let batch = frame
            .predecoded_images
            .as_ref()
            .expect("frame carries speculative predecode batch");
        assert!(
            batch.is_empty(),
            "replay must consume every pre-decoded image so zero pixel buffers stay pinned"
        );
        assert_eq!(parallel_sink.factory.borrow().upload_calls, 8);
        assert_eq!(parallel_sink.factory.borrow().decode_calls, 0);
    }

    // Replaying the same `DeferredFrame` a second time after its speculative
    // batch was consumed must fall back cleanly to `frame.blobs` and produce
    // identical decoded pixels.
    let mut second_parallel_sink = CapturingSink::new(true);
    let mut second_parallel_replayer = DeferredReplayer::default();
    second_parallel_replayer.replay_frame(&frame, &mut second_parallel_sink);

    let mut serial_replayer = DeferredReplayer::default();
    serial_replayer.replay_frame(&frame, &mut serial_sink);

    assert_eq!(
        serial_sink.factory.borrow().records,
        parallel_sink.factory.borrow().records
    );
    assert_eq!(
        serial_sink.factory.borrow().records,
        second_parallel_sink.factory.borrow().records
    );

    drop(handles);
    let pending = session.take_pending_destroys();
    parallel_replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(parallel_replayer.gpu_census().images, 0);
    assert_eq!(parallel_replayer.gpu_census().live_objects(), 0);
}

#[test]
fn corrupt_and_truncated_images_mixed_with_valid_fail_cleanly_with_zero_leaks() {
    let _guard = lock_isolated_test_pool();
    let mut sink = CapturingSink::new(true);
    let mut session = DeferredSession::with_caps(Default::default());
    session.bind_render_context(sink.factory.persistent_context());

    // 1. Corrupt header rejected at record time: zero stream bytes, zero cache, zero predecode.
    let garbage = vec![0xDEu8; 32 * 1024];
    #[cfg(feature = "rive-decoders")]
    {
        assert!(session.decode_image(&garbage).is_err());
        assert_eq!(session.stream_bytes(), 0);
        assert_eq!(session.live_image_cache_len(), 0);
        assert_eq!(session.pending_predecode_len(), 0);
    }
    let _ = garbage;

    // 2. Valid header + corrupt IDAT payload mixed between valid PNGs.
    let valid_a = make_gradient_png(64, 64, 1);
    let corrupt_mid = make_valid_header_corrupt_idat_png(64, 64);
    let valid_b = make_gradient_png(64, 64, 2);
    let corrupt_end = make_valid_header_corrupt_idat_png(48, 48);

    // Ensure our test fixture really fails canonical decoding while passing header preflight.
    assert!(nux_image_codec::preflight_encoded_image(&corrupt_mid).is_some());
    assert!(decode_deferred_image_rgba(&corrupt_mid).is_none());

    let h_a = session.decode_image(&valid_a).expect("record valid A");
    let h_bad1 = session
        .decode_image(&corrupt_mid)
        .expect("record corrupt IDAT 1");
    let h_b = session.decode_image(&valid_b).expect("record valid B");
    let h_bad2 = session
        .decode_image(&corrupt_end)
        .expect("record corrupt IDAT 2");

    let frame = take_frame(&mut session);
    let mut replayer = DeferredReplayer::default();
    replayer.replay_frame(&frame, &mut sink);

    // Compare against serial replay of the exact same mixed frame.
    let mut serial_sink = CapturingSink::new(false);
    let mut serial_replayer = DeferredReplayer::default();
    serial_replayer.replay_frame(&frame, &mut serial_sink);

    assert_eq!(replayer.gpu_census().images, 2);
    assert_eq!(serial_replayer.gpu_census().images, 2);
    assert_eq!(
        sink.factory.borrow().records,
        serial_sink.factory.borrow().records
    );
    if thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1 {
        assert_eq!(
            sink.factory.borrow().decode_calls,
            0,
            "failed pre-decodes must not trigger redundant fallback decode_image calls"
        );
        assert_eq!(sink.factory.borrow().upload_calls, 2);
    }

    drop(h_a);
    drop(h_bad1);
    drop(h_b);
    drop(h_bad2);
    let pending = session.take_pending_destroys();
    assert_eq!(session.live_image_cache_len(), 0);
    assert_eq!(session.pending_predecode_len(), 0);
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    assert_eq!(replayer.gpu_census().live_objects(), 0);
}

#[test]
fn teardown_discard_and_drop_cancel_pending_predecodes_cleanly() {
    let _guard = lock_isolated_test_pool();
    let pngs: Vec<Vec<u8>> = (0..6u8)
        .map(|i| make_gradient_png(512, 512, i + 40))
        .collect();
    let sink = CapturingSink::new(true);
    let mut session = DeferredSession::with_caps(Default::default());
    session.bind_render_context(sink.factory.persistent_context());

    let handles: Vec<_> = pngs
        .iter()
        .map(|bytes| session.decode_image(bytes).expect("record PNG"))
        .collect();
    let weak_batches = session
        .snapshot_predecoded_images()
        .map(|snapshot| snapshot.weak_batches_for_test())
        .unwrap_or_default();
    drop(handles);

    // Abandon the unreplayed recording via PR A's discard path while workers
    // may actively be decoding. Teardown must cancel queued work and wait for
    // any running job to drop its buffers and budget leases synchronously.
    let pending = session.discard_unreplayed_and_take_pending_destroys();
    assert!(pending.empty() || !pending.commands.is_empty());
    assert_eq!(session.stream_bytes(), 0);
    assert_eq!(session.live_image_cache_len(), 0);
    assert_eq!(session.pending_predecode_len(), 0);
    for weak in weak_batches {
        assert!(
            weak.upgrade().is_none(),
            "PredecodeBatch must be dropped immediately on discard so all jobs cancel"
        );
    }
    assert_eq!(
        pool_in_flight_bytes_for_test(),
        (0, 0),
        "teardown discard must synchronously drain running jobs and release all pool budget"
    );

    // Also verify unbinding the render context cancels and drains pending predecodes.
    let h2 = session.decode_image(&pngs[0]).expect("record PNG");
    let weak_batches2 = session
        .snapshot_predecoded_images()
        .map(|snapshot| snapshot.weak_batches_for_test())
        .unwrap_or_default();
    session.bind_render_context(None);
    assert_eq!(session.pending_predecode_len(), 0);
    for weak in weak_batches2 {
        assert!(weak.upgrade().is_none());
    }
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
    drop(h2);

    // Also verify dropping an un-replayed `DeferredFrame` cancels and drains its PredecodeBatch.
    session.bind_render_context(sink.factory.persistent_context());
    let h3 = session.decode_image(&pngs[1]).expect("record PNG");
    let frame = snapshot_frame(&mut session);
    session.reset_frame();
    let weak_batches3 = frame
        .predecoded_images
        .as_ref()
        .map(|snapshot| snapshot.weak_batches_for_test())
        .unwrap_or_default();
    drop(frame);
    for weak in weak_batches3 {
        assert!(
            weak.upgrade().is_none(),
            "dropping an un-replayed DeferredFrame must release PredecodeBatch"
        );
    }
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
    drop(h3);
    let _ = session.discard_unreplayed_and_take_pending_destroys();
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
}

#[test]
fn snapshot_frame_isolates_predecode_jobs_from_subsequent_recording() {
    let _guard = lock_isolated_test_pool();
    let png_a = make_gradient_png(256, 256, 11);
    let png_b = make_gradient_png(512, 512, 22);
    let mut sink = CapturingSink::new(true);
    let mut session = DeferredSession::with_caps(Default::default());
    session.bind_render_context(sink.factory.persistent_context());

    let handle_a = session.decode_image(&png_a).expect("record A");
    let frame_a = snapshot_frame(&mut session);

    // Record B on the same un-reset session, then discard the session recording.
    let handle_b = session.decode_image(&png_b).expect("record B");
    drop(handle_a);
    drop(handle_b);
    let _ = session.discard_unreplayed_and_take_pending_destroys();

    // Only A (256*256*4 = 256 KiB) may remain reserved for `frame_a`; B's
    // batch (512*512*4 = 1 MiB) must have been isolated and synchronously
    // cancelled on discard.
    let multi_core = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1;
    if multi_core {
        assert_eq!(
            frame_a
                .predecoded_images
                .as_ref()
                .map_or(0, |snap| snap.len()),
            1,
            "earlier snapshot must contain only A's decode job, not later B"
        );
        assert_eq!(pool_in_flight_bytes_for_test().0, 256 * 256 * 4);
    }

    // Replaying `frame_a` consumes A and leaves 0 bytes reserved even while
    // `frame_a` itself is still live.
    let mut replayer = DeferredReplayer::default();
    replayer.replay_frame(&frame_a, &mut sink);
    assert_eq!(replayer.gpu_census().images, 1);
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
    drop(frame_a);
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
}

#[test]
fn mixed_size_4_64_16_mib_enforces_64_mib_ceiling_on_every_inline_fallback() {
    let _guard = lock_isolated_test_pool();
    // 4 MiB, 64 MiB, 16 MiB, 64 MiB — exercises both FIFO speculative cutoff
    // AND repeated inline fallbacks with a conflicting speculative job.
    let png_4 = make_solid_png(1024, 1024, [10, 20, 30, 255]);
    let png_64_a = make_solid_png(4096, 4096, [40, 50, 60, 255]);
    let png_16 = make_solid_png(2048, 2048, [70, 80, 90, 255]);
    let png_64_b = make_solid_png(4096, 4096, [100, 110, 120, 255]);

    struct MixedBudgetFactory {
        inner: NullFactory,
        next_id: usize,
        first_pixels: Vec<[u8; 4]>,
    }
    impl Factory for MixedBudgetFactory {
        fn make_render_buffer(
            &mut self,
            buffer_type: RenderBufferType,
            flags: RenderBufferFlags,
            size_in_bytes: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner
                .make_render_buffer(buffer_type, flags, size_in_bytes)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill_rule)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            let (in_flight_decoded, _) = pool_in_flight_bytes_for_test();
            assert!(
                in_flight_decoded <= 64 * 1024 * 1024,
                "in-flight decoded bytes exceeded 64 MiB during inline decode: {in_flight_decoded}"
            );
            let decoded = decode_deferred_image_rgba(data).ok_or(ImageDecodeError)?;
            self.next_id += 1;
            self.first_pixels
                .push(decoded.pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.next_id,
                width: decoded.width,
                height: decoded.height,
                size_state: RenderImageSizeState::default(),
            }))
        }
        fn supports_decoded_rgba8_upload(&self) -> bool {
            true
        }
        fn upload_decoded_rgba8_image(
            &mut self,
            width: u32,
            height: u32,
            pixels: &[u8],
        ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            let (in_flight_decoded, _) = pool_in_flight_bytes_for_test();
            assert!(
                in_flight_decoded <= 64 * 1024 * 1024,
                "in-flight decoded bytes exceeded 64 MiB during upload: {in_flight_decoded}"
            );
            self.next_id += 1;
            self.first_pixels.push(pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.next_id,
                width,
                height,
                size_state: RenderImageSizeState::default(),
            }))
        }
    }
    struct MixedSink {
        factory: PersistentFactory<MixedBudgetFactory>,
    }
    impl DeferredFrameSink for MixedSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory.persistent_context().unwrap()
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            None
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            None
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
        }
    }

    // Case 1: Speculative recording of 4 -> 64 -> 16 -> 64 MiB.
    let mut sink = MixedSink {
        factory: PersistentFactory::new(MixedBudgetFactory {
            inner: NullFactory::new(),
            next_id: 0,
            first_pixels: Vec::new(),
        }),
    };
    let mut session = DeferredSession::with_caps(Default::default());
    session.bind_render_context(sink.factory.persistent_context());
    let _h1 = session.decode_image(&png_4).expect("4 MiB");
    let _h2 = session.decode_image(&png_64_a).expect("64 MiB A");
    let _h3 = session.decode_image(&png_16).expect("16 MiB");
    let _h4 = session.decode_image(&png_64_b).expect("64 MiB B");

    let multi_core = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1;
    if multi_core {
        // FIFO speculative admission admits 4 MiB, stops at 64 MiB, and does
        // not jump ahead to pin 16 MiB behind it.
        assert_eq!(session.pending_predecode_len(), 1);
        assert_eq!(pool_in_flight_bytes_for_test().0, 4 * 1024 * 1024);
    }

    let frame = take_frame(&mut session);
    let mut replayer = DeferredReplayer::default();
    replayer.replay_frame(&frame, &mut sink);
    assert_eq!(replayer.gpu_census().images, 4);
    assert_eq!(
        sink.factory.borrow().first_pixels,
        vec![
            [10, 20, 30, 255],
            [40, 50, 60, 255],
            [70, 80, 90, 255],
            [100, 110, 120, 255],
        ]
    );
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));

    // Case 2: Unbound replay (pure rolling-window batch + inline fallback) of
    // the exact same mixed 4 -> 64 -> 16 -> 64 MiB frame.
    let mut sink2 = MixedSink {
        factory: PersistentFactory::new(MixedBudgetFactory {
            inner: NullFactory::new(),
            next_id: 0,
            first_pixels: Vec::new(),
        }),
    };
    let mut replayer2 = DeferredReplayer::default();
    replayer2.replay_frame(&frame, &mut sink2);
    assert_eq!(replayer2.gpu_census().images, 4);
    assert_eq!(
        sink2.factory.borrow().first_pixels,
        vec![
            [10, 20, 30, 255],
            [40, 50, 60, 255],
            [70, 80, 90, 255],
            [100, 110, 120, 255],
        ]
    );
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
}

#[test]
fn decoded_budget_stays_reserved_through_gpu_upload_for_max_size_images() {
    let _guard = lock_isolated_test_pool();
    // Two 4096x4096 RGBA PNGs (64 MiB decoded each — exact pool ceiling).
    let png_a = make_solid_png(4096, 4096, [12, 34, 56, 255]);
    let png_b = make_solid_png(4096, 4096, [78, 90, 123, 255]);

    struct BudgetObservingFactory {
        inner: NullFactory,
        max_observed_decoded: usize,
        upload_calls: usize,
        decode_calls: usize,
        first_pixels: Vec<[u8; 4]>,
    }
    impl Factory for BudgetObservingFactory {
        fn make_render_buffer(
            &mut self,
            buffer_type: RenderBufferType,
            flags: RenderBufferFlags,
            size_in_bytes: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner
                .make_render_buffer(buffer_type, flags, size_in_bytes)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill_rule)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.decode_calls += 1;
            let (in_flight_decoded, _) = pool_in_flight_bytes_for_test();
            self.max_observed_decoded = self.max_observed_decoded.max(in_flight_decoded);
            assert!(
                in_flight_decoded <= 64 * 1024 * 1024,
                "in-flight decoded bytes exceeded 64 MiB ceiling during inline decode: {in_flight_decoded}"
            );
            let decoded = decode_deferred_image_rgba(data).ok_or(ImageDecodeError)?;
            self.first_pixels
                .push(decoded.pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.decode_calls + self.upload_calls,
                width: decoded.width,
                height: decoded.height,
                size_state: RenderImageSizeState::default(),
            }))
        }
        fn supports_decoded_rgba8_upload(&self) -> bool {
            true
        }
        fn upload_decoded_rgba8_image(
            &mut self,
            width: u32,
            height: u32,
            pixels: &[u8],
        ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.upload_calls += 1;
            let (in_flight_decoded, _) = pool_in_flight_bytes_for_test();
            self.max_observed_decoded = self.max_observed_decoded.max(in_flight_decoded);
            assert_eq!(
                in_flight_decoded,
                64 * 1024 * 1024,
                "64 MiB lease must stay reserved during GPU upload and prevent concurrent second 64 MiB decode"
            );
            self.first_pixels.push(pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.decode_calls + self.upload_calls,
                width,
                height,
                size_state: RenderImageSizeState::default(),
            }))
        }
    }
    struct BudgetSink {
        factory: PersistentFactory<BudgetObservingFactory>,
    }
    impl DeferredFrameSink for BudgetSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory.persistent_context().unwrap()
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            None
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            None
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
        }
    }

    let mut sink = BudgetSink {
        factory: PersistentFactory::new(BudgetObservingFactory {
            inner: NullFactory::new(),
            max_observed_decoded: 0,
            upload_calls: 0,
            decode_calls: 0,
            first_pixels: Vec::new(),
        }),
    };
    let mut session = DeferredSession::with_caps(Default::default());
    session.bind_render_context(sink.factory.persistent_context());
    let _a = session.decode_image(&png_a).expect("record 4096 A");
    let _b = session.decode_image(&png_b).expect("record 4096 B");

    let multi_core = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1;
    if multi_core {
        assert_eq!(
            session.pending_predecode_len(),
            1,
            "second 64 MiB image must wait rather than exceeding the 64 MiB speculative ceiling"
        );
    }

    let frame = take_frame(&mut session);
    let mut replayer = DeferredReplayer::default();
    replayer.replay_frame(&frame, &mut sink);
    assert_eq!(replayer.gpu_census().images, 2);
    assert_eq!(
        sink.factory.borrow().first_pixels,
        vec![[12, 34, 56, 255], [78, 90, 123, 255]]
    );
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
}

#[test]
fn two_live_frames_enforce_global_64_mib_ceiling_by_evicting_unreplayed_frame() {
    let _guard = lock_isolated_test_pool();
    let png_a = make_solid_png(4096, 4096, [11, 22, 33, 255]);
    let png_b = make_solid_png(4096, 4096, [44, 55, 66, 255]);

    struct CrossFrameFactory {
        inner: NullFactory,
        next_id: usize,
        first_pixels: Vec<[u8; 4]>,
    }
    impl Factory for CrossFrameFactory {
        fn make_render_buffer(
            &mut self,
            buffer_type: RenderBufferType,
            flags: RenderBufferFlags,
            size_in_bytes: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner
                .make_render_buffer(buffer_type, flags, size_in_bytes)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill_rule)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            let (in_flight_decoded, _) = pool_in_flight_bytes_for_test();
            assert!(
                in_flight_decoded <= 64 * 1024 * 1024,
                "cross-frame inline decode exceeded 64 MiB global ceiling: {in_flight_decoded}"
            );
            let decoded = decode_deferred_image_rgba(data).ok_or(ImageDecodeError)?;
            self.next_id += 1;
            self.first_pixels
                .push(decoded.pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.next_id,
                width: decoded.width,
                height: decoded.height,
                size_state: RenderImageSizeState::default(),
            }))
        }
        fn supports_decoded_rgba8_upload(&self) -> bool {
            true
        }
        fn upload_decoded_rgba8_image(
            &mut self,
            width: u32,
            height: u32,
            pixels: &[u8],
        ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            let (in_flight_decoded, _) = pool_in_flight_bytes_for_test();
            assert!(
                in_flight_decoded <= 64 * 1024 * 1024,
                "cross-frame upload exceeded 64 MiB global ceiling: {in_flight_decoded}"
            );
            self.next_id += 1;
            self.first_pixels.push(pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.next_id,
                width,
                height,
                size_state: RenderImageSizeState::default(),
            }))
        }
    }
    struct CrossFrameSink {
        factory: PersistentFactory<CrossFrameFactory>,
    }
    impl DeferredFrameSink for CrossFrameSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory.persistent_context().unwrap()
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            None
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            None
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
        }
    }

    let mut sink = CrossFrameSink {
        factory: PersistentFactory::new(CrossFrameFactory {
            inner: NullFactory::new(),
            next_id: 0,
            first_pixels: Vec::new(),
        }),
    };

    // Retain an unreplayed Frame 1 holding a 64 MiB speculative bitmap.
    let mut session1 = DeferredSession::with_caps(Default::default());
    session1.bind_render_context(sink.factory.persistent_context());
    let _h1 = session1.decode_image(&png_a).expect("record frame 1");
    let frame1 = take_frame(&mut session1);

    let multi_core = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1;
    if multi_core {
        assert_eq!(pool_in_flight_bytes_for_test().0, 64 * 1024 * 1024);
    }

    // Record Frame 2 with another 64 MiB image and replay it while Frame 1 is
    // still retained unreplayed: Frame 2 must evict Frame 1's speculative job
    // before decoding inline so global in-flight decoded bytes never exceed
    // 64 MiB.
    let mut session2 = DeferredSession::with_caps(Default::default());
    session2.bind_render_context(sink.factory.persistent_context());
    let _h2 = session2.decode_image(&png_b).expect("record frame 2");
    let frame2 = take_frame(&mut session2);

    let mut replayer2 = DeferredReplayer::default();
    replayer2.replay_frame(&frame2, &mut sink);
    assert_eq!(replayer2.gpu_census().images, 1);
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));

    // Replaying Frame 1 afterward still succeeds cleanly from `frame1.blobs`.
    let mut replayer1 = DeferredReplayer::default();
    replayer1.replay_frame(&frame1, &mut sink);
    assert_eq!(replayer1.gpu_census().images, 1);
    assert_eq!(
        sink.factory.borrow().first_pixels,
        vec![[44, 55, 66, 255], [11, 22, 33, 255]]
    );
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
}

#[test]
fn mismatched_pod_dimensions_reserve_actual_encoded_header_bytes() {
    let _guard = lock_isolated_test_pool();
    let png_a = make_solid_png(4096, 4096, [1, 2, 3, 255]);
    let png_b = make_solid_png(4096, 4096, [4, 5, 6, 255]);

    // Craft a command stream whose DecodeImagePod declares 1x1 for 4096x4096
    // PNG blobs. Budget reservation must read the encoded PNG header (64 MiB),
    // never trusting the lied 1x1 POD dimensions.
    let mut stream = CommandByteStream::default();
    let off_a = stream.append_blob(&png_a);
    stream.write(&(RenderCmd::DecodeImage as u8));
    stream.write(&DecodeImagePod {
        id: 1,
        generation: 1,
        blob_offset: off_a,
        byte_count: png_a.len() as u32,
        width: 1,
        height: 1,
        pad: 0,
    });
    let off_b = stream.append_blob(&png_b);
    stream.write(&(RenderCmd::DecodeImage as u8));
    stream.write(&DecodeImagePod {
        id: 2,
        generation: 1,
        blob_offset: off_b,
        byte_count: png_b.len() as u32,
        width: 1,
        height: 1,
        pad: 0,
    });

    struct HeaderBudgetFactory {
        inner: NullFactory,
        seen_pixels: Vec<[u8; 4]>,
    }
    impl Factory for HeaderBudgetFactory {
        fn make_render_buffer(
            &mut self,
            buffer_type: RenderBufferType,
            flags: RenderBufferFlags,
            size_in_bytes: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner
                .make_render_buffer(buffer_type, flags, size_in_bytes)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill_rule)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            assert_eq!(
                pool_in_flight_bytes_for_test().0,
                64 * 1024 * 1024,
                "inline decode must reserve true 64 MiB header size despite lied 1x1 POD dims"
            );
            let decoded = decode_deferred_image_rgba(data).ok_or(ImageDecodeError)?;
            self.seen_pixels
                .push(decoded.pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.seen_pixels.len(),
                width: decoded.width,
                height: decoded.height,
                size_state: RenderImageSizeState::default(),
            }))
        }
        fn supports_decoded_rgba8_upload(&self) -> bool {
            true
        }
        fn upload_decoded_rgba8_image(
            &mut self,
            width: u32,
            height: u32,
            pixels: &[u8],
        ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            assert_eq!(
                pool_in_flight_bytes_for_test().0,
                64 * 1024 * 1024,
                "uploaded image must reserve true 64 MiB header size despite lied 1x1 POD dims"
            );
            self.seen_pixels.push(pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.seen_pixels.len(),
                width,
                height,
                size_state: RenderImageSizeState::default(),
            }))
        }
    }

    let mut factory = HeaderBudgetFactory {
        inner: NullFactory::new(),
        seen_pixels: Vec::new(),
    };
    let mut table = ResourceTable::default();
    let mut hooks = ReplayHooks {
        filter: ReplayFilter::Resources,
        ..Default::default()
    };
    replay_render_commands(
        &mut factory,
        None,
        stream.command_bytes(),
        stream.blob_bytes(),
        &mut table,
        &mut hooks,
    );
    assert_eq!(factory.seen_pixels, vec![[1, 2, 3, 255], [4, 5, 6, 255]]);
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
}

#[test]
fn oversized_inline_barrier_avoids_speculating_past_oversized_image() {
    let _guard = lock_isolated_test_pool();
    let png_small_a = make_solid_png(1024, 1024, [15, 25, 35, 255]);
    // 2560x2560 uncompressed RGBA PNG: 25 MiB decoded (valid under nux-image-codec's
    // 64 MiB limit) and > 24 MiB encoded (> MAX_IN_FLIGHT_ENCODED_BYTES -> inline-only barrier).
    let png_oversized = {
        let width = 2560u32;
        let height = 2560u32;
        let mut rgba = Vec::with_capacity((width as usize) * (height as usize) * 4);
        for _ in 0..(width as usize * height as usize) {
            rgba.extend_from_slice(&[45, 55, 65, 255]);
        }
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::NoCompression);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(&rgba).expect("png data");
        drop(writer);
        out
    };
    assert!(
        png_oversized.len() > 24 * 1024 * 1024,
        "fixture must exceed 24 MiB encoded pool cap (got {} bytes)",
        png_oversized.len()
    );
    let png_small_b = make_solid_png(1024, 1024, [75, 85, 95, 255]);
    let png_small_c = make_solid_png(1024, 1024, [105, 115, 125, 255]);

    let mut session = DeferredSession::with_caps(Default::default());
    let _h0 = session.decode_image(&png_small_a).expect("small A");
    let _h1 = session.decode_image(&png_oversized).expect("oversized");
    let _h2 = session.decode_image(&png_small_b).expect("small B");
    let _h3 = session.decode_image(&png_small_c).expect("small C");
    let frame = take_frame(&mut session);

    struct BarrierFactory {
        inner: NullFactory,
        decode_calls: usize,
        upload_calls: usize,
        in_flight_at_first_decode: Option<usize>,
        first_pixels: Vec<[u8; 4]>,
    }
    impl Factory for BarrierFactory {
        fn make_render_buffer(
            &mut self,
            buffer_type: RenderBufferType,
            flags: RenderBufferFlags,
            size_in_bytes: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner
                .make_render_buffer(buffer_type, flags, size_in_bytes)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill_rule)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.decode_calls += 1;
            if self.decode_calls == 1 {
                self.in_flight_at_first_decode = Some(pool_in_flight_bytes_for_test().0);
            }
            let decoded = decode_deferred_image_rgba(data).ok_or(ImageDecodeError)?;
            self.first_pixels
                .push(decoded.pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.decode_calls + self.upload_calls,
                width: decoded.width,
                height: decoded.height,
                size_state: RenderImageSizeState::default(),
            }))
        }
        fn supports_decoded_rgba8_upload(&self) -> bool {
            true
        }
        fn upload_decoded_rgba8_image(
            &mut self,
            width: u32,
            height: u32,
            pixels: &[u8],
        ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.upload_calls += 1;
            self.first_pixels.push(pixels[..4].try_into().unwrap());
            Ok(Box::new(CapturedImage {
                id: self.decode_calls + self.upload_calls,
                width,
                height,
                size_state: RenderImageSizeState::default(),
            }))
        }
    }
    struct BarrierSink {
        factory: PersistentFactory<BarrierFactory>,
    }
    impl DeferredFrameSink for BarrierSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory.persistent_context().unwrap()
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            None
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            None
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
        }
    }

    let mut sink = BarrierSink {
        factory: PersistentFactory::new(BarrierFactory {
            inner: NullFactory::new(),
            decode_calls: 0,
            upload_calls: 0,
            in_flight_at_first_decode: None,
            first_pixels: Vec::new(),
        }),
    };
    let mut replayer = DeferredReplayer::default();
    replayer.replay_frame(&frame, &mut sink);

    let fac = sink.factory.borrow();
    assert_eq!(
        fac.in_flight_at_first_decode,
        Some(4 * 1024 * 1024),
        "rolling window must halt at the oversized inline-only barrier instead of speculating later images"
    );
    if thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1 {
        assert_eq!(fac.decode_calls, 2);
        assert_eq!(fac.upload_calls, 2);
    }
    assert_eq!(
        fac.first_pixels,
        vec![
            [15, 25, 35, 255],
            [45, 55, 65, 255],
            [75, 85, 95, 255],
            [105, 115, 125, 255],
        ]
    );
    assert_eq!(replayer.gpu_census().images, 4);
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
}

#[test]
fn speculative_budget_cap_spills_overflow_to_rolling_window_batch_decode() {
    let _guard = lock_isolated_test_pool();
    // 20 × 1024×1024 solid PNGs = 80 MiB decoded RGBA8 (exceeds the 64 MiB
    // speculative cap of 16 images) while compressing to only a few KB each.
    let pngs: Vec<Vec<u8>> = (0..20u8)
        .map(|i| make_solid_png(1024, 1024, [i * 11, 255 - i * 9, i * 7, 255]))
        .collect();

    let mut parallel_sink = CapturingSink::new(true);
    let mut session = DeferredSession::with_caps(Default::default());
    session.bind_render_context(parallel_sink.factory.persistent_context());
    let _handles: Vec<_> = pngs
        .iter()
        .map(|bytes| session.decode_image(bytes).expect("record 1024x1024 PNG"))
        .collect();

    let multi_core = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get) > 1;
    if multi_core {
        assert_eq!(
            session.pending_predecode_len(),
            16,
            "speculative pre-decode must cap at 64 MiB (16 × 4 MiB)"
        );
        assert_eq!(pool_in_flight_bytes_for_test().0, 64 * 1024 * 1024);
    }

    let frame = take_frame(&mut session);
    let mut replayer = DeferredReplayer::default();
    replayer.replay_frame(&frame, &mut parallel_sink);

    assert_eq!(replayer.gpu_census().images, 20);
    assert_eq!(pool_in_flight_bytes_for_test(), (0, 0));
    if multi_core {
        assert_eq!(parallel_sink.factory.borrow().upload_calls, 19);
        assert_eq!(parallel_sink.factory.borrow().decode_calls, 1);
    }
    let records = &parallel_sink.factory.borrow().records;
    assert_eq!(records.len(), 20);
    for (i, record) in records.iter().enumerate() {
        assert_eq!((record.width, record.height), (1024, 1024));
        let expected = [(i as u8) * 11, 255 - (i as u8) * 9, (i as u8) * 7, 255];
        assert_eq!(&record.pixels[..4], &expected);
    }
}

#[cfg(all(feature = "renderer-metal", target_vendor = "apple"))]
#[test]
fn native_metal_parallel_decode_matches_serial_rendered_pixels() {
    let _guard = lock_isolated_test_pool();
    use crate::NativeMetalFactory;

    let pngs = [
        make_gradient_png(128, 128, 3),
        make_gradient_png(128, 128, 7),
        make_gradient_png(128, 128, 11),
        make_gradient_png(128, 128, 19),
    ];

    let positions = [(0.0f32, 0.0f32), (128.0, 0.0), (0.0, 128.0), (128.0, 128.0)];

    // Path A: direct serial NativeMetalFactory::decode_image.
    let serial_pixels = {
        let mut native = NativeMetalFactory::new(256, 256).expect("Metal factory");
        let images: Vec<_> = pngs
            .iter()
            .map(|bytes| native.decode_image(bytes).expect("serial Metal decode"))
            .collect();
        let mut frame = native.begin_frame(0xff10_2030).expect("begin frame");
        for (img, (x, y)) in images.iter().zip(positions) {
            frame.save();
            frame.transform(Mat2D([1.0, 0.0, 0.0, 1.0, x, y]));
            frame.draw_image(
                Some(img.as_ref()),
                ImageSampler::default(),
                BlendMode::SrcOver,
                1.0,
            );
            frame.restore();
        }
        frame.finish().expect("finish serial Metal frame")
    };

    struct HeadlessMetalSink {
        native: PersistentFactory<NativeMetalFactory>,
        screen: Rc<RefCell<Option<crate::NativeMetalFrame>>>,
    }
    struct MetalScreenRenderer(Rc<RefCell<Option<crate::NativeMetalFrame>>>);
    impl Renderer for MetalScreenRenderer {
        fn save(&mut self) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.save();
            }
        }
        fn restore(&mut self) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.restore();
            }
        }
        fn transform(&mut self, t: Mat2D) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.transform(t);
            }
        }
        fn draw_path(&mut self, p: &dyn RenderPath, paint: &dyn RenderPaint) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.draw_path(p, paint);
            }
        }
        fn clip_path(&mut self, p: &dyn RenderPath) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.clip_path(p);
            }
        }
        fn draw_image(
            &mut self,
            image: Option<&dyn RenderImage>,
            sampler: ImageSampler,
            blend_mode: BlendMode,
            opacity: f32,
        ) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.draw_image(image, sampler, blend_mode, opacity);
            }
        }
        fn draw_image_with_additiveness(
            &mut self,
            image: Option<&dyn RenderImage>,
            sampler: ImageSampler,
            blend_mode: BlendMode,
            opacity: f32,
            additiveness: f32,
        ) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.draw_image_with_additiveness(image, sampler, blend_mode, opacity, additiveness);
            }
        }
        fn draw_image_mesh(
            &mut self,
            image: Option<&dyn RenderImage>,
            sampler: ImageSampler,
            vertices: Option<&dyn RenderBuffer>,
            uv_coords: Option<&dyn RenderBuffer>,
            indices: Option<&dyn RenderBuffer>,
            vertex_count: u32,
            index_count: u32,
            blend_mode: BlendMode,
            opacity: f32,
        ) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.draw_image_mesh(
                    image,
                    sampler,
                    vertices,
                    uv_coords,
                    indices,
                    vertex_count,
                    index_count,
                    blend_mode,
                    opacity,
                );
            }
        }
        fn modulate_opacity(&mut self, opacity: f32) {
            if let Some(f) = self.0.borrow_mut().as_mut() {
                f.modulate_opacity(opacity);
            }
        }
    }
    impl DeferredFrameSink for HeadlessMetalSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.native.persistent_context().unwrap()
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.native.persistent_context()
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            let frame = self
                .native
                .borrow_mut()
                .begin_frame(0xff10_2030)
                .expect("begin Metal screen frame");
            *self.screen.borrow_mut() = Some(frame);
            Some(Rc::new(RefCell::new(Box::new(MetalScreenRenderer(
                Rc::clone(&self.screen),
            )))))
        }
    }

    let run_deferred = |bind_speculative: bool| -> Vec<u8> {
        let native = PersistentFactory::new(NativeMetalFactory::new(256, 256).expect("Metal"));
        let mut session = DeferredSession::with_caps(Default::default());
        if bind_speculative {
            session.bind_render_context(native.persistent_context());
        }
        let images: Vec<_> = pngs
            .iter()
            .map(|bytes| session.decode_image(bytes).expect("record deferred PNG"))
            .collect();
        {
            let screen = session.screen_renderer(0);
            let mut screen = screen.borrow_mut();
            for (img, (x, y)) in images.iter().zip(positions) {
                screen.save();
                screen.transform(Mat2D([1.0, 0.0, 0.0, 1.0, x, y]));
                screen.draw_image(
                    Some(img.as_ref()),
                    ImageSampler::default(),
                    BlendMode::SrcOver,
                    1.0,
                );
                screen.restore();
            }
        }
        let frame = take_frame(&mut session);
        let mut sink = HeadlessMetalSink {
            native,
            screen: Rc::new(RefCell::new(None)),
        };
        let mut replayer = DeferredReplayer::default();
        replayer.replay_frame(&frame, &mut sink);
        let metal_frame = sink
            .screen
            .borrow_mut()
            .take()
            .expect("Metal screen frame opened");
        let pixels = metal_frame.finish().expect("finish deferred Metal frame");
        drop(images);
        let pending = session.take_pending_destroys();
        replayer.replay_destroys(&pending.commands, &pending.ore_commands);
        assert_eq!(replayer.gpu_census().images, 0);
        pixels
    };

    // Path B: Lever 2 speculative pre-decode + NativeMetalFactory::upload_decoded_rgba8_image.
    let speculative_pixels = run_deferred(true);
    // Path C: Lever 1 rolling-window batch decode + NativeMetalFactory::upload_decoded_rgba8_image.
    let batch_pixels = run_deferred(false);

    assert_eq!(
        serial_pixels, speculative_pixels,
        "Metal GPU output with speculative parallel decode must be bit-for-bit identical to serial"
    );
    assert_eq!(
        serial_pixels, batch_pixels,
        "Metal GPU output with rolling-window parallel batch decode must be bit-for-bit identical to serial"
    );
}

#[test]
fn multi_1024px_png_parallel_decode_benchmark_sanity() {
    let _guard = lock_isolated_test_pool();
    // Load PNGs from `NUX_BENCH_PNG_DIR` when explicitly provided for local
    // profiling, otherwise generate 8 high-entropy 1024x1024 RGBA PNGs
    // exercising full deflate + PNG filter reconstruction across workers.
    let pngs: Vec<Vec<u8>> = if let Some(dir) = std::env::var_os("NUX_BENCH_PNG_DIR") {
        let mut entries: Vec<_> = std::fs::read_dir(&dir)
            .expect("read NUX_BENCH_PNG_DIR")
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .collect();
        entries.sort();
        entries
            .into_iter()
            .filter_map(|p| std::fs::read(p).ok())
            .filter(|b| b.starts_with(b"\x89PNG\r\n\x1a\n"))
            .collect()
    } else {
        (0..8u32)
            .map(|seed| {
                let mut rgba = Vec::with_capacity(1024 * 1024 * 4);
                let mut state = 0x9E37_79B9u32.wrapping_mul(seed.wrapping_add(1));
                for y in 0..1024u32 {
                    for x in 0..1024u32 {
                        state ^= state << 13;
                        state ^= state >> 17;
                        state ^= state << 5;
                        let r = ((x ^ state) & 0xff) as u8;
                        let g = ((y ^ (state >> 8)) & 0xff) as u8;
                        let b = (((x.wrapping_add(y)) ^ (state >> 16)) & 0xff) as u8;
                        let a = 200u8.wrapping_add(((state >> 24) & 0x37) as u8);
                        rgba.extend_from_slice(&[r, g, b, a]);
                    }
                }
                encode_rgba_png(1024, 1024, &rgba)
            })
            .collect()
    };
    assert!(
        pngs.len() >= 2,
        "benchmark requires at least 2 PNG images (got {})",
        pngs.len()
    );

    let t_record_unbound = Instant::now();
    let mut session = DeferredSession::with_caps(Default::default());
    let _handles: Vec<_> = pngs
        .iter()
        .map(|bytes| session.decode_image(bytes).expect("record 1024px PNG"))
        .collect();
    let unbound_open_ms = t_record_unbound.elapsed().as_secs_f64() * 1000.0;
    let frame = take_frame(&mut session);

    let t_serial = Instant::now();
    let mut serial_sink = CapturingSink::new(false);
    let mut serial_replayer = DeferredReplayer::default();
    serial_replayer.replay_frame(&frame, &mut serial_sink);
    let serial_ms = t_serial.elapsed().as_secs_f64() * 1000.0;

    let t_parallel = Instant::now();
    let mut parallel_sink = CapturingSink::new(true);
    let mut parallel_replayer = DeferredReplayer::default();
    parallel_replayer.replay_frame(&frame, &mut parallel_sink);
    let parallel_ms = t_parallel.elapsed().as_secs_f64() * 1000.0;

    assert_eq!(
        serial_sink.factory.borrow().records,
        parallel_sink.factory.borrow().records
    );
    eprintln!(
        "{} PNGs ({:.2} MB encoded): serial={:.2} ms, batch_parallel={:.2} ms ({:.2}x)",
        pngs.len(),
        pngs.iter().map(Vec::len).sum::<usize>() as f64 / (1024.0 * 1024.0),
        serial_ms,
        parallel_ms,
        serial_ms / parallel_ms.max(0.001),
    );

    // Also measure end-to-end Apple Metal GPU texture upload + Frame-0 replay
    // (both Lever 1 rolling-window batch and Lever 2 speculative pre-decode).
    #[cfg(all(feature = "renderer-metal", target_vendor = "apple"))]
    {
        use crate::NativeMetalFactory;

        struct BenchMetalSink {
            native: PersistentFactory<NativeMetalFactory>,
        }
        impl DeferredFrameSink for BenchMetalSink {
            fn factory(&mut self) -> PersistentFactoryContext {
                self.native.persistent_context().unwrap()
            }
            fn render_context(&mut self) -> Option<PersistentFactoryContext> {
                self.native.persistent_context()
            }
            fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
                Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
            }
        }

        // Serial direct Metal `decode_image` baseline.
        let mut direct_metal = NativeMetalFactory::new(256, 256).expect("Metal");
        let t_metal_serial = Instant::now();
        let serial_imgs: Vec<_> = pngs
            .iter()
            .map(|b| direct_metal.decode_image(b).expect("serial Metal decode"))
            .collect();
        let metal_serial_ms = t_metal_serial.elapsed().as_secs_f64() * 1000.0;
        drop(serial_imgs);

        // Lever 1: deferred batch parallel decode + Metal `upload_decoded_rgba8_image`.
        let native_batch = PersistentFactory::new(NativeMetalFactory::new(256, 256).expect("Metal"));
        let mut batch_sink = BenchMetalSink {
            native: native_batch,
        };
        let mut batch_replayer = DeferredReplayer::default();
        let t_metal_batch = Instant::now();
        batch_replayer.replay_frame(&frame, &mut batch_sink);
        let metal_batch_ms = t_metal_batch.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(batch_replayer.gpu_census().images as usize, pngs.len());

        // Lever 2: speculative background decode during registration + Metal Frame-0 replay.
        let native_spec = PersistentFactory::new(NativeMetalFactory::new(256, 256).expect("Metal"));
        let mut spec_session = DeferredSession::with_caps(Default::default());
        spec_session.bind_render_context(native_spec.persistent_context());
        let t_spec_total = Instant::now();
        let spec_handles: Vec<_> = pngs
            .iter()
            .map(|b| spec_session.decode_image(b).expect("spec record"))
            .collect();
        let spec_open_ms = t_spec_total.elapsed().as_secs_f64() * 1000.0;
        let spec_frame = take_frame(&mut spec_session);
        let mut spec_sink = BenchMetalSink {
            native: native_spec,
        };
        let mut spec_replayer = DeferredReplayer::default();
        let t_spec_f0 = Instant::now();
        spec_replayer.replay_frame(&spec_frame, &mut spec_sink);
        let spec_f0_ms = t_spec_f0.elapsed().as_secs_f64() * 1000.0;
        let spec_total_ms = t_spec_total.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(spec_replayer.gpu_census().images as usize, pngs.len());
        drop(spec_handles);
        let pending = spec_session.take_pending_destroys();
        spec_replayer.replay_destroys(&pending.commands, &pending.ore_commands);
        assert_eq!(spec_replayer.gpu_census().images, 0);

        let serial_total_ms = unbound_open_ms + metal_serial_ms;
        eprintln!(
            "Metal GPU ({} PNGs): serial(open={:.2} ms + F0={:.2} ms = {:.2} ms) | batch_parallel(F0={:.2} ms, F0 {:.2}x) | speculative(open={:.2} ms + F0={:.2} ms = {:.2} ms, F0 {:.2}x, open+F0 {:.2}x)",
            pngs.len(),
            unbound_open_ms,
            metal_serial_ms,
            serial_total_ms,
            metal_batch_ms,
            metal_serial_ms / metal_batch_ms.max(0.001),
            spec_open_ms,
            spec_f0_ms,
            spec_total_ms,
            metal_serial_ms / spec_f0_ms.max(0.001),
            serial_total_ms / spec_total_ms.max(0.001),
        );
    }
}
