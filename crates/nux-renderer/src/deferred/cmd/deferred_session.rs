//! renderer/cmd/deferred_session.hpp through 7fb595be.
//! Supported Rust roots retain the scripting/ORE/canvas recorder branch.
//! The upstream no-ORE Canvas2D build is not a product configuration here.
use super::render_replay::RendererOwner;
use super::{
    deferred_render_factory::*, deferred_render_resource::SharedRenderCommandBuffer,
    foreign_image_registry::ForeignImageRegistry, render_commands::*, render_handle::*,
};
use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::deferred::ore::ore_deferred_context::DeferredOreContext;
use nux_ore_metal::context::ContextApi;
pub use nux_ore_metal::context::ReplayCaps;
use nux_ore_metal::ore_cmd::{
    ore_command_buffer::OreCommandReader,
    ore_commands::{CommandType, WrapCanvasViewMode, WrapCanvasViewPOD, ore_payload_size_of},
};
use nux_render_api::*;
use std::{
    cell::RefCell,
    collections::HashMap,
    rc::{Rc, Weak},
};

#[derive(Default)]
pub(super) struct U64SlotMap<V> {
    index: HashMap<u64, u32>,
    slots: Vec<Option<V>>,
    free: Vec<u32>,
}

impl<V> U64SlotMap<V> {
    pub(super) fn new() -> Self {
        Self {
            index: HashMap::new(),
            slots: Vec::new(),
            free: Vec::new(),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.index.is_empty()
    }

    pub(super) fn clear(&mut self) {
        self.index.clear();
        self.slots.clear();
        self.free.clear();
    }

    pub(super) fn get(&self, key: &u64) -> Option<&V> {
        let slot = *self.index.get(key)?;
        self.slots.get(slot as usize)?.as_ref()
    }

    pub(super) fn insert(&mut self, key: u64, value: V) -> Option<V> {
        if let Some(&slot) = self.index.get(&key) {
            return self.slots.get_mut(slot as usize)?.replace(value);
        }
        if let Some(slot) = self.free.pop() {
            if let Some(cell) = self.slots.get_mut(slot as usize) {
                *cell = Some(value);
                self.index.insert(key, slot);
            }
            return None;
        }
        if let Ok(slot) = u32::try_from(self.slots.len()) {
            self.slots.push(Some(value));
            self.index.insert(key, slot);
        }
        None
    }

    pub(super) fn get_or_insert_with<F: FnOnce() -> V>(&mut self, key: u64, make: F) -> &mut V {
        if let Some(&slot) = self.index.get(&key) {
            return self.slots[slot as usize].get_or_insert_with(make);
        }
        let value = make();
        if let Some(slot) = self.free.pop() {
            self.index.insert(key, slot);
            return self.slots[slot as usize].insert(value);
        }
        let slot = self.slots.len();
        self.slots.push(None);
        self.index.insert(key, slot as u32);
        self.slots[slot].insert(value)
    }

    pub(super) fn remove(&mut self, key: &u64) -> Option<V> {
        let slot = self.index.remove(key)?;
        let prev = self.slots.get_mut(slot as usize)?.take();
        if prev.is_some() {
            self.free.push(slot);
        }
        prev
    }

    pub(super) fn values(&self) -> impl Iterator<Item = &V> + '_ {
        self.slots.iter().flatten()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegmentTarget {
    Canvas,
    Screen,
    Ore,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DeferredSegment {
    pub target: SegmentTarget,
    pub target_id: u64,
    pub begin: u32,
    pub end: u32,
    // Opened by begin_canvas_content. Replay keeps a canvas's last frame only.
    pub starts_frame: bool,
    // Opened by resume_canvas_content or reopened after an interleaved ORE
    // boundary. Replay preserves existing pixels (`LoadAction::preserveRenderTarget`).
    pub preserve_contents: bool,
    // True when a canvas was interrupted mid-frame (by a nested canvas or
    // interleaved ORE boundary) so interleaved replay restores its active
    // transform/clip/modulation stack on resume.
    pub restore_state: bool,
}

pub struct PendingDestroyBytes {
    pub commands: Vec<u8>,
    pub ore_commands: Vec<u8>,
}

impl PendingDestroyBytes {
    pub fn empty(&self) -> bool {
        self.commands.is_empty() && self.ore_commands.is_empty()
    }
}

/// A non-owning host attachment notified before its session closes retirement.
pub trait DeferredSessionAttachment {
    /// The live destruction borrow lets the host take any unreplayed frame.
    /// This replaces the upstream host's retained non-owning session pointer;
    /// a Rust Weak handle can no longer upgrade during the final Drop.
    fn deferred_session_destroyed(&self, session: &mut DeferredSession);
}

#[derive(Default)]
struct SessionAttachments {
    // Weak keeps the source's non-owning registration without exposing a
    // dangling raw pointer when a Rust host is dropped without detaching.
    hosts: RefCell<Vec<Weak<dyn DeferredSessionAttachment>>>,
}

// The source session's route fields have a separate interior owner so calling
// its returned renderer can route without borrowing the factory or ORE owner.
pub struct SessionRouting {
    pub buffer: SharedRenderCommandBuffer,
    pub canvases: Rc<RefCell<ForeignImageRegistry>>,
    pub content_canvases: HashMap<u32, RenderCanvasHandle>,
    canvas_clear: HashMap<u64, u32>,
    pub segments: Vec<DeferredSegment>,
    active_target: u64,
    active_routed: bool,
    active_begin: u32,
    active_starts_frame: bool,
    active_preserve_contents: bool,
    active_restore_state: bool,
    open_screen: u64,
    has_open_screen: bool,
    canvas_stack: Vec<u64>,
    ore_stream_offset: u32,
    pub has_ore_marker: bool,
    pub has_interleaved_ore: bool,
}
impl SessionRouting {
    pub fn new(
        buffer: SharedRenderCommandBuffer,
        canvases: Rc<RefCell<ForeignImageRegistry>>,
    ) -> Self {
        Self {
            buffer,
            canvases,
            content_canvases: HashMap::new(),
            canvas_clear: HashMap::new(),
            segments: Vec::new(),
            active_target: SCREEN_TARGET,
            active_routed: false,
            active_begin: 0,
            active_starts_frame: false,
            active_preserve_contents: false,
            active_restore_state: false,
            open_screen: 0,
            has_open_screen: false,
            canvas_stack: Vec::new(),
            ore_stream_offset: 0,
            has_ore_marker: false,
            has_interleaved_ore: false,
        }
    }
    fn stream_size(&self) -> u32 {
        self.buffer.lock().unwrap().command_bytes().len() as u32
    }
    fn reopen_unrouted_range(&mut self) {
        self.active_target = screen_target(self.open_screen);
        self.active_routed = self.has_open_screen;
        self.active_begin = self.stream_size();
    }
    // Only unroute this screen's draws. Resource creates and destroys retain
    // their bytes and replay from the whole stream.
    fn drop_screen_segments(&mut self, target: u64) {
        if self.active_routed && self.active_target == screen_target(target) {
            self.active_routed = false;
        }
        if self.has_open_screen && self.open_screen == target {
            self.has_open_screen = false;
        }
        self.segments.retain(|segment| {
            segment.target != SegmentTarget::Screen || segment.target_id != target
        });
    }
    fn close_active_range(&mut self) {
        if !self.active_routed {
            return;
        }
        if is_screen_target(self.active_target) {
            if self.stream_size() > self.active_begin {
                self.segments.push(DeferredSegment {
                    target: SegmentTarget::Screen,
                    target_id: screen_target_id(self.active_target),
                    begin: self.active_begin,
                    end: self.stream_size(),
                    starts_frame: false,
                    preserve_contents: false,
                    restore_state: false,
                });
            }
            return;
        }
        let id = self.active_target as u32;
        self.buffer.lock().unwrap().append(
            RenderCmd::CanvasContentEnd,
            &ResIdPod {
                id: id | CANVAS_HANDLE_FLAG,
            },
        );
        self.segments.push(DeferredSegment {
            target: SegmentTarget::Canvas,
            target_id: self.active_target,
            begin: self.active_begin,
            end: self.stream_size(),
            starts_frame: self.active_starts_frame,
            preserve_contents: self.active_preserve_contents,
            restore_state: self.active_restore_state,
        });
    }
    pub fn close_open_range(&mut self) {
        self.close_active_range();
        self.reopen_unrouted_range();
    }
    pub fn end_canvas_content(&mut self) {
        self.canvas_stack.pop();
        if let Some(&canvas) = self.canvas_stack.last() {
            self.route_to(canvas);
            return;
        }
        if self.has_open_screen {
            self.route_to(screen_target(self.open_screen));
            return;
        }
        self.close_active_range();
        self.reopen_unrouted_range();
    }
    pub fn register_canvas(&mut self, canvas: RenderCanvasHandle) -> u32 {
        let image = canvas.borrow().render_image();
        let id = self.canvases.borrow_mut().image_draw_id(image.as_ref()) & CANVAS_HANDLE_MASK;
        self.content_canvases.insert(id, canvas);
        id
    }
    pub fn begin_canvas_content(&mut self, canvas: RenderCanvasHandle, clear_color: u32) -> u32 {
        let id = self.register_canvas(canvas);
        assert!(
            !self.canvas_stack.contains(&u64::from(id)),
            "a canvas frame cannot open inside itself"
        );
        self.canvas_clear.insert(u64::from(id), clear_color);
        self.canvas_stack.push(u64::from(id));
        if self.active_routed && self.active_target == u64::from(id) {
            self.close_active_range();
            self.active_routed = false;
        }
        self.route_to(u64::from(id));
        self.active_starts_frame = true;
        self.active_preserve_contents = false;
        self.active_restore_state = false;
        id
    }
    pub fn resume_canvas_content(&mut self, canvas: RenderCanvasHandle) -> u32 {
        let id = self.register_canvas(canvas);
        assert!(
            !self.canvas_stack.contains(&u64::from(id)),
            "a canvas frame cannot resume inside itself"
        );
        self.canvas_stack.push(u64::from(id));
        if self.active_routed && self.active_target == u64::from(id) {
            self.close_active_range();
            self.active_routed = false;
        }
        self.route_to(u64::from(id));
        self.active_starts_frame = false;
        self.active_preserve_contents = true;
        self.active_restore_state = false;
        self.has_interleaved_ore = true;
        id
    }
    pub fn flush_interleaved_ore(&mut self, ore_stream_len: u32) {
        if ore_stream_len <= self.ore_stream_offset {
            return;
        }
        let reopen_canvas = if self.active_routed && !is_screen_target(self.active_target) {
            Some(self.active_target)
        } else {
            None
        };
        let was_open_screen = self.active_routed && is_screen_target(self.active_target);
        // When an inner canvas closed and auto-routed back to the outer canvas
        // (`!active_starts_frame && active_restore_state`), `PopFilter` /
        // `PopShaderEffect` immediately flushes ORE before drawing anything into
        // the resumed outer canvas. Skip emitting that dead bracket-only segment.
        let begin_cmd_len = 1u32.saturating_add(payload_size_of(RenderCmd::CanvasContentBegin) as u32);
        let skip_empty_resumed_canvas = reopen_canvas.is_some()
            && !self.active_starts_frame
            && self.active_restore_state
            && self.stream_size() <= self.active_begin.saturating_add(begin_cmd_len);
        if !skip_empty_resumed_canvas {
            self.close_active_range();
        }
        self.active_routed = false;
        if let Some(last) = self.segments.last_mut() {
            if last.target == SegmentTarget::Ore && last.end == self.ore_stream_offset {
                last.end = ore_stream_len;
            } else {
                self.segments.push(DeferredSegment {
                    target: SegmentTarget::Ore,
                    target_id: 0,
                    begin: self.ore_stream_offset,
                    end: ore_stream_len,
                    starts_frame: false,
                    preserve_contents: false,
                    restore_state: false,
                });
            }
        } else {
            self.segments.push(DeferredSegment {
                target: SegmentTarget::Ore,
                target_id: 0,
                begin: self.ore_stream_offset,
                end: ore_stream_len,
                starts_frame: false,
                preserve_contents: false,
                restore_state: false,
            });
        }
        self.ore_stream_offset = ore_stream_len;
        self.has_ore_marker = true;
        self.has_interleaved_ore = true;
        if let Some(canvas_id) = reopen_canvas {
            self.route_to(canvas_id);
            self.active_starts_frame = false;
            self.active_preserve_contents = true;
            self.active_restore_state = true;
        } else if was_open_screen {
            self.reopen_unrouted_range();
        }
    }
    /// Schedules an independent ORE producer slice `[self.ore_stream_offset .. ore_stream_len]`
    /// BEFORE the currently open offscreen canvas segment (merging adjacent
    /// independent slices into one pre-canvas ORE batch) so the open canvas is
    /// not split with a `preserve_contents` TBDR round-trip.
    ///
    /// Falls back to [`Self::flush_interleaved_ore`] if the currently open canvas
    /// already sampled or matches `output_canvas_id` (WAR/WAW) or if the ORE slice
    /// references the currently open canvas or `targetView` (RAW).
    pub fn hoist_independent_ore(
        &mut self,
        output_canvas_id: u32,
        ore_begin: Option<u32>,
        ore_stream_len: u32,
        ore_bytes: &[u8],
    ) {
        if ore_stream_len <= self.ore_stream_offset {
            return;
        }
        // Screen segments already replay after trailing ORE commands in Phase B.
        if !self.active_routed || is_screen_target(self.active_target) {
            return;
        }

        let slice_start = (self.ore_stream_offset as usize).min(ore_bytes.len());
        let slice_end = (ore_stream_len as usize).min(ore_bytes.len());
        let ore_slice = ore_bytes.get(slice_start..slice_end).unwrap_or(&[]);
        if ore_slice_references_canvas(ore_slice, self.active_target)
            || ore_slice_references_target_view(ore_slice)
        {
            self.flush_interleaved_ore(ore_stream_len);
            return;
        }

        let target_id = u64::from(output_canvas_id);
        let active_conflict = {
            let Ok(buf) = self.buffer.lock() else {
                self.flush_interleaved_ore(ore_stream_len);
                return;
            };
            let cmds = buf.command_bytes();
            let begin = (self.active_begin as usize).min(cmds.len());
            let active_cmds = cmds.get(begin..).unwrap_or(&[]);
            ore_slice_color_targets_conflict(ore_slice, target_id, self.active_target, active_cmds)
        };
        if active_conflict {
            self.flush_interleaved_ore(ore_stream_len);
            return;
        }

        // Case 1: Merge directly into an immediately preceding `SegmentTarget::Ore`
        // right before the still-open canvas segment.
        if let Some(last) = self.segments.last_mut() {
            if last.target == SegmentTarget::Ore && last.end == self.ore_stream_offset {
                last.end = ore_stream_len;
                self.ore_stream_offset = ore_stream_len;
                self.has_ore_marker = true;
                self.has_interleaved_ore = true;
                return;
            }
        }

        // Case 2: If the entire pending ORE range came purely from this independent
        // producer (`ore_begin == Some(self.ore_stream_offset)`), commute backward
        // past intervening non-conflicting `Canvas`/`Screen` segments to merge into
        // the most recent `SegmentTarget::Ore` (keeping ORE byte order monotonic).
        if ore_begin == Some(self.ore_stream_offset) {
            if let Some(prev_ore_idx) = self
                .segments
                .iter()
                .rposition(|seg| seg.target == SegmentTarget::Ore)
            {
                let prev_matches = self
                    .segments
                    .get(prev_ore_idx)
                    .is_some_and(|seg| seg.end == self.ore_stream_offset);
                if prev_matches {
                    let can_commute = if let Ok(buf) = self.buffer.lock() {
                        let cmds = buf.command_bytes();
                        let tail = self
                            .segments
                            .get(prev_ore_idx.saturating_add(1)..)
                            .unwrap_or(&[]);
                        tail.iter().all(|seg| {
                            if seg.target != SegmentTarget::Canvas {
                                return true;
                            }
                            if ore_slice_references_canvas(ore_slice, seg.target_id) {
                                return false;
                            }
                            let begin = (seg.begin as usize).min(cmds.len());
                            let end = (seg.end as usize).min(cmds.len());
                            let seg_cmds = cmds.get(begin..end).unwrap_or(&[]);
                            !ore_slice_color_targets_conflict(
                                ore_slice,
                                target_id,
                                seg.target_id,
                                seg_cmds,
                            )
                        })
                    } else {
                        false
                    };
                    if can_commute {
                        if let Some(prev_ore) = self.segments.get_mut(prev_ore_idx) {
                            prev_ore.end = ore_stream_len;
                            self.ore_stream_offset = ore_stream_len;
                            self.has_ore_marker = true;
                            self.has_interleaved_ore = true;
                            return;
                        }
                    }
                }
            }
        }

        // Case 3: Insert a new `SegmentTarget::Ore` immediately before the still-open
        // canvas segment; subsequent independent producers in this segment hit Case 1.
        self.segments.push(DeferredSegment {
            target: SegmentTarget::Ore,
            target_id: 0,
            begin: self.ore_stream_offset,
            end: ore_stream_len,
            starts_frame: false,
            preserve_contents: false,
            restore_state: false,
        });
        self.ore_stream_offset = ore_stream_len;
        self.has_ore_marker = true;
        self.has_interleaved_ore = true;
    }
    pub fn scheduler_segments(&self) -> Vec<DeferredSegment> {
        let mut all = self.segments.clone();
        if self.active_routed
            && is_screen_target(self.active_target)
            && self.stream_size() > self.active_begin
        {
            all.push(DeferredSegment {
                target: SegmentTarget::Screen,
                target_id: screen_target_id(self.active_target),
                begin: self.active_begin,
                end: self.stream_size(),
                starts_frame: false,
                preserve_contents: false,
                restore_state: false,
            });
        }
        all
    }
    pub fn reset_frame(&mut self) {
        self.canvases.borrow_mut().reset();
        self.content_canvases.clear();
        self.canvas_clear.clear();
        self.active_target = SCREEN_TARGET;
        self.active_routed = false;
        self.active_begin = 0;
        self.active_starts_frame = false;
        self.active_preserve_contents = false;
        self.active_restore_state = false;
        self.open_screen = 0;
        self.has_open_screen = false;
        self.canvas_stack.clear();
        self.ore_stream_offset = 0;
        self.has_ore_marker = false;
        self.has_interleaved_ore = false;
        self.segments.clear();
    }
}
impl DeferredRouteHost for SessionRouting {
    fn route_to(&mut self, target: u64) {
        if self.active_routed && target == self.active_target {
            return;
        }
        self.close_active_range();
        self.active_target = target;
        self.active_routed = true;
        self.active_begin = self.stream_size();
        if is_screen_target(target) {
            self.open_screen = screen_target_id(target);
            self.has_open_screen = true;
            return;
        }
        let clear_color = *self.canvas_clear.entry(target).or_default();
        self.buffer.lock().unwrap().append(
            RenderCmd::CanvasContentBegin,
            &CanvasContentPod {
                canvas_id: target as u32 | CANVAS_HANDLE_FLAG,
                clear_color,
            },
        );
        // Ordinary routing back to an outer canvas preserves dependency
        // scheduling on non-interleaved frames (`active_preserve_contents = false`),
        // while `active_restore_state = true` tells interleaved replay to restore
        // the interrupted canvas's renderer stack if an ORE split occurred.
        self.active_starts_frame = false;
        self.active_preserve_contents = false;
        self.active_restore_state = true;
    }
}

#[derive(Default)]
struct SessionTargets {
    next: u64,
    free: Vec<u64>,
    open: Vec<u64>,
}
#[derive(Clone)]
pub struct DeferredSession {
    canvas_retirer: std::sync::Arc<super::deferred_canvas::CanvasRetirer>,
    // Shared only by session handles, not renderers/resources. A clone keeps
    // the session alive; dropping the last handle sends the source notice.
    attachments: Rc<SessionAttachments>,
    pub factory: Rc<RefCell<DeferredFactory>>,
    pub ore_context: Rc<RefCell<DeferredOreContext>>,
    pub routing: Rc<RefCell<SessionRouting>>,
    render_context: Rc<RefCell<Option<PersistentFactoryContext>>>,
    pub(super) canvas_renderers:
        Rc<RefCell<U64SlotMap<(RendererOwner, RecorderShadow, DeferredRenderer)>>>,
    screen_renderers: Rc<RefCell<U64SlotMap<RendererOwner>>>,
    // The shadow of each retained screen recorder, reset at the frame
    // boundary. Held beside the owner because the owner is type-erased.
    screen_shadows: Rc<RefCell<U64SlotMap<RecorderShadow>>>,
    targets: Rc<RefCell<SessionTargets>>,
}
impl Drop for DeferredSession {
    fn drop(&mut self) {
        if Rc::strong_count(&self.attachments) != 1 {
            return;
        }
        // Release the registry borrow before callbacks, mirroring the source
        // move-out so a callback may detach without editing this walk.
        let attachments = std::mem::take(&mut *self.attachments.hosts.borrow_mut());
        for attachment in attachments {
            if let Some(attachment) = attachment.upgrade() {
                attachment.deferred_session_destroyed(self);
            }
        }
        self.canvas_retirer.close();
    }
}
impl DeferredSession {
    // Recording holds no device. Web can bind initially unknown caps later.
    pub fn with_caps(caps: ReplayCaps) -> Self {
        let factory = Rc::new(RefCell::new(DeferredFactory::new()));
        let canvases = Rc::new(RefCell::new(ForeignImageRegistry::default()));
        factory.borrow_mut().canvas_registry = Some(canvases.clone());
        let routing = Rc::new(RefCell::new(SessionRouting::new(
            factory.borrow().buffer.clone(),
            canvases.clone(),
        )));
        let ore = DeferredOreContext::new(caps);
        let mut out = Self {
            canvas_retirer: std::sync::Arc::new(super::deferred_canvas::CanvasRetirer::default()),
            attachments: Rc::new(SessionAttachments::default()),
            factory,
            ore_context: Rc::new(RefCell::new(ore)),
            routing,
            render_context: Rc::new(RefCell::new(None)),
            canvas_renderers: Rc::new(RefCell::new(U64SlotMap::new())),
            screen_renderers: Rc::new(RefCell::new(U64SlotMap::new())),
            screen_shadows: Rc::new(RefCell::new(U64SlotMap::new())),
            targets: Rc::new(RefCell::new(SessionTargets::default())),
        };
        out.wire_ore_canvases();
        out
    }
    pub fn attach(&self, attachment: Weak<dyn DeferredSessionAttachment>) {
        let mut attachments = self.attachments.hosts.borrow_mut();
        if !attachments.iter().any(|entry| entry.ptr_eq(&attachment)) {
            attachments.push(attachment);
        }
    }
    pub fn detach(&self, attachment: &Weak<dyn DeferredSessionAttachment>) {
        let mut attachments = self.attachments.hosts.borrow_mut();
        if let Some(index) = attachments
            .iter()
            .position(|entry| entry.ptr_eq(attachment))
        {
            attachments.remove(index);
        }
    }
    pub fn attachment_count(&self) -> usize {
        self.attachments.hosts.borrow().len()
    }
    pub fn bind_replay_caps(&mut self, caps: ReplayCaps) {
        self.ore_context.borrow_mut().bindCaps(caps);
    }
    pub fn bind_render_context(&mut self, real: Option<PersistentFactoryContext>) {
        *self.render_context.borrow_mut() = real;
    }
    pub fn command_buffer(&self) -> SharedRenderCommandBuffer {
        self.factory.borrow().buffer.clone()
    }
    pub fn canvases(&self) -> Rc<RefCell<ForeignImageRegistry>> {
        self.routing.borrow().canvases.clone()
    }
    pub fn make_screen_renderer(&self, target: u64) -> Box<dyn Renderer> {
        Box::new(DeferredRenderer::new(
            self.command_buffer(),
            Some(self.canvases()),
            Some(self.routing.clone()),
            screen_target(target),
        ))
    }
    pub fn screen_renderer(&self, target: u64) -> RendererOwner {
        self.command_buffer()
            .lock()
            .unwrap()
            .check_recording_thread();
        self.screen_renderers
            .borrow_mut()
            .get_or_insert_with(target, || {
                let renderer = DeferredRenderer::new(
                    self.command_buffer(),
                    Some(self.canvases()),
                    Some(self.routing.clone()),
                    screen_target(target),
                );
                self.screen_shadows
                    .borrow_mut()
                    .insert(target, renderer.shadow());
                Rc::new(RefCell::new(Box::new(renderer) as Box<dyn Renderer>))
            })
            .clone()
    }
    pub fn acquire_screen_target(&mut self) -> u64 {
        let mut targets = self.targets.borrow_mut();
        if let Some(id) = targets.free.pop() {
            return id;
        }
        let id = targets.next;
        targets.next = targets.next.wrapping_add(1);
        id
    }
    pub fn release_screen_target(&mut self, target: u64) {
        self.screen_renderers.borrow_mut().remove(&target);
        self.screen_shadows.borrow_mut().remove(&target);
        self.targets.borrow_mut().free.push(target);
    }
    pub fn attached_target_count(&self) -> usize {
        let targets = self.targets.borrow();
        targets.next as usize - targets.free.len()
    }
    pub fn begin_target_frame(&mut self, target: u64) {
        let mut targets = self.targets.borrow_mut();
        if !targets.open.contains(&target) {
            targets.open.push(target);
        }
    }
    pub fn end_target_frame(&mut self, target: u64) -> bool {
        let mut targets = self.targets.borrow_mut();
        if let Some(index) = targets.open.iter().position(|&id| id == target) {
            targets.open.remove(index);
        }
        targets.open.is_empty()
    }
    pub fn abandon_target_frame(&mut self, target: u64) {
        let mut targets = self.targets.borrow_mut();
        if let Some(index) = targets.open.iter().position(|&id| id == target) {
            targets.open.remove(index);
            self.routing.borrow_mut().drop_screen_segments(target);
        }
    }
    // A leaving host discards its draws even if it already finished recording
    // while another target still holds the session's frame window open.
    pub fn discard_target_frame(&mut self, target: u64) {
        let mut targets = self.targets.borrow_mut();
        if let Some(index) = targets.open.iter().position(|&id| id == target) {
            targets.open.remove(index);
        }
        self.routing.borrow_mut().drop_screen_segments(target);
    }
    pub fn abandon_open_target_frames(&mut self) {
        let mut targets = self.targets.borrow_mut();
        for &target in &targets.open {
            self.routing.borrow_mut().drop_screen_segments(target);
        }
        targets.open.clear();
    }
    pub fn open_target_count(&self) -> usize {
        self.targets.borrow().open.len()
    }
    pub fn close_open_range(&mut self) {
        self.routing.borrow_mut().close_open_range();
    }
    pub fn reset_frame(&mut self) {
        self.factory.borrow_mut().reset_frame();
        self.ore_context.borrow_mut().resetFrame();
        // Snapshot replay already took these; inline replay drops them here.
        drop(self.canvas_retirer.take());
        self.routing.borrow_mut().reset_frame();
        self.canvas_renderers.borrow_mut().clear();
        // Screen recorders are kept across frames (FFI hosts hold them), so
        // their shadow is ours to clear. Canvas recorders are rebuilt above
        // and start from the replay's start already.
        for shadow in self.screen_shadows.borrow().values() {
            reset_shadow(shadow);
        }
    }
    // Drain idle-session destroys without ending the frame. Return only the
    // newly appended tails; keep them in both streams for generation-safe replay.
    pub fn take_pending_destroys(&mut self) -> PendingDestroyBytes {
        let buffer = self.command_buffer();
        let ore_stream = self.ore_context.borrow().stream();
        let begin = buffer.lock().unwrap().command_bytes().len();
        let ore_begin = ore_stream.borrow().command_bytes().len();
        buffer.lock().unwrap().drain_destroys();
        self.ore_context.borrow_mut().drain_pending_destroys();
        // An idle session has no replay in flight to hand these to.
        drop(self.canvas_retirer.take());
        let commands = buffer.lock().unwrap().command_bytes()[begin..].to_vec();
        let ore_commands = ore_stream.borrow().command_bytes()[ore_begin..].to_vec();
        PendingDestroyBytes {
            commands,
            ore_commands,
        }
    }
    pub fn stream_bytes(&self) -> u64 {
        let buffer = self.command_buffer();
        let buffer = buffer.lock().unwrap();
        let ore = self.ore_context.borrow().stream();
        let ore = ore.borrow();
        (buffer.command_bytes().len()
            + buffer.blob_bytes().len()
            + ore.command_bytes().len()
            + ore.blob_bytes().len()) as u64
    }
    pub fn recorded_this_frame(&self) -> bool {
        self.routing.borrow().has_ore_marker
            || !self.command_buffer().lock().unwrap().empty()
            || !self.ore_context.borrow().stream().borrow().empty()
    }
    pub fn recorded_segments(&self) -> Vec<DeferredSegment> {
        self.routing.borrow().segments.clone()
    }
    pub fn scheduler_segments(&self) -> Vec<DeferredSegment> {
        self.routing.borrow().scheduler_segments()
    }
    pub fn record_ore_replay_marker(&mut self) {
        self.routing.borrow_mut().has_ore_marker = true;
    }
    pub fn content_canvas_at(&self, id: u32) -> Option<RenderCanvasHandle> {
        self.routing.borrow().content_canvases.get(&id).cloned()
    }
    pub fn canvas_image_at(&self, id: u32) -> Option<Rc<dyn RenderImage>> {
        self.canvases().borrow().image_at(id).cloned()
    }
    pub fn content_canvases(&self) -> HashMap<u32, RenderCanvasHandle> {
        self.routing.borrow().content_canvases.clone()
    }
    pub fn take_retired_canvas_backings(
        &self,
    ) -> Vec<super::deferred_canvas::RetiredCanvasBacking> {
        self.canvas_retirer.take()
    }
    fn wire_ore_canvases(&mut self) {
        let weak_routing = Rc::downgrade(&self.routing);
        self.ore_context
            .borrow_mut()
            .setCanvasIdProvider(Some(Box::new(move |canvas| {
                weak_routing
                    .upgrade()
                    .expect("live deferred session")
                    .borrow_mut()
                    .register_canvas(canvas)
            })));
        self.ore_context
            .borrow_mut()
            .setCanvasRegistry(Some(self.canvases()));
        self.factory
            .borrow()
            .buffer
            .lock()
            .unwrap()
            .bind_recording_thread();
    }
}
impl DeferredRouteHost for DeferredSession {
    fn route_to(&mut self, target: u64) {
        self.routing.borrow_mut().route_to(target);
    }
}
struct ScopedRenderer(RendererOwner);
impl Renderer for ScopedRenderer {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: LayerMaskMode,
    ) {
        self.0.borrow_mut().apply_layer_mask(mask, sampler, mode);
    }
    fn save(&mut self) {
        self.0.borrow_mut().save();
    }
    fn restore(&mut self) {
        self.0.borrow_mut().restore();
    }
    fn transform(&mut self, t: Mat2D) {
        self.0.borrow_mut().transform(t);
    }
    fn draw_path(&mut self, p: &dyn RenderPath, paint: &dyn RenderPaint) {
        self.0.borrow_mut().draw_path(p, paint);
    }
    fn clip_path(&mut self, p: &dyn RenderPath) {
        self.0.borrow_mut().clip_path(p);
    }
    fn clip_stroke(&mut self, p: &dyn RenderPath, params: &StrokeParams) {
        self.0.borrow_mut().clip_stroke(p, params);
    }
    fn draw_image(&mut self, i: Option<&dyn RenderImage>, s: ImageSampler, b: BlendMode, o: f32) {
        self.0.borrow_mut().draw_image(i, s, b, o);
    }
    fn draw_image_with_additiveness(
        &mut self,
        i: Option<&dyn RenderImage>,
        s: ImageSampler,
        b: BlendMode,
        o: f32,
        additiveness: f32,
    ) {
        self.0
            .borrow_mut()
            .draw_image_with_additiveness(i, s, b, o, additiveness);
    }
    fn draw_image_mesh(
        &mut self,
        i: Option<&dyn RenderImage>,
        s: ImageSampler,
        v: Option<&dyn RenderBuffer>,
        uv: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vc: u32,
        ic: u32,
        b: BlendMode,
        o: f32,
    ) {
        self.0
            .borrow_mut()
            .draw_image_mesh(i, s, v, uv, indices, vc, ic, b, o);
    }
    fn draw_image_mesh_instanced(
        &mut self,
        i: Option<&dyn RenderImage>,
        s: ImageSampler,
        v: Option<&dyn RenderBuffer>,
        uv: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vc: u32,
        ic: u32,
        instances: Option<&ImageMeshInstancesHandle>,
    ) {
        self.0
            .borrow_mut()
            .draw_image_mesh_instanced(i, s, v, uv, indices, vc, ic, instances);
    }
    fn draw_image_mesh_with_additiveness(
        &mut self,
        i: Option<&dyn RenderImage>,
        s: ImageSampler,
        v: Option<&dyn RenderBuffer>,
        uv: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vc: u32,
        ic: u32,
        b: BlendMode,
        o: f32,
        additiveness: f32,
    ) {
        self.0.borrow_mut().draw_image_mesh_with_additiveness(
            i,
            s,
            v,
            uv,
            indices,
            vc,
            ic,
            b,
            o,
            additiveness,
        );
    }
    fn modulate_opacity(&mut self, o: f32) {
        self.0.borrow_mut().modulate_opacity(o);
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        self.0.borrow_mut().modulate_color(color, replace);
    }
    fn current_transform(&self) -> Option<Mat2D> {
        self.0.borrow().current_transform()
    }
    fn current_modulated_opacity(&self) -> Option<f32> {
        self.0.borrow().current_modulated_opacity()
    }
}
impl DeferredCanvasHost for DeferredSession {
    fn supports_layer_mask(&self) -> bool {
        self.render_context
            .borrow()
            .as_ref()
            .is_none_or(|context| context.supports_layer_mask())
    }
    // Replay allocates on the bound context, so its limit is a canvas's. An
    // unbound session makes no canvas.
    fn max_canvas_dim(&self) -> u32 {
        self.render_context
            .borrow()
            .as_ref()
            .map_or(GUARANTEED_TEXTURE_SIZE, |context| {
                context.max_texture_size()
            })
    }
    // Recording: the stream only names the canvas, and whoever replays
    // resolves it against its own device.
    fn content_canvas_image(&mut self, canvas: &RenderCanvasHandle) -> Option<Rc<dyn RenderImage>> {
        Some(canvas.borrow().render_image())
    }
    // The canvas needs no pixels here; whoever replays allocates them on the
    // context it replays against, so this only mints the identity the stream
    // refers to.
    fn make_content_canvas(&mut self, width: u32, height: u32) -> Option<RenderCanvasHandle> {
        self.render_context.borrow().as_ref()?;
        #[cfg(any(
            feature = "native-vulkan-experimental",
            feature = "renderer-vulkan",
            feature = "renderer-webgpu",
            feature = "renderer-webgl2",
            feature = "renderer-metal"
        ))]
        {
            let canvas = crate::exact_source_adapter::ExactSourceRenderCanvas::new_deferred(
                self.canvas_retirer.clone(),
                width,
                height,
            );
            Some(Rc::new(RefCell::new(Box::new(canvas))))
        }
        #[cfg(not(any(
            feature = "native-vulkan-experimental",
            feature = "renderer-vulkan",
            feature = "renderer-webgpu",
            feature = "renderer-webgl2",
            feature = "renderer-metal"
        )))]
        {
            let _ = (width, height);
            None
        }
    }
    fn begin_canvas_content(
        &mut self,
        canvas: RenderCanvasHandle,
        clear_color: ColorInt,
    ) -> Option<Box<dyn Renderer>> {
        let id = self
            .routing
            .borrow_mut()
            .begin_canvas_content(canvas, clear_color);
        let (renderer, shadow, controller) = self
            .canvas_renderers
            .borrow_mut()
            .get_or_insert_with(u64::from(id), || {
                let renderer = DeferredRenderer::new(
                    self.command_buffer(),
                    Some(self.canvases()),
                    Some(self.routing.clone()),
                    u64::from(id),
                );
                let shadow = renderer.shadow();
                let controller = renderer.clone();
                (
                    Rc::new(RefCell::new(Box::new(renderer) as Box<dyn Renderer>)),
                    shadow,
                    controller,
                )
            })
            .clone();
        // A new frame starts at identity and a scope of 1; resuming a nested
        // range does not.
        reset_shadow(&shadow);
        controller.begin_content();
        Some(Box::new(ScopedRenderer(renderer)))
    }
    fn end_canvas_content(&mut self, canvas: &RenderCanvasHandle) {
        let image = canvas.borrow().render_image();
        let id = self.canvases().borrow_mut().image_draw_id(image.as_ref()) & CANVAS_HANDLE_MASK;
        let controller = self
            .canvas_renderers
            .borrow()
            .get(&u64::from(id))
            .map(|(_, _, controller)| controller.clone());
        if let Some(mut controller) = controller {
            controller.end_content();
        }
        self.routing.borrow_mut().end_canvas_content();
    }
    fn supports_interleaved_ore(&self) -> bool {
        true
    }
    fn resume_canvas_content(&mut self, canvas: RenderCanvasHandle) -> Option<Box<dyn Renderer>> {
        let id = self.routing.borrow_mut().resume_canvas_content(canvas);
        let (renderer, shadow, controller) = self
            .canvas_renderers
            .borrow_mut()
            .get_or_insert_with(u64::from(id), || {
                let renderer = DeferredRenderer::new(
                    self.command_buffer(),
                    Some(self.canvases()),
                    Some(self.routing.clone()),
                    u64::from(id),
                );
                let shadow = renderer.shadow();
                let controller = renderer.clone();
                (
                    Rc::new(RefCell::new(Box::new(renderer) as Box<dyn Renderer>)),
                    shadow,
                    controller,
                )
            })
            .clone();
        reset_shadow(&shadow);
        controller.begin_content();
        Some(Box::new(ScopedRenderer(renderer)))
    }
    fn flush_interleaved_ore(&mut self) {
        let ore_len = self
            .ore_context
            .borrow()
            .stream()
            .borrow()
            .command_bytes()
            .len() as u32;
        self.routing.borrow_mut().flush_interleaved_ore(ore_len);
    }
    fn begin_independent_ore(&self) -> Option<u32> {
        let ore_len = self
            .ore_context
            .borrow()
            .stream()
            .borrow()
            .command_bytes()
            .len() as u32;
        Some(ore_len)
    }
    fn hoist_independent_ore(
        &mut self,
        output_canvas: &RenderCanvasHandle,
        ore_begin: Option<u32>,
    ) {
        let output_canvas_id = self
            .routing
            .borrow_mut()
            .register_canvas(output_canvas.clone());
        let ore_stream = self.ore_context.borrow().stream();
        let ore_stream = ore_stream.borrow();
        let ore_bytes = ore_stream.command_bytes();
        let ore_len = ore_bytes.len() as u32;
        self.routing.borrow_mut().hoist_independent_ore(
            output_canvas_id,
            ore_begin,
            ore_len,
            ore_bytes,
        );
    }
}

