//! renderer/cmd/deferred_replayer.hpp through 39afeca4.
use super::{
    canvas_schedule::{live_segments, schedule_canvases},
    deferred_cmd::replay_render_commands_with_optional_factory,
    deferred_session::{
        DeferredSegment, DeferredSession, OreCanvasTracker, SegmentTarget, U64SlotMap,
        collect_sampled_canvases,
    },
    gpu_census::{GpuCensus, take_gpu_census},
    image_decode_pool::PredecodeSnapshot,
    render_handle::{CANVAS_HANDLE_FLAG, CANVAS_HANDLE_MASK, INVALID_RENDER_HANDLE},
    render_replay::*,
};
use crate::deferred::ore::{ore_make_replay::OreResident, ore_replay::replayOreStream};
use nux_ore_metal::context::{RenderTargetInfo, ReplayCaps};
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::{
    ore_command_buffer::OreCommandReader,
    ore_commands::{CommandType, DestroyResourcePOD, packTargetSize},
};
use nux_render_api::*;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    sync::Arc,
};

pub trait DeferredFrameSink {
    /// HostFrameSink::m_screenMode: requested policy, not a previous frame's
    /// effective (possibly fallback-adjusted) interlock mode.
    fn frame_mode(&self) -> RenderCanvasFrameMode {
        RenderCanvasFrameMode::default()
    }
    /// HostFrameSink::canvasMode: overrides replace all three fields.
    fn canvas_mode(&self, _canvas: &RenderCanvasHandle) -> RenderCanvasFrameMode {
        self.frame_mode()
    }
    // A retained factory projection makes the source's factory and frame
    // operations independently borrowable while a canvas hook is executing.
    fn factory(&mut self) -> PersistentFactoryContext;
    /// Backs canvases at replay. Required because None drops all canvas content,
    /// so only a sink with no device should choose it.
    fn render_context(&mut self) -> Option<PersistentFactoryContext>;
    fn ore_context(&mut self) -> Option<OreContextHandle> {
        self.factory().with_factory(|factory| factory.ore())
    }
    fn begin_screen_frame(&mut self, target: u64) -> Option<RendererOwner>;
    fn default_screen_target(&mut self) -> u64 {
        0
    }
    fn begin_ore_frame(&mut self) {}
    /// Returns `false` if [`Self::begin_ore_frame`] failed to acquire a usable
    /// GPU command buffer so replay must skip recording into ORE.
    fn ore_frame_ready(&self) -> bool {
        true
    }
    /// Returns `false` if this sink recorded any error during frame replay
    /// (such as canvas/screen begin/finish failure or ORE frame failure).
    fn replay_ok(&self) -> bool {
        true
    }
    fn target_render_target(&mut self) -> Option<RenderTargetInfo> {
        None
    }
    fn set_target_preserved(&mut self, _preserved: bool) {}
    fn end_ore_frame(&mut self) {}
    fn after_ore_frame(&mut self) {
        self.factory()
            .with_factory(|factory| factory.scrub_state_after_ore());
    }
    fn begin_canvas_content(
        &mut self,
        _canvas: RenderCanvasHandle,
        _clear_color: u32,
    ) -> Option<RendererOwner> {
        None
    }
    /// Re-opens `canvas` preserving its existing pixels (`LoadAction::preserveRenderTarget`).
    /// Returns `None` by default so sinks that do not support preserve-resume
    /// never silently clear previously rendered content.
    fn begin_canvas_content_preserving(
        &mut self,
        _canvas: RenderCanvasHandle,
    ) -> Option<RendererOwner> {
        None
    }
    fn end_canvas_content(&mut self) {}
    /// HostFrameSink's open frame command buffer and retirement serials.
    /// The host owns submission and must uphold RenderCanvasFrame's unsafe
    /// finish_with_resources contract when passing a nonnull buffer.
    fn canvas_flush_resources(&mut self) -> RenderCanvasFlushResources {
        RenderCanvasFlushResources::default()
    }
    /// Prepare a foreign image for sampling on this replay device. Returning
    /// None drops its dependent make when a lazy upload is not ready.
    /// Also prepares decoded paint images; None leaves the paint unimaged.
    fn prep_foreign_image(&mut self, image: Rc<dyn RenderImage>) -> Option<Rc<dyn RenderImage>> {
        Some(image)
    }
}
pub struct DeferredFrame {
    // Rust drops fields in declaration order, so keep the retained resources
    // in C++ reverse-member destruction order. Carried retirements drop before
    // canvas/image retains can enqueue fresh retirements for a later drain.
    pub segments: Vec<DeferredSegment>,
    pub ore_reals: Vec<AnyResourceHandle>,
    pub retired_canvas_backings: Vec<super::deferred_canvas::RetiredCanvasBacking>,
    pub content_canvases: HashMap<u32, RenderCanvasHandle>,
    pub canvas_images: Vec<Rc<dyn RenderImage>>,
    pub predecoded_images: Option<PredecodeSnapshot>,
    pub commands: Vec<u8>,
    pub blobs: Vec<u8>,
    pub ore_commands: Vec<u8>,
    pub ore_blobs: Vec<u8>,
    pub ore_caps: ReplayCaps,
    pub ore_target_size: u32,
    /// Shared completion & lease token for deferred-filter/pool validation:
    /// starts pending, transitions to committed only once this frame replays
    /// cleanly, and transitions to abandoned on failed replay, failed backend
    /// submission/async completion, or when dropped without replay.
    pub frame_commit_token: Arc<DeferredFrameCommitToken>,
    _frame_commit_guard: DeferredFrameProducerGuard,
}
impl Default for DeferredFrame {
    fn default() -> Self {
        let guard = DeferredFrameProducerGuard::new();
        let token = guard.token();
        Self {
            segments: Vec::new(),
            ore_reals: Vec::new(),
            retired_canvas_backings: Vec::new(),
            content_canvases: HashMap::new(),
            canvas_images: Vec::new(),
            predecoded_images: None,
            commands: Vec::new(),
            blobs: Vec::new(),
            ore_commands: Vec::new(),
            ore_blobs: Vec::new(),
            ore_caps: ReplayCaps::default(),
            ore_target_size: 0,
            frame_commit_token: token,
            _frame_commit_guard: guard,
        }
    }
}
pub fn snapshot_frame(session: &mut DeferredSession) -> DeferredFrame {
    session.close_open_range();
    let segments = session.scheduler_segments();
    let buffer = session.command_buffer();
    let buffer = buffer.lock().unwrap();
    let ore = session.ore_context.borrow();
    let stream = ore.stream();
    let stream = stream.borrow();
    let ore_reals = ore.realResources().to_vec();
    let ore_caps = *ore.caps();
    let frame_commit_guard = session.frame_commit_guard();
    let frame_commit_token = frame_commit_guard.token();
    DeferredFrame {
        commands: buffer.command_bytes().to_vec(),
        blobs: buffer.blob_bytes().to_vec(),
        ore_commands: stream.command_bytes().to_vec(),
        ore_blobs: stream.blob_bytes().to_vec(),
        canvas_images: session.canvases().borrow().images().to_vec(),
        predecoded_images: session.snapshot_predecoded_images(),
        content_canvases: session.content_canvases(),
        retired_canvas_backings: session.take_retired_canvas_backings(),
        ore_reals,
        segments,
        ore_caps,
        ore_target_size: ore.drawnTargetSize(),
        frame_commit_token,
        _frame_commit_guard: frame_commit_guard,
    }
}
pub fn take_frame(session: &mut DeferredSession) -> DeferredFrame {
    let frame = snapshot_frame(session);
    session.reset_frame();
    frame
}

