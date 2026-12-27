//! renderer/cmd/deferred_replayer.hpp through 39afeca4.
use super::{
    canvas_schedule::{live_segments, schedule_canvases},
    deferred_cmd::replay_render_commands_with_optional_factory,
    deferred_session::{
        DeferredSegment, DeferredSession, SegmentTarget, U64SlotMap, segment_samples_canvas,
        wrap_pod_matches_canvas,
    },
    gpu_census::{GpuCensus, take_gpu_census},
    render_handle::{CANVAS_HANDLE_FLAG, CANVAS_HANDLE_MASK, INVALID_RENDER_HANDLE},
    render_replay::*,
};
use crate::deferred::ore::{ore_make_replay::OreResident, ore_replay::replayOreStream};
use nux_ore_metal::context::{RenderTargetInfo, ReplayCaps};
use nux_ore_metal::gpu_resource::AnyResourceHandle;
use nux_ore_metal::ore_cmd::{
    ore_command_buffer::OreCommandReader,
    ore_commands::{
        CommandType, DestroyResourcePOD, WrapCanvasViewMode, WrapCanvasViewPOD,
        ore_payload_size_of, packTargetSize,
    },
};
use nux_render_api::*;
use std::{cell::RefCell, collections::HashMap, rc::Rc};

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
#[derive(Default)]
pub struct DeferredFrame {
    // Rust drops fields in declaration order, so keep the retained resources
    // in C++ reverse-member destruction order. Carried retirements drop before
    // canvas/image retains can enqueue fresh retirements for a later drain.
    pub segments: Vec<DeferredSegment>,
    pub ore_reals: Vec<AnyResourceHandle>,
    pub retired_canvas_backings: Vec<super::deferred_canvas::RetiredCanvasBacking>,
    pub content_canvases: HashMap<u32, RenderCanvasHandle>,
    pub canvas_images: Vec<Rc<dyn RenderImage>>,
    pub commands: Vec<u8>,
    pub blobs: Vec<u8>,
    pub ore_commands: Vec<u8>,
    pub ore_blobs: Vec<u8>,
    pub ore_caps: ReplayCaps,
    pub ore_target_size: u32,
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
    DeferredFrame {
        commands: buffer.command_bytes().to_vec(),
        blobs: buffer.blob_bytes().to_vec(),
        ore_commands: stream.command_bytes().to_vec(),
        ore_blobs: stream.blob_bytes().to_vec(),
        canvas_images: session.canvases().borrow().images().to_vec(),
        content_canvases: session.content_canvases(),
        retired_canvas_backings: session.take_retired_canvas_backings(),
        ore_reals,
        segments,
        ore_caps,
        ore_target_size: ore.drawnTargetSize(),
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
    /// Tracks live ORE `wrapCanvasView` handles (non-target) mapped to
    /// `(generation, render_image_identity)` so drawless-clear deferral
    /// conservatively detects cross-frame persistent ORE canvas handles.
    wrapped_canvas_handles: HashMap<u32, (u32, usize)>,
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
            if self
                .wrapped_canvas_handles
                .get(&pod.handle)
                .is_some_and(|&(g, _)| g == pod.generation)
            {
                self.wrapped_canvas_handles.remove(&pod.handle);
            }
        }
    }
    pub fn reset(&mut self) {
        self.table = ResourceTable::default();
        self.ore = OreResident::default();
        self.wrapped_canvas_handles.clear();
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
        let segments = session.scheduler_segments();
        let buffer = session.command_buffer();
        let buffer = buffer.lock().unwrap();
        let ore = session.ore_context.borrow();
        let stream = ore.stream();
        let stream = stream.borrow();
        let reals = ore.realResources();
        self.replay(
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
        );
    }
    pub fn replay_frame(&mut self, frame: &DeferredFrame, sink: &mut dyn DeferredFrameSink) {
        self.replay(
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
        );
    }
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
    ) {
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
        hooks.filter = ReplayFilter::Draws;
        let has_interleaved = segments
            .iter()
            .any(|s| s.target == SegmentTarget::Ore || s.preserve_contents);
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
                                let canvas_img_id = canvas_image.borrow_mut()(segment.target_id as u32)
                                    .map(|img| img.image_identity());
                                if can_defer_drawless_canvas_clear(
                                    segments,
                                    seg_idx,
                                    segment.target_id,
                                    canvas_img_id,
                                    commands,
                                    ore_commands,
                                    ore_cursor,
                                    &self.wrapped_canvas_handles,
                                ) {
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
                            replay_ore_slice(
                                &sink,
                                &ore_commands[ore_cursor..end],
                                ore_blobs,
                                &mut self.ore,
                                &mut self.wrapped_canvas_handles,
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
                    replay_ore_slice(
                        &sink,
                        &ore_commands[ore_cursor..],
                        ore_blobs,
                        &mut self.ore,
                        &mut self.wrapped_canvas_handles,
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
                    replay_ore_slice(
                        &sink,
                        &ore_commands[ore_cursor..],
                        ore_blobs,
                        &mut self.ore,
                        &mut self.wrapped_canvas_handles,
                        &self.table,
                        ore_reals,
                        &content_canvas,
                        &canvas_image,
                        ore_caps,
                    );
                }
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
                let screen = open_screen_and_ore(
                    segment.target_id,
                    &sink,
                    &mut open_screens,
                    &mut ore_replayed,
                    ore_commands,
                    ore_blobs,
                    &mut self.ore,
                    &mut self.wrapped_canvas_handles,
                    &self.table,
                    ore_reals,
                    &content_canvas,
                    &canvas_image,
                    ore_caps,
                );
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
                open_screen_and_ore(
                    target,
                    &sink,
                    &mut open_screens,
                    &mut ore_replayed,
                    ore_commands,
                    ore_blobs,
                    &mut self.ore,
                    &mut self.wrapped_canvas_handles,
                    &self.table,
                    ore_reals,
                    &content_canvas,
                    &canvas_image,
                    ore_caps,
                );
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

#[allow(clippy::too_many_arguments)]
fn can_defer_drawless_canvas_clear(
    segments: &[DeferredSegment],
    seg_index: usize,
    canvas_id: u64,
    canvas_img_identity: Option<usize>,
    commands: &[u8],
    ore_commands: &[u8],
    mut ore_cursor: usize,
    wrapped_canvas_handles: &HashMap<u32, (u32, usize)>,
) -> bool {
    let Some(img_id) = canvas_img_identity else {
        return false;
    };
    let mut live_handles: Vec<(u32, u32)> = wrapped_canvas_handles
        .iter()
        .filter_map(|(&handle, &(gen, id))| (id == img_id).then_some((handle, gen)))
        .collect();

    let remaining = segments
        .get(seg_index.saturating_add(1)..)
        .unwrap_or(&[]);
    for next_seg in remaining {
        match next_seg.target {
            SegmentTarget::Canvas => {
                if next_seg.target_id == canvas_id {
                    return !next_seg.starts_frame;
                }
                let begin = (next_seg.begin as usize).min(commands.len());
                let end = (next_seg.end as usize).min(commands.len());
                let seg_cmds = commands.get(begin..end).unwrap_or(&[]);
                if segment_samples_canvas(seg_cmds, canvas_id) {
                    return false;
                }
            }
            SegmentTarget::Ore => {
                let end = (next_seg.end as usize).min(ore_commands.len());
                if end > ore_cursor {
                    let slice = ore_commands.get(ore_cursor..end).unwrap_or(&[]);
                    let mut reader = OreCommandReader::new(slice, &[]);
                    while let Some(kind) = reader.next::<CommandType>() {
                        match kind {
                            CommandType::destroyResource => {
                                let pod: DestroyResourcePOD = reader.read();
                                live_handles.retain(|&(h, g)| {
                                    !(h == pod.handle && g == pod.generation)
                                });
                            }
                            CommandType::wrapCanvasView => {
                                let pod: WrapCanvasViewPOD = reader.read();
                                if wrap_pod_matches_canvas(&pod, canvas_id) {
                                    return false;
                                }
                            }
                            CommandType::beginRenderPass
                            | CommandType::makeBindGroup
                            | CommandType::makeTextureView => {
                                if !live_handles.is_empty() {
                                    return false;
                                }
                                reader.skip(ore_payload_size_of(kind));
                            }
                            _ => {
                                reader.skip(ore_payload_size_of(kind));
                            }
                        }
                    }
                    ore_cursor = end;
                }
            }
            SegmentTarget::Screen => {}
        }
    }
    false
}

fn record_ore_canvas_wraps(
    commands: &[u8],
    wrapped_canvas_handles: &mut HashMap<u32, (u32, usize)>,
    canvas_image: &RefCell<&mut dyn FnMut(u32) -> Option<Rc<dyn RenderImage>>>,
) {
    let mut reader = OreCommandReader::new(commands, &[]);
    while let Some(kind) = reader.next::<CommandType>() {
        match kind {
            CommandType::wrapCanvasView => {
                let pod: WrapCanvasViewPOD = reader.read();
                if pod.mode == WrapCanvasViewMode::targetView as u32 {
                    continue;
                }
                let lookup_id = if pod.mode == WrapCanvasViewMode::imageView as u32 {
                    if pod.canvasId & CANVAS_HANDLE_FLAG == 0 {
                        continue;
                    }
                    pod.canvasId & CANVAS_HANDLE_MASK
                } else {
                    pod.canvasId
                };
                if let Some(img) = canvas_image.borrow_mut()(lookup_id) {
                    wrapped_canvas_handles.insert(pod.id, (pod.generation, img.image_identity()));
                }
            }
            CommandType::destroyResource => {
                let pod: DestroyResourcePOD = reader.read();
                if wrapped_canvas_handles
                    .get(&pod.handle)
                    .is_some_and(|&(g, _)| g == pod.generation)
                {
                    wrapped_canvas_handles.remove(&pod.handle);
                }
            }
            _ => {
                reader.skip(ore_payload_size_of(kind));
            }
        }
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
    wrapped_canvas_handles: &mut HashMap<u32, (u32, usize)>,
    table: &ResourceTable,
    reals: &[AnyResourceHandle],
    content_canvas: &RefCell<&mut dyn FnMut(u32) -> Option<RenderCanvasHandle>>,
    canvas_image: &RefCell<&mut dyn FnMut(u32) -> Option<Rc<dyn RenderImage>>>,
    ore_caps: &ReplayCaps,
) {
    if commands.is_empty() {
        return;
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
            return;
        }
        real.borrow()
            .setRenderTarget(sink.borrow_mut().target_render_target());
        replayOreStream(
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
        record_ore_canvas_wraps(commands, wrapped_canvas_handles, canvas_image);
        real.borrow().setRenderTarget(None);
        sink.borrow_mut().end_ore_frame();
        sink.borrow_mut().after_ore_frame();
    } else {
        static COUNT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 120 == 0 {
            eprintln!(
                "rive deferred: no ore context, dropping {} ore command bytes (canvas content will be lost)",
                commands.len()
            );
        }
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
    wrapped_canvas_handles: &mut HashMap<u32, (u32, usize)>,
    table: &ResourceTable,
    reals: &[AnyResourceHandle],
    content_canvas: &RefCell<&mut dyn FnMut(u32) -> Option<RenderCanvasHandle>>,
    canvas_image: &RefCell<&mut dyn FnMut(u32) -> Option<Rc<dyn RenderImage>>>,
    ore_caps: &ReplayCaps,
) -> Option<RendererOwner> {
    let screen = screens
        .get_or_insert_with(target, || sink.borrow_mut().begin_screen_frame(target))
        .clone();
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
                real.borrow()
                    .setRenderTarget(sink.borrow_mut().target_render_target());
                replayOreStream(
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
                record_ore_canvas_wraps(commands, wrapped_canvas_handles, canvas_image);
                real.borrow().setRenderTarget(None);
                sink.borrow_mut().end_ore_frame();
                ore.releaseFrameTargets();
                sink.borrow_mut().after_ore_frame();
            } else {
                static COUNT: std::sync::atomic::AtomicUsize =
                    std::sync::atomic::AtomicUsize::new(0);
                if COUNT.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 120 == 0 {
                    eprintln!(
                        "rive deferred: no ore context, dropping {} ore command bytes (canvas content will be lost)",
                        commands.len()
                    );
                }
            }
        }
        *ore_replayed = true;
    }
    screen
}