pub(super) fn segment_samples_canvas(bytes: &[u8], canvas_id: u64) -> bool {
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
        let Some(payload) = bytes.get(payload_start..end) else {
            break;
        };
        if matches!(
            cmd,
            RenderCmd::DrawImage
                | RenderCmd::DrawImageMesh
                | RenderCmd::DrawImageMeshInstanced
                | RenderCmd::ApplyLayerMask
                | RenderCmd::CanvasSample
        ) {
            let handle = super::canvas_schedule::drawn_image_handle(payload);
            if handle != INVALID_RENDER_HANDLE
                && (handle & CANVAS_HANDLE_FLAG) != 0
                && u64::from(handle & CANVAS_HANDLE_MASK) == canvas_id
            {
                return true;
            }
        }
        pos = end;
    }
    false
}

fn ore_slice_color_targets_conflict(
    ore_slice: &[u8],
    primary_target_id: u64,
    seg_target_id: u64,
    seg_cmds: &[u8],
) -> bool {
    if seg_target_id == primary_target_id || segment_samples_canvas(seg_cmds, primary_target_id) {
        return true;
    }
    let mut reader = OreCommandReader::new(ore_slice, &[]);
    while let Some(kind) = reader.next::<CommandType>() {
        if kind == CommandType::wrapCanvasView {
            let pod: WrapCanvasViewPOD = reader.read();
            if pod.mode == WrapCanvasViewMode::colorView as u32 {
                let id = u64::from(pod.canvasId);
                if id != primary_target_id
                    && (seg_target_id == id || segment_samples_canvas(seg_cmds, id))
                {
                    return true;
                }
            }
        } else {
            reader.skip(ore_payload_size_of(kind));
        }
    }
    false
}