#[derive(Default)]
pub struct DeferredReplayer {
    pub table: ResourceTable,
    pub ore: OreResident,
    /// Tracks live ORE `wrapCanvasView` handles and `makeBindGroup` handles that
    /// retain canvas views so drawless-clear deferral detects cross-frame and
    /// bind-group-retained ORE canvas consumers.
    ore_canvas_tracker: OreCanvasTracker,
    stats: ReplayStats,
}
impl DeferredReplayer {
    /// Replay pending destroys outside a frame on this replayer's thread.
    /// Neither stream needs a factory, renderer, or frame sink.
    pub fn replay_destroys(&mut self, commands: &[u8], ore_commands: &[u8]) {
        let mut hooks = ReplayHooks {
            filter: ReplayFilter::Destroys,
            ..Default::default()
        };
        replay_render_commands_with_optional_factory(
            None,
            None,
            commands,
            &[],
            &mut self.table,
            &mut hooks,
        );
        let mut reader = OreCommandReader::new(ore_commands, &[]);
        while let Some(kind) = reader.next::<u32>() {
            if kind != CommandType::destroyResource as u32 {
                debug_assert!(false, "pending Ore stream contains a non-destroy command");
                break;
            }
            let pod: DestroyResourcePOD = reader.read();
            self.ore.destroy(pod.handle, pod.generation);
            self.ore_canvas_tracker
                .record_destroy(pod.handle, pod.generation);
        }
    }
    pub fn reset(&mut self) {
        self.table = ResourceTable::default();
        self.ore = OreResident::default();
        self.ore_canvas_tracker.clear();
    }
    pub fn gpu_census(&self) -> GpuCensus {
        take_gpu_census(&self.table, &self.ore)
    }
    pub fn dropped_draws(&self) -> u32 {
        self.stats.dropped_draws
    }
    pub fn replay_session(
        &mut self,
        session: &mut DeferredSession,
        sink: &mut dyn DeferredFrameSink,
    ) {
        session.close_open_range();
        let commit_token = session.frame_commit_token();
        let segments = session.scheduler_segments();
        let buffer = session.command_buffer();
        let buffer = buffer.lock().unwrap();
        let ore = session.ore_context.borrow();
        let stream = ore.stream();
        let stream = stream.borrow();
        let reals = ore.realResources();
        let predecoded_images = session.snapshot_predecoded_images();
        let ok = self.replay(
            buffer.command_bytes(),
            buffer.blob_bytes(),
            stream.command_bytes(),
            stream.blob_bytes(),
            &mut |id| session.canvas_image_at(id),
            &mut |id| session.content_canvas_at(id),
            &reals,
            sink,
            &segments,
            ore.caps(),
            ore.drawnTargetSize(),
            predecoded_images.as_ref(),
        );
        commit_token.finish(ok);
    }
    pub fn replay_frame(&mut self, frame: &DeferredFrame, sink: &mut dyn DeferredFrameSink) {
        let ok = self.replay(
            &frame.commands,
            &frame.blobs,
            &frame.ore_commands,
            &frame.ore_blobs,
            &mut |id| frame.canvas_images.get(id as usize).cloned(),
            &mut |id| frame.content_canvases.get(&id).cloned(),
            &frame.ore_reals,
            sink,
            &frame.segments,
            &frame.ore_caps,
            frame.ore_target_size,
            frame.predecoded_images.as_ref(),
        );
        frame.frame_commit_token.finish(ok);
    }
    #[allow(clippy::too_many_arguments)]
    fn replay(
        &mut self,
        commands: &[u8],
        blobs: &[u8],
        ore_commands: &[u8],
        ore_blobs: &[u8],
        canvas_image: &mut dyn FnMut(u32) -> Option<Rc<dyn RenderImage>>,
        content_canvas: &mut dyn FnMut(u32) -> Option<RenderCanvasHandle>,
        ore_reals: &[AnyResourceHandle],
        sink: &mut dyn DeferredFrameSink,
        segments: &[DeferredSegment],
        ore_caps: &ReplayCaps,
        ore_target_size: u32,
        predecoded_images: Option<&PredecodeSnapshot>,
    ) -> bool {
        self.stats = ReplayStats::default();
        let target = if ore_target_size != 0 && sink.ore_context().is_some() {
            sink.target_render_target()
        } else {
            None
        };
        sink.set_target_preserved(
            target.is_some_and(|target| {
                packTargetSize(target.width, target.height) == ore_target_size
            }),
        );
        self.table.clear_version_aliases();
        // The proxy borrows only for individual Factory operations, leaving
        // sink callbacks free to access the same retained concrete factory.
        let mut factory = sink.factory();
        let sink = RefCell::new(sink);
        let canvas_image = RefCell::new(canvas_image);
        let content_canvas = RefCell::new(content_canvas);
        let open_content = RefCell::new((INVALID_RENDER_HANDLE, None::<RendererOwner>));
        let open_saves = Rc::new(RefCell::new(HashMap::new()));
        let preserve_next_canvas = std::cell::Cell::new(false);
        let override_clear_color = std::cell::Cell::new(None::<u32>);
        let canvas_open_failed = std::cell::Cell::new(false);
        let mut hooks = ReplayHooks {
            filter: ReplayFilter::Resources,
            prep_image: Some(Box::new(|image| {
                sink.borrow_mut().prep_foreign_image(image)
            })),
            canvas_image: Some(Box::new(|id| {
                // Paint mutations retain the image in the resources pass,
                // before content replay can otherwise allocate its backing.
                resolve_canvas(id, &content_canvas, &sink);
                canvas_image.borrow_mut()(id)
            })),
            stats: Some(&mut self.stats),
            open_saves: Some(open_saves.clone()),
            predecoded_images,
            begin_canvas_content: Some(Box::new(|id, clear_color| {
                let mut open = open_content.borrow_mut();
                if id == open.0 {
                    return open.1.clone();
                }
                let preserve = preserve_next_canvas.get();
                let effective_clear = override_clear_color.get().unwrap_or(clear_color);
                open.1 = resolve_canvas(id, &content_canvas, &sink).and_then(|canvas| {
                    if preserve {
                        sink.borrow_mut().begin_canvas_content_preserving(canvas)
                    } else {
                        sink.borrow_mut()
                            .begin_canvas_content(canvas, effective_clear)
                    }
                });
                if open.1.is_none() {
                    canvas_open_failed.set(true);
                }
                open.0 = id;
                open.1.clone()
            })),
        };
        retry_pending_paint_images(&mut self.table, &mut hooks);
        replay_render_commands(
            &mut factory,
            None,
            commands,
            blobs,
            &mut self.table,
            &mut hooks,
        );
        hooks.predecoded_images = None;
        hooks.filter = ReplayFilter::Draws;
        let has_interleaved = segments
            .iter()
            .any(|s| s.target == SegmentTarget::Ore || s.preserve_contents);
        let mut ore_ok = true;
        if has_interleaved {
            // Phase A: Replay all offscreen Canvas and interleaved Ore segments
            // in exact chronological recording order BEFORE opening any Screen
            // frame so RenderContext screen and offscreen frames never overlap
            // and future ORE segments are never drained before their producers.
            let mut ore_cursor = 0usize;
            let mut screens: Vec<&DeferredSegment> = Vec::new();
            let mut canvas_state: U64SlotMap<Vec<Vec<u8>>> = U64SlotMap::new();
            let mut deferred_clears: U64SlotMap<u32> = U64SlotMap::new();
            let mut any_canvas = false;
            let next_same_canvas = compute_next_same_canvas(segments);
            let mut defer_index: Option<DrawlessDeferIndex> = None;
            for (seg_idx, segment) in segments.iter().enumerate() {
                match segment.target {
                    SegmentTarget::Canvas => {
                        any_canvas = true;
                        let seg_begin = (segment.begin as usize).min(commands.len());
                        let seg_end = (segment.end as usize).min(commands.len());
                        let seg_bytes = commands.get(seg_begin..seg_end).unwrap_or(&[]);
                        let has_draws = segment_has_draw_commands(seg_bytes);
                        let pending_clear = if segment.starts_frame {
                            deferred_clears.remove(&segment.target_id);
                            Some(extract_canvas_clear_color(seg_bytes).unwrap_or(0))
                        } else {
                            deferred_clears.remove(&segment.target_id)
                        };

                        if !has_draws {
                            if let Some(clear_color) = pending_clear {
                                let resume_idx = next_same_canvas
                                    .get(seg_idx)
                                    .copied()
                                    .flatten()
                                    .filter(|&next_i| {
                                        segments
                                            .get(next_i)
                                            .is_some_and(|next| !next.starts_frame)
                                    });
                                let can_defer = if let Some(next_i) = resume_idx {
                                    let canvas_img_id =
                                        canvas_image.borrow_mut()(segment.target_id as u32)
                                            .map(|img| img.image_identity());
                                    if let Some(img_id) = canvas_img_id {
                                        let index = defer_index.get_or_insert_with(|| {
                                            DrawlessDeferIndex::build(
                                                segments,
                                                seg_idx,
                                                commands,
                                                ore_commands,
                                                ore_blobs,
                                                ore_cursor,
                                                &self.ore_canvas_tracker,
                                                &canvas_image,
                                            )
                                        });
                                        index.can_defer(seg_idx, next_i, segment.target_id, img_id)
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                };
                                if can_defer {
                                    if segment.starts_frame || !segment.restore_state {
                                        canvas_state.insert(segment.target_id, vec![Vec::new()]);
                                    }
                                    record_canvas_state_ops(
                                        canvas_state.get_or_insert_with(segment.target_id, || {
                                            vec![Vec::new()]
                                        }),
                                        seg_bytes,
                                    );
                                    deferred_clears.insert(segment.target_id, clear_color);
                                    continue;
                                }
                            } else {
                                // Already cleared (or externally populated via `resume_canvas_content`)
                                // and this preserve segment emits zero drawing commands: record state
                                // transitions and skip the no-op GPU Load+Store round-trip.
                                if !segment.restore_state {
                                    canvas_state.insert(segment.target_id, vec![Vec::new()]);
                                }
                                record_canvas_state_ops(
                                    canvas_state.get_or_insert_with(segment.target_id, || {
                                        vec![Vec::new()]
                                    }),
                                    seg_bytes,
                                );
                                continue;
                            }
                        }

                        let preserve = pending_clear.is_none();
                        if segment.starts_frame || !segment.restore_state {
                            canvas_state.insert(segment.target_id, vec![Vec::new()]);
                        }
                        preserve_next_canvas.set(preserve);
                        override_clear_color.set(pending_clear);
                        if !segment.starts_frame && segment.restore_state {
                            if let Some(frames) = canvas_state.get(&segment.target_id) {
                                let restore_bytes = flatten_canvas_state_ops(frames);
                                if !restore_bytes.is_empty() {
                                    let cid = segment.target_id as u32;
                                    let opened =
                                        resolve_canvas(cid, &content_canvas, &sink).and_then(|c| {
                                            if preserve {
                                                sink.borrow_mut()
                                                    .begin_canvas_content_preserving(c)
                                            } else {
                                                sink.borrow_mut().begin_canvas_content(
                                                    c,
                                                    pending_clear.unwrap_or(0),
                                                )
                                            }
                                        });
                                    if let Some(renderer) = opened {
                                        *open_content.borrow_mut() = (cid, Some(renderer.clone()));
                                        replay_render_commands(
                                            &mut factory,
                                            Some(renderer.borrow_mut().as_mut()),
                                            &restore_bytes,
                                            blobs,
                                            &mut self.table,
                                            &mut hooks,
                                        );
                                    }
                                }
                            }
                        }
                        replay_render_commands(
                            &mut factory,
                            None,
                            seg_bytes,
                            blobs,
                            &mut self.table,
                            &mut hooks,
                        );
                        preserve_next_canvas.set(false);
                        override_clear_color.set(None);
                        record_canvas_state_ops(
                            canvas_state
                                .get_or_insert_with(segment.target_id, || vec![Vec::new()]),
                            seg_bytes,
                        );
                        let content_renderer = open_content.borrow().1.clone();
                        if let Some(renderer) = content_renderer {
                            let id = {
                                let r = renderer.borrow();
                                (&**r as *const dyn Renderer as *const ()) as usize
                            };
                            // Unwind any unpopped Save frames on the closed backend renderer
                            // before ending the canvas frame; `canvas_state` retains them for
                            // replay if this canvas resumes after the interruption.
                            if let Some(depth) = open_saves.borrow_mut().remove(&id) {
                                let mut r = renderer.borrow_mut();
                                for _ in 0..depth {
                                    r.restore();
                                }
                            }
                            sink.borrow_mut().end_canvas_content();
                        }
                        *open_content.borrow_mut() = (INVALID_RENDER_HANDLE, None);
                    }
                    SegmentTarget::Ore => {
                        let end = (segment.end as usize).min(ore_commands.len());
                        if end > ore_cursor {
                            ore_ok &= replay_ore_slice(
                                &sink,
                                &ore_commands[ore_cursor..end],
                                ore_blobs,
                                &mut self.ore,
                                &mut self.ore_canvas_tracker,
                                &self.table,
                                ore_reals,
                                &content_canvas,
                                &canvas_image,
                                ore_caps,
                            );
                            ore_cursor = end;
                        }
                    }
                    SegmentTarget::Screen => {
                        screens.push(segment);
                    }
                }
            }
            // Phase B: Replay screen segments (and any trailing un-flushed ORE tail
            // strictly after a screen frame has been successfully opened).
            let mut open_screens: U64SlotMap<Option<RendererOwner>> = U64SlotMap::new();
            for segment in &screens {
                let screen = open_screens
                    .get_or_insert_with(segment.target_id, || {
                        sink.borrow_mut().begin_screen_frame(segment.target_id)
                    })
                    .clone();
                if screen.is_some() && ore_cursor < ore_commands.len() {
                    ore_ok &= replay_ore_slice(
                        &sink,
                        &ore_commands[ore_cursor..],
                        ore_blobs,
                        &mut self.ore,
                        &mut self.ore_canvas_tracker,
                        &self.table,
                        ore_reals,
                        &content_canvas,
                        &canvas_image,
                        ore_caps,
                    );
                    ore_cursor = ore_commands.len();
                }
                if let Some(screen) = screen {
                    replay_render_commands(
                        &mut factory,
                        Some(screen.borrow_mut().as_mut()),
                        &commands[segment.begin as usize..segment.end as usize],
                        blobs,
                        &mut self.table,
                        &mut hooks,
                    );
                } else {
                    replay_render_commands(
                        &mut factory,
                        None,
                        &commands[segment.begin as usize..segment.end as usize],
                        blobs,
                        &mut self.table,
                        &mut hooks,
                    );
                }
            }
            if open_screens.is_empty() && (any_canvas || !ore_commands.is_empty()) {
                let target = sink.borrow_mut().default_screen_target();
                let screen = open_screens
                    .get_or_insert_with(target, || sink.borrow_mut().begin_screen_frame(target))
                    .clone();
                if screen.is_some() && ore_cursor < ore_commands.len() {
                    ore_ok &= replay_ore_slice(
                        &sink,
                        &ore_commands[ore_cursor..],
                        ore_blobs,
                        &mut self.ore,
                        &mut self.ore_canvas_tracker,
                        &self.table,
                        ore_reals,
                        &content_canvas,
                        &canvas_image,
                        ore_caps,
                    );
                    ore_cursor = ore_commands.len();
                }
            }
            if ore_cursor < ore_commands.len() {
                ore_ok = false;
            }
            self.ore.releaseFrameTargets();
        } else {
            let live = live_segments(segments);
            let mut screens = Vec::new();
            let mut canvas_ranges: U64SlotMap<Vec<&DeferredSegment>> = U64SlotMap::new();
            for segment in &live {
                if segment.target == SegmentTarget::Screen {
                    screens.push(segment);
                } else {
                    canvas_ranges
                        .get_or_insert_with(segment.target_id, Vec::new)
                        .push(segment);
                }
            }
            let schedule = schedule_canvases(commands, &live);
            if schedule.had_cycle {
                static COUNT: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 120 == 0 {
                    eprintln!(
                        "rive deferred: canvas sample cycle, the back edge samples the previous frame"
                    );
                }
            }
            for canvas_id in schedule.order {
                if let Some(segs) = canvas_ranges.get(&canvas_id) {
                    for segment in segs {
                        replay_render_commands(
                            &mut factory,
                            None,
                            &commands[segment.begin as usize..segment.end as usize],
                            blobs,
                            &mut self.table,
                            &mut hooks,
                        );
                    }
                }
                let content_renderer = open_content.borrow().1.clone();
                if let Some(renderer) = content_renderer {
                    let id = (&**renderer.borrow() as *const dyn Renderer as *const ()) as usize;
                    sink.borrow_mut().end_canvas_content();
                    open_saves.borrow_mut().remove(&id);
                }
                *open_content.borrow_mut() = (INVALID_RENDER_HANDLE, None);
            }
            let mut ore_replayed = false;
            let mut open_screens: U64SlotMap<Option<RendererOwner>> = U64SlotMap::new();
            for segment in screens {
                let (screen, slice_ok) = open_screen_and_ore(
                    segment.target_id,
                    &sink,
                    &mut open_screens,
                    &mut ore_replayed,
                    ore_commands,
                    ore_blobs,
                    &mut self.ore,
                    &mut self.ore_canvas_tracker,
                    &self.table,
                    ore_reals,
                    &content_canvas,
                    &canvas_image,
                    ore_caps,
                );
                ore_ok &= slice_ok;
                if let Some(screen) = screen {
                    replay_render_commands(
                        &mut factory,
                        Some(screen.borrow_mut().as_mut()),
                        &commands[segment.begin as usize..segment.end as usize],
                        blobs,
                        &mut self.table,
                        &mut hooks,
                    );
                } else {
                    replay_render_commands(
                        &mut factory,
                        None,
                        &commands[segment.begin as usize..segment.end as usize],
                        blobs,
                        &mut self.table,
                        &mut hooks,
                    );
                }
            }
            if open_screens.is_empty() && (!ore_commands.is_empty() || !canvas_ranges.is_empty()) {
                let target = sink.borrow_mut().default_screen_target();
                let (_, slice_ok) = open_screen_and_ore(
                    target,
                    &sink,
                    &mut open_screens,
                    &mut ore_replayed,
                    ore_commands,
                    ore_blobs,
                    &mut self.ore,
                    &mut self.ore_canvas_tracker,
                    &self.table,
                    ore_reals,
                    &content_canvas,
                    &canvas_image,
                    ore_caps,
                );
                ore_ok &= slice_ok;
            }
            if !ore_commands.is_empty() && !ore_replayed {
                ore_ok = false;
            }
        }
        hooks.filter = ReplayFilter::Destroys;
        replay_render_commands(
            &mut factory,
            None,
            commands,
            blobs,
            &mut self.table,
            &mut hooks,
        );
        drop(hooks);
        ore_ok
            && !canvas_open_failed.get()
            && self.stats.dropped_draws == 0
            && sink.borrow().replay_ok()
    }
}
fn resolve_canvas(
    id: u32,
    content_canvas: &RefCell<&mut dyn FnMut(u32) -> Option<RenderCanvasHandle>>,
    sink: &RefCell<&mut dyn DeferredFrameSink>,
) -> Option<RenderCanvasHandle> {
    let canvas = content_canvas.borrow_mut()(id)?;
    if !canvas.borrow().is_backed() {
        let device = sink.borrow_mut().render_context();
        if let Some(mut device) = device {
            device.ensure_canvas_backing(&canvas);
        } else {
            static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
            if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 120 == 0 {
                eprintln!(
                    "rive deferred: canvas {} has no backing and the sink returned no renderContext(); its content is dropped",
                    id
                );
            }
        }
    }
    let backed = canvas.borrow().is_backed();
    backed.then_some(canvas)
}

fn segment_has_draw_commands(bytes: &[u8]) -> bool {
    use super::render_commands::{RenderCmd, payload_size_of};
    let mut pos = 0usize;
    while let Some(&opcode) = bytes.get(pos) {
        let Some(cmd) = RenderCmd::from_byte(opcode) else {
            break;
        };
        let Some(payload_start) = pos.checked_add(1) else {
            break;
        };
        let Some(end) = payload_start.checked_add(payload_size_of(cmd)) else {
            break;
        };
        if end > bytes.len() {
            break;
        }
        if matches!(
            cmd,
            RenderCmd::DrawPath
                | RenderCmd::DrawImage
                | RenderCmd::DrawImageMesh
                | RenderCmd::DrawImageMeshInstanced
                | RenderCmd::ApplyLayerMask
        ) {
            return true;
        }
        pos = end;
    }
    false
}

fn extract_canvas_clear_color(bytes: &[u8]) -> Option<u32> {
    use super::command_stream::WirePod;
    use super::render_commands::{CanvasContentPod, RenderCmd, payload_size_of};
    let mut pos = 0usize;
    while let Some(&opcode) = bytes.get(pos) {
        let cmd = RenderCmd::from_byte(opcode)?;
        let payload_start = pos.checked_add(1)?;
        let end = payload_start.checked_add(payload_size_of(cmd))?;
        let payload = bytes.get(payload_start..end)?;
        if cmd == RenderCmd::CanvasContentBegin {
            let pod = CanvasContentPod::decode(payload);
            return Some(pod.clear_color);
        }
        pos = end;
    }
    None
}

/// Precomputes for each `SegmentTarget::Canvas` segment the index of the next
/// segment targeting the same canvas (`None` if this is the last segment for
/// that canvas in the frame). Runs in O(segments.len()).
fn compute_next_same_canvas(segments: &[DeferredSegment]) -> Vec<Option<usize>> {
    let mut next = vec![None; segments.len()];
    let mut last_seen: U64SlotMap<usize> = U64SlotMap::new();
    for (idx, seg) in segments.iter().enumerate().rev() {
        if seg.target == SegmentTarget::Canvas {
            let following = last_seen.insert(seg.target_id, idx);
            if let Some(slot) = next.get_mut(idx) {
                *slot = following;
            }
        }
    }
    next
}

/// Linear-time index over a frame's canvas-sample and ORE-canvas-touch segment
/// positions so drawless clear deferral checks run in O(log S) without cloning
/// `OreCanvasTracker` or rescanning the suffix per drawless canvas.
struct DrawlessDeferIndex {
    canvas_sampled_at: HashMap<u64, Vec<usize>>,
    ore_touched_at: HashMap<usize, Vec<usize>>,
    ore_unknown_at: Vec<usize>,
}

impl DrawlessDeferIndex {
    #[allow(clippy::too_many_arguments)]
    fn build(
        segments: &[DeferredSegment],
        start_seg_idx: usize,
        commands: &[u8],
        ore_commands: &[u8],
        ore_blobs: &[u8],
        mut ore_cursor: usize,
        tracker_at_start: &OreCanvasTracker,
        canvas_image: &RefCell<&mut dyn FnMut(u32) -> Option<Rc<dyn RenderImage>>>,
    ) -> Self {
        let mut canvas_sampled_at: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut ore_touched_at: HashMap<usize, Vec<usize>> = HashMap::new();
        let mut ore_unknown_at: Vec<usize> = Vec::new();
        let mut tracker = tracker_at_start.clone();
        let mut sampled_scratch: HashSet<u64> = HashSet::new();

        for (idx, seg) in segments.iter().enumerate().skip(start_seg_idx) {
            match seg.target {
                SegmentTarget::Canvas => {
                    let begin = (seg.begin as usize).min(commands.len());
                    let end = (seg.end as usize).min(commands.len());
                    let seg_cmds = commands.get(begin..end).unwrap_or(&[]);
                    sampled_scratch.clear();
                    collect_sampled_canvases(seg_cmds, &mut sampled_scratch);
                    for &cid in &sampled_scratch {
                        canvas_sampled_at.entry(cid).or_default().push(idx);
                    }
                }
                SegmentTarget::Ore => {
                    let end = (seg.end as usize).min(ore_commands.len());
                    if end > ore_cursor {
                        let slice = ore_commands.get(ore_cursor..end).unwrap_or(&[]);
                        let deps = tracker.scan_slice(slice, ore_blobs, &mut |id| {
                            canvas_image.borrow_mut()(id).map(|img| img.image_identity())
                        });
                        if deps.has_unknown_dep {
                            ore_unknown_at.push(idx);
                        }
                        for img_id in deps.read_canvases {
                            ore_touched_at.entry(img_id).or_default().push(idx);
                        }
                        for img_id in deps.written_canvases {
                            let list = ore_touched_at.entry(img_id).or_default();
                            if list.last().copied() != Some(idx) {
                                list.push(idx);
                            }
                        }
                        ore_cursor = end;
                    }
                }
                SegmentTarget::Screen => {}
            }
        }
        Self {
            canvas_sampled_at,
            ore_touched_at,
            ore_unknown_at,
        }
    }