pub(super) fn wrap_pod_matches_canvas(pod: &WrapCanvasViewPOD, canvas_id: u64) -> bool {
    if pod.mode == WrapCanvasViewMode::targetView as u32 {
        return false;
    }
    if pod.mode == WrapCanvasViewMode::imageView as u32 {
        (pod.canvasId & CANVAS_HANDLE_FLAG) != 0
            && u64::from(pod.canvasId & CANVAS_HANDLE_MASK) == canvas_id
    } else {
        u64::from(pod.canvasId) == canvas_id
    }
}

pub(super) fn ore_slice_references_canvas(ore_slice: &[u8], canvas_id: u64) -> bool {
    let mut reader = OreCommandReader::new(ore_slice, &[]);
    while let Some(kind) = reader.next::<CommandType>() {
        if kind == CommandType::wrapCanvasView {
            let pod: WrapCanvasViewPOD = reader.read();
            if wrap_pod_matches_canvas(&pod, canvas_id) {
                return true;
            }
        } else {
            reader.skip(ore_payload_size_of(kind));
        }
    }
    false
}

fn ore_slice_references_target_view(ore_slice: &[u8]) -> bool {
    let mut reader = OreCommandReader::new(ore_slice, &[]);
    while let Some(kind) = reader.next::<CommandType>() {
        if kind == CommandType::wrapCanvasView {
            let pod: WrapCanvasViewPOD = reader.read();
            if pod.mode == WrapCanvasViewMode::targetView as u32 {
                return true;
            }
        } else {
            reader.skip(ore_payload_size_of(kind));
        }
    }
    false
}
impl Factory for DeferredSession {
    fn supports_layer_mask(&self) -> bool {
        DeferredCanvasHost::supports_layer_mask(self)
    }
    fn render_frame_id(&self) -> Option<u64> {
        self.factory
            .try_borrow()
            .ok()
            .and_then(|factory| factory.render_frame_id())
    }
    fn ore(&mut self) -> Option<OreContextHandle> {
        Some(self.ore_context.clone())
    }
    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        self.render_context.borrow().clone()
    }
    fn deferred_canvas_host(&mut self) -> Option<DeferredCanvasHostHandle> {
        Some(Rc::new(RefCell::new(self.clone())))
    }
    fn make_deferred_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        #[cfg(any(
            feature = "native-vulkan-experimental",
            feature = "renderer-vulkan",
            feature = "renderer-webgpu",
            feature = "renderer-webgl2",
            feature = "renderer-metal"
        ))]
        {
            if self.render_context.borrow().is_none() {
                return Err(RenderCanvasError::unsupported());
            }
            let canvas = crate::exact_source_adapter::ExactSourceRenderCanvas::new_deferred(
                self.canvas_retirer.clone(),
                width,
                height,
            );
            Ok(Box::new(canvas))
        }
        #[cfg(not(any(
            feature = "native-vulkan-experimental",
            feature = "renderer-vulkan",
            feature = "renderer-webgpu",
            feature = "renderer-webgl2",
            feature = "renderer-metal"
        )))]
        {
            let _ = (width, height);
            Err(RenderCanvasError::unsupported())
        }
    }
    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        profile_for_target(self.ore_context.borrow().shaderTarget())
    }
    fn make_gpu_canvas_shader(
        &mut self,
        shader: &GpuCanvasShader,
    ) -> Result<std::sync::Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.make_gpu_canvas_shader_artifact(&GpuCanvasShaderArtifact::WebGpu(shader.clone()))
    }
    fn make_gpu_canvas_shader_artifact(
        &mut self,
        artifact: &GpuCanvasShaderArtifact,
    ) -> Result<std::sync::Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        let profile = self.gpu_canvas_shader_profile();
        // Only the recording context creates these modules. A bound real
        // device supplies capabilities/target, never eager driver creation.
        let occurrence = ExactGpuCanvasShaderOccurrence::compile(
            &mut *self.ore_context.borrow_mut(),
            profile,
            artifact,
            self.ore_context.clone(),
        )?;
        #[allow(clippy::arc_with_non_send_sync)]
        Ok(std::sync::Arc::new(occurrence))
    }
    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &std::sync::Arc<dyn RenderGpuCanvasShader>,
    ) -> Result<std::sync::Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        let prepared = prepared
            .as_any()
            .downcast_ref::<ExactGpuCanvasShaderOccurrence>()
            .ok_or_else(|| GpuCanvasError::new("prepared shader belongs to another renderer"))?;
        let anchor: Rc<dyn std::any::Any> = self.ore_context.clone();
        if !Rc::ptr_eq(&prepared.execution_anchor, &anchor) {
            return Err(GpuCanvasError::new(
                "prepared shader belongs to another recording context",
            ));
        }
        self.make_gpu_canvas_shader_artifact(&prepared.artifact)
    }
    fn make_image_mesh_instances(&mut self, count: usize) -> ImageMeshInstancesHandle {
        self.factory.borrow_mut().make_image_mesh_instances(count)
    }
    fn make_render_buffer(
        &mut self,
        t: RenderBufferType,
        f: RenderBufferFlags,
        size: usize,
    ) -> Box<dyn RenderBuffer> {
        self.factory.borrow_mut().make_render_buffer(t, f, size)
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
        self.factory
            .borrow_mut()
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
        self.factory
            .borrow_mut()
            .make_radial_gradient(cx, cy, radius, colors, stops)
    }
    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.factory
            .borrow_mut()
            .make_angular_gradient(colors, stops)
    }
    fn make_render_path(&mut self, path: RawPath, rule: FillRule) -> Box<dyn RenderPath> {
        self.factory.borrow_mut().make_render_path(path, rule)
    }
    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        self.factory.borrow_mut().make_empty_render_path()
    }
    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        self.factory.borrow_mut().make_render_paint()
    }
    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.factory.borrow_mut().decode_image(data)
    }
}