    fn has_index_between(sorted: &[usize], after: usize, before: usize) -> bool {
        let pos = sorted.partition_point(|&i| i <= after);
        sorted.get(pos).is_some_and(|&i| i < before)
    }

    fn can_defer(&self, seg_idx: usize, next_idx: usize, canvas_id: u64, img_id: usize) -> bool {
        if Self::has_index_between(&self.ore_unknown_at, seg_idx, next_idx) {
            return false;
        }
        if self
            .canvas_sampled_at
            .get(&canvas_id)
            .is_some_and(|list| Self::has_index_between(list, seg_idx, next_idx))
        {
            return false;
        }
        if self
            .ore_touched_at
            .get(&img_id)
            .is_some_and(|list| Self::has_index_between(list, seg_idx, next_idx))
        {
            return false;
        }
        true
    }
}

fn record_canvas_state_ops(frames: &mut Vec<Vec<u8>>, bytes: &[u8]) {
    use super::render_commands::{RenderCmd, payload_size_of};
    if frames.is_empty() {
        frames.push(Vec::new());
    }
    let mut pos = 0usize;
    while pos < bytes.len() {
        let Some(cmd) = RenderCmd::from_byte(bytes[pos]) else {
            break;
        };
        let end = pos + 1 + payload_size_of(cmd);
        if end > bytes.len() {
            break;
        }
        match cmd {
            RenderCmd::Save => frames.push(Vec::new()),
            RenderCmd::Restore => {
                if frames.len() > 1 {
                    frames.pop();
                }
            }
            RenderCmd::Transform
            | RenderCmd::ClipPath
            | RenderCmd::ClipStroke
            | RenderCmd::ModulateOpacity
            | RenderCmd::ModulateColor => {
                if let Some(top) = frames.last_mut() {
                    top.extend_from_slice(&bytes[pos..end]);
                }
            }
            _ => {}
        }
        pos = end;
    }
}

fn flatten_canvas_state_ops(frames: &[Vec<u8>]) -> Vec<u8> {
    use super::render_commands::RenderCmd;
    let mut out = Vec::new();
    for (idx, frame) in frames.iter().enumerate() {
        if idx > 0 {
            out.push(RenderCmd::Save as u8);
        }
        out.extend_from_slice(frame);
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn replay_ore_slice(
    sink: &RefCell<&mut dyn DeferredFrameSink>,
    commands: &[u8],
    blobs: &[u8],
    ore: &mut OreResident,
    ore_canvas_tracker: &mut OreCanvasTracker,
    table: &ResourceTable,
    reals: &[AnyResourceHandle],
    content_canvas: &RefCell<&mut dyn FnMut(u32) -> Option<RenderCanvasHandle>>,
    canvas_image: &RefCell<&mut dyn FnMut(u32) -> Option<Rc<dyn RenderImage>>>,
    ore_caps: &ReplayCaps,
) -> bool {
    if commands.is_empty() {
        return true;
    }
    let real = sink.borrow_mut().ore_context();
    if let Some(real) = real {
        if ore_caps.featuresKnown && !ore_caps.matchesReplayDevice(&*real.borrow()) {
            eprintln!(
                "rive deferred: TRIPWIRE replay device disagrees with the declared ReplayCaps"
            );
            debug_assert!(false, "replay device does not match declared caps");
        }
        sink.borrow_mut().begin_ore_frame();
        if !sink.borrow().ore_frame_ready() {
            return false;
        }
        real.borrow()
            .setRenderTarget(sink.borrow_mut().target_render_target());
        let stream_ok = replayOreStream(
            &mut *real.borrow_mut(),
            commands,
            blobs,
            ore,
            &mut |id| reals.get((id & 0x7fffffff) as usize).cloned(),
            &mut |id| {
                resolve_canvas(id, content_canvas, sink).map(|canvas| canvas_texture_info(&canvas))
            },
            &mut |id| {
                if id & CANVAS_HANDLE_FLAG != 0 {
                    let foreign = canvas_image.borrow_mut()(id & CANVAS_HANDLE_MASK)?;
                    return sink
                        .borrow_mut()
                        .prep_foreign_image(foreign)
                        .and_then(|image| image.ore_texture_info());
                }
                table
                    .images
                    .get(id)
                    .and_then(|image| image.ore_texture_info())
            },
        );
        ore_canvas_tracker.advance_slice(commands, blobs, &mut |id| {
            canvas_image.borrow_mut()(id).map(|img| img.image_identity())
        });
        real.borrow().setRenderTarget(None);
        sink.borrow_mut().end_ore_frame();
        sink.borrow_mut().after_ore_frame();
        stream_ok && sink.borrow().replay_ok()
    } else {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 120 == 0 {
            eprintln!(
                "rive deferred: no ore context, dropping {} ore command bytes (canvas content will be lost)",
                commands.len()
            );
        }
        false
    }
}

#[allow(clippy::too_many_arguments)]
fn open_screen_and_ore(
    target: u64,
    sink: &RefCell<&mut dyn DeferredFrameSink>,
    screens: &mut U64SlotMap<Option<RendererOwner>>,
    ore_replayed: &mut bool,
    commands: &[u8],
    blobs: &[u8],
    ore: &mut OreResident,
    ore_canvas_tracker: &mut OreCanvasTracker,
    table: &ResourceTable,
    reals: &[AnyResourceHandle],
    content_canvas: &RefCell<&mut dyn FnMut(u32) -> Option<RenderCanvasHandle>>,
    canvas_image: &RefCell<&mut dyn FnMut(u32) -> Option<Rc<dyn RenderImage>>>,
    ore_caps: &ReplayCaps,
) -> (Option<RendererOwner>, bool) {
    let screen = screens
        .get_or_insert_with(target, || sink.borrow_mut().begin_screen_frame(target))
        .clone();
    let mut ore_ok = true;
    // Ore commands may depend on this frame's screen command buffer.
    // Never consume them when the host failed to open that screen.
    if screen.is_some() && !*ore_replayed {
        if !commands.is_empty() {
            let real = sink.borrow_mut().ore_context();
            if let Some(real) = real {
                if ore_caps.featuresKnown && !ore_caps.matchesReplayDevice(&*real.borrow()) {
                    eprintln!(
                        "rive deferred: TRIPWIRE replay device disagrees with the declared ReplayCaps"
                    );
                    debug_assert!(false, "replay device does not match declared caps");
                }
                sink.borrow_mut().begin_ore_frame();
                if !sink.borrow().ore_frame_ready() {
                    ore_ok = false;
                } else {
                    real.borrow()
                        .setRenderTarget(sink.borrow_mut().target_render_target());
                    let stream_ok = replayOreStream(
                        &mut *real.borrow_mut(),
                        commands,
                        blobs,
                        ore,
                        &mut |id| reals.get((id & 0x7fffffff) as usize).cloned(),
                        &mut |id| {
                            resolve_canvas(id, content_canvas, sink)
                                .map(|canvas| canvas_texture_info(&canvas))
                        },
                        &mut |id| {
                            if id & CANVAS_HANDLE_FLAG != 0 {
                                let foreign = canvas_image.borrow_mut()(id & CANVAS_HANDLE_MASK)?;
                                return sink
                                    .borrow_mut()
                                    .prep_foreign_image(foreign)
                                    .and_then(|image| image.ore_texture_info());
                            }
                            table
                                .images
                                .get(id)
                                .and_then(|image| image.ore_texture_info())
                        },
                    );
                    ore_canvas_tracker.advance_slice(commands, blobs, &mut |id| {
                        canvas_image.borrow_mut()(id).map(|img| img.image_identity())
                    });
                    real.borrow().setRenderTarget(None);
                    sink.borrow_mut().end_ore_frame();
                    ore.releaseFrameTargets();
                    sink.borrow_mut().after_ore_frame();
                    ore_ok = stream_ok && sink.borrow().replay_ok();
                }
            } else {
                static COUNT: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 120 == 0 {
                    eprintln!(
                        "rive deferred: no ore context, dropping {} ore command bytes (canvas content will be lost)",
                        commands.len()
                    );
                }
                ore_ok = false;
            }
        }
        *ore_replayed = true;
    }
    (screen, ore_ok)
}
