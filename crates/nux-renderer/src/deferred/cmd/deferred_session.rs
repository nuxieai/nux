//! renderer/cmd/deferred_session.hpp through 7fb595be.
//! Supported Rust roots retain the scripting/ORE/canvas recorder branch.
//! The upstream no-ORE Canvas2D build is not a product configuration here.
use super::render_replay::RendererOwner;
use super::{
    deferred_render_factory::*, deferred_render_resource::SharedRenderCommandBuffer,
    foreign_image_registry::ForeignImageRegistry, image_decode_pool::PredecodeSnapshot,
    render_commands::*, render_handle::*,
};
use crate::authored_ore_shader::{ExactGpuCanvasShaderOccurrence, profile_for_target};
use crate::deferred::ore::ore_deferred_context::DeferredOreContext;
use nux_ore_metal::cmd::command_stream::WirePod;
use nux_ore_metal::context::ContextApi;
pub use nux_ore_metal::context::ReplayCaps;
use nux_ore_metal::ore_cmd::{
    ore_command_buffer::{OreCommandReader, SharedOreCommandBuffer},
    ore_commands::{
        BeginRenderPassCmd, CommandType, DestroyResourcePOD, MakeResourcePOD, SetBindGroupCmd,
        WrapCanvasViewMode, WrapCanvasViewPOD, ore_payload_size_of,
    },
    ore_handle::{INVALID_HANDLE, REAL_RESOURCE_FLAG},
    ore_resource_commands::{BindGroupDescPOD, TexEntryPOD, TextureViewDescPOD},
};
use nux_ore_metal::types::LoadOp;
use nux_render_api::*;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::{Rc, Weak},
    sync::Arc,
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
    ore_stream: SharedOreCommandBuffer,
    ore_context: Weak<RefCell<DeferredOreContext>>,
    pub content_canvases: HashMap<u32, RenderCanvasHandle>,
    canvas_clear: HashMap<u64, u32>,
    pub segments: Vec<DeferredSegment>,
    /// Index of the most recently pushed `SegmentTarget::Ore` in `segments`.
    last_ore_segment_idx: Option<usize>,
    /// Stable `image_identity` of every closed `SegmentTarget::Canvas` pushed
    /// after `last_ore_segment_idx` (cleared whenever a new ORE segment pushes).
    canvases_written_since_last_ore: HashSet<usize>,
    /// Per-frame canvas IDs sampled by any closed `SegmentTarget::Canvas`
    /// pushed after `last_ore_segment_idx`.
    canvases_sampled_since_last_ore: HashSet<u64>,
    /// Set if a closed canvas after `last_ore_segment_idx` had no image identity.
    unknown_canvas_since_last_ore: bool,
    active_target: u64,
    active_routed: bool,
    active_begin: u32,
    /// ORE byte offset when the active canvas/screen segment opened, or `None`
    /// if an enclosing ORE render pass was open (whose bytes `hoistNestedRenderPass`
    /// may rearrange).
    active_ore_start: Option<u32>,
    active_sampled_canvases: HashSet<u64>,
    active_scanned_offset: u32,
    active_starts_frame: bool,
    active_preserve_contents: bool,
    active_restore_state: bool,
    open_screen: u64,
    has_open_screen: bool,
    canvas_stack: Vec<u64>,
    ore_stream_offset: u32,
    /// Persistent across frames (cleared only when ORE resources are destroyed):
    /// tracks live wrapped canvas views and bind groups retaining canvas views.
    ore_tracker: OreCanvasTracker,
    /// Byte offset in the current frame's `ore_stream` already folded into
    /// `ore_tracker` (reset to 0 at each frame boundary after tail sync).
    ore_tracked_offset: usize,
    pub has_ore_marker: bool,
    pub has_interleaved_ore: bool,
}
impl SessionRouting {
    pub fn new(
        buffer: SharedRenderCommandBuffer,
        canvases: Rc<RefCell<ForeignImageRegistry>>,
        ore_stream: SharedOreCommandBuffer,
        ore_context: Weak<RefCell<DeferredOreContext>>,
    ) -> Self {
        Self {
            buffer,
            canvases,
            ore_stream,
            ore_context,
            content_canvases: HashMap::new(),
            canvas_clear: HashMap::new(),
            segments: Vec::new(),
            last_ore_segment_idx: None,
            canvases_written_since_last_ore: HashSet::new(),
            canvases_sampled_since_last_ore: HashSet::new(),
            unknown_canvas_since_last_ore: false,
            active_target: SCREEN_TARGET,
            active_routed: false,
            active_begin: 0,
            active_ore_start: Some(0),
            active_sampled_canvases: HashSet::new(),
            active_scanned_offset: 0,
            active_starts_frame: false,
            active_preserve_contents: false,
            active_restore_state: false,
            open_screen: 0,
            has_open_screen: false,
            canvas_stack: Vec::new(),
            ore_stream_offset: 0,
            ore_tracker: OreCanvasTracker::default(),
            ore_tracked_offset: 0,
            has_ore_marker: false,
            has_interleaved_ore: false,
        }
    }
    pub fn ore_stream_offset(&self) -> u32 {
        self.ore_stream_offset
    }
    fn stream_size(&self) -> u32 {
        self.buffer.lock().unwrap().command_bytes().len() as u32
    }
    fn current_ore_boundary(&self) -> Option<u32> {
        let open_pass = self.ore_context.upgrade().is_none_or(|ore| {
            ore.try_borrow()
                .map_or(true, |ctx| ctx.hasOpenRenderPasses())
        });
        if open_pass {
            None
        } else {
            Some(self.ore_stream.borrow().command_bytes().len() as u32)
        }
    }
    fn push_segment(&mut self, segment: DeferredSegment, sampled: HashSet<u64>) {
        let idx = self.segments.len();
        match segment.target {
            SegmentTarget::Ore => {
                self.last_ore_segment_idx = Some(idx);
                self.canvases_written_since_last_ore.clear();
                self.canvases_sampled_since_last_ore.clear();
                self.unknown_canvas_since_last_ore = false;
            }
            SegmentTarget::Canvas => {
                if self.last_ore_segment_idx.is_some() {
                    let img_id = self
                        .canvases
                        .borrow()
                        .image_at(segment.target_id as u32)
                        .map(|img| img.image_identity());
                    if let Some(id) = img_id {
                        self.canvases_written_since_last_ore.insert(id);
                    } else {
                        self.unknown_canvas_since_last_ore = true;
                    }
                    self.canvases_sampled_since_last_ore.extend(sampled);
                }
            }
            SegmentTarget::Screen => {}
        }
        self.segments.push(segment);
    }
    fn scan_active_sampled_canvases(&mut self) -> bool {
        let Ok(buf) = self.buffer.lock() else {
            return false;
        };
        let cmds = buf.command_bytes();
        let start = (self.active_scanned_offset as usize).min(cmds.len());
        let tail = cmds.get(start..).unwrap_or(&[]);
        collect_sampled_canvases(tail, &mut self.active_sampled_canvases);
        self.active_scanned_offset = cmds.len() as u32;
        true
    }
    fn reopen_unrouted_range(&mut self) {
        self.active_target = screen_target(self.open_screen);
        self.active_routed = self.has_open_screen;
        self.active_begin = self.stream_size();
        self.active_ore_start = self.current_ore_boundary();
        self.active_sampled_canvases.clear();
        self.active_scanned_offset = self.active_begin;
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
        let mut idx = 0usize;
        while idx < self.segments.len() {
            let remove = self
                .segments
                .get(idx)
                .is_some_and(|s| s.target == SegmentTarget::Screen && s.target_id == target);
            if remove {
                self.segments.remove(idx);
                if let Some(last_ore) = self.last_ore_segment_idx.as_mut() {
                    if idx < *last_ore {
                        *last_ore = last_ore.saturating_sub(1);
                    }
                }
            } else {
                idx = idx.saturating_add(1);
            }
        }
    }
    fn close_active_range(&mut self) {
        if !self.active_routed {
            return;
        }
        if is_screen_target(self.active_target) {
            if self.stream_size() > self.active_begin {
                self.push_segment(
                    DeferredSegment {
                        target: SegmentTarget::Screen,
                        target_id: screen_target_id(self.active_target),
                        begin: self.active_begin,
                        end: self.stream_size(),
                        starts_frame: false,
                        preserve_contents: false,
                        restore_state: false,
                    },
                    HashSet::new(),
                );
            }
            return;
        }
        let _ = self.scan_active_sampled_canvases();
        let sampled = std::mem::take(&mut self.active_sampled_canvases);
        let id = self.active_target as u32;
        self.buffer.lock().unwrap().append(
            RenderCmd::CanvasContentEnd,
            &ResIdPod {
                id: id | CANVAS_HANDLE_FLAG,
            },
        );
        self.push_segment(
            DeferredSegment {
                target: SegmentTarget::Canvas,
                target_id: self.active_target,
                begin: self.active_begin,
                end: self.stream_size(),
                starts_frame: self.active_starts_frame,
                preserve_contents: self.active_preserve_contents,
                restore_state: self.active_restore_state,
            },
            sampled,
        );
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
    pub fn is_recording_canvas_content(&self) -> bool {
        !self.canvas_stack.is_empty()
            || (self.active_routed && !is_screen_target(self.active_target))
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
                self.push_segment(
                    DeferredSegment {
                        target: SegmentTarget::Ore,
                        target_id: 0,
                        begin: self.ore_stream_offset,
                        end: ore_stream_len,
                        starts_frame: false,
                        preserve_contents: false,
                        restore_state: false,
                    },
                    HashSet::new(),
                );
            }
        } else {
            self.push_segment(
                DeferredSegment {
                    target: SegmentTarget::Ore,
                    target_id: 0,
                    begin: self.ore_stream_offset,
                    end: ore_stream_len,
                    starts_frame: false,
                    preserve_contents: false,
                    restore_state: false,
                },
                HashSet::new(),
            );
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
    /// Advances the persistent cross-frame ORE dependency tracker through any
    /// remaining commands of the current frame BEFORE `ForeignImageRegistry` and
    /// `ore_stream` are cleared at the frame boundary.
    pub fn sync_ore_tracker_before_reset(&mut self, ore_bytes: &[u8], ore_blobs: &[u8]) {
        let start = self.ore_tracked_offset.min(ore_bytes.len());
        if start < ore_bytes.len() {
            let tail = ore_bytes.get(start..).unwrap_or(&[]);
            let canvases = self.canvases.borrow();
            self.ore_tracker.advance_slice(tail, ore_blobs, &mut |id| {
                canvases.image_at(id).map(|img| img.image_identity())
            });
            self.ore_tracked_offset = ore_bytes.len();
        }
    }
    /// Schedules an independent ORE producer slice `[self.ore_stream_offset .. ore_stream_len]`
    /// BEFORE the currently open offscreen canvas segment (merging adjacent
    /// independent slices into one pre-canvas ORE batch) so the open canvas is
    /// not split with a `preserve_contents` TBDR round-trip.
    ///
    /// Falls back to [`Self::flush_interleaved_ore`] if:
    /// - unrelated mid-canvas ORE commands sit between the active canvas's start
    ///   and `ore_begin`,
    /// - the producer reads or writes the currently open canvas (RAW/WAW,
    ///   including via retained views or retained bind groups),
    /// - the currently open canvas already sampled any canvas written by the
    ///   producer (WAR), or
    /// - the producer references `targetView` or an unresolved canvas handle.
    pub fn hoist_independent_ore(
        &mut self,
        output_canvas_id: u32,
        ore_begin: Option<u32>,
        ore_stream_len: u32,
        ore_bytes: &[u8],
        ore_blobs: &[u8],
    ) {
        if ore_stream_len <= self.ore_stream_offset {
            return;
        }
        // Screen segments already replay after trailing ORE commands in Phase B,
        // EXCEPT when an offscreen canvas is still open on `canvas_stack` (e.g.
        // a retained screen renderer temporarily switched routing to Screen and
        // the open canvas renderer will route back to that canvas before Phase B).
        if !self.active_routed || is_screen_target(self.active_target) {
            if !self.canvas_stack.is_empty() {
                self.flush_interleaved_ore(ore_stream_len);
            }
            return;
        }

        let (Some(producer_begin), Some(active_ore_start)) = (ore_begin, self.active_ore_start)
        else {
            self.flush_interleaved_ore(ore_stream_len);
            return;
        };
        if producer_begin < self.ore_stream_offset || producer_begin > ore_stream_len {
            self.flush_interleaved_ore(ore_stream_len);
            return;
        }

        // Any ORE bytes recorded AFTER the active canvas segment opened and
        // BEFORE `producer_begin` belong to an unrelated unflushed pass inside
        // this open canvas. Only pure `destroyResource` commands in that gap
        // are safe to carry ahead of the open canvas.
        let mid_canvas_start = active_ore_start.max(self.ore_stream_offset);
        if producer_begin > mid_canvas_start {
            let gap_start = (mid_canvas_start as usize).min(ore_bytes.len());
            let gap_end = (producer_begin as usize).min(ore_bytes.len());
            let gap = ore_bytes.get(gap_start..gap_end).unwrap_or(&[]);
            if !ore_slice_is_only_destroys(gap) {
                self.flush_interleaved_ore(ore_stream_len);
                return;
            }
        }

        let slice_start = (self.ore_stream_offset as usize).min(ore_bytes.len());
        let slice_end = (ore_stream_len as usize).min(ore_bytes.len());

        // Fold any already-committed ORE commands prior to `slice_start` so
        // `ore_tracker` reflects every live view and bind group before this slice.
        if self.ore_tracked_offset < slice_start {
            let prior = ore_bytes
                .get(self.ore_tracked_offset..slice_start)
                .unwrap_or(&[]);
            let canvases = self.canvases.borrow();
            self.ore_tracker.advance_slice(prior, ore_blobs, &mut |id| {
                canvases.image_at(id).map(|img| img.image_identity())
            });
            self.ore_tracked_offset = slice_start;
        } else if self.ore_tracked_offset > slice_start {
            // Unexpected non-monotonic tracking state: fall back safely.
            self.flush_interleaved_ore(ore_stream_len);
            return;
        }

        // Scan the ENTIRE pending range `[slice_start .. slice_end]` being
        // scheduled before the active canvas (including any pre-canvas prefix
        // `[ore_stream_offset .. producer_begin]`) so all direct, retained, and
        // imported dependencies of the whole hoisted slice are verified against
        // the active canvas.
        let mut deps = {
            let slice = ore_bytes.get(slice_start..slice_end).unwrap_or(&[]);
            let canvases = self.canvases.borrow();
            self.ore_tracker.scan_slice(slice, ore_blobs, &mut |id| {
                canvases.image_at(id).map(|img| img.image_identity())
            })
        };
        self.ore_tracked_offset = slice_end;

        let primary_img_id = self
            .canvases
            .borrow()
            .image_at(output_canvas_id)
            .map(|img| img.image_identity());
        let active_img_id = self
            .canvases
            .borrow()
            .image_at(self.active_target as u32)
            .map(|img| img.image_identity());
        let (Some(primary_img_id), Some(active_img_id)) = (primary_img_id, active_img_id) else {
            self.flush_interleaved_ore(ore_stream_len);
            return;
        };
        deps.written_canvases.insert(primary_img_id);

        if deps.has_unknown_dep || deps.touches_target_view {
            self.flush_interleaved_ore(ore_stream_len);
            return;
        }

        if !self.scan_active_sampled_canvases() {
            self.flush_interleaved_ore(ore_stream_len);
            return;
        }

        let active_conflict = {
            let canvases = self.canvases.borrow();
            deps.read_canvases.contains(&active_img_id)
                || deps.written_canvases.contains(&active_img_id)
                || deps.written_canvases.iter().any(|&w_img| {
                    canvases
                        .id_for_identity(w_img)
                        .is_some_and(|cid| self.active_sampled_canvases.contains(&u64::from(cid)))
                })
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

        // Case 2: If `[ore_stream_offset .. producer_begin]` contains no non-destroy
        // commands (so the entire pending ORE range is purely this producer plus
        // optional destroys), commute backward past intervening non-conflicting
        // `Canvas`/`Screen` segments to merge into the most recent `SegmentTarget::Ore`
        // (keeping ORE byte order strictly monotonic).
        let can_cross_prior_canvases = producer_begin == self.ore_stream_offset || {
            let p0 = (self.ore_stream_offset as usize).min(ore_bytes.len());
            let p1 = (producer_begin as usize).min(ore_bytes.len());
            ore_slice_is_only_destroys(ore_bytes.get(p0..p1).unwrap_or(&[]))
        };
        if can_cross_prior_canvases {
            if let Some(prev_ore_idx) = self.last_ore_segment_idx {
                let prev_matches = !self.unknown_canvas_since_last_ore
                    && self
                        .segments
                        .get(prev_ore_idx)
                        .is_some_and(|seg| {
                            seg.target == SegmentTarget::Ore
                                && seg.end == self.ore_stream_offset
                        });
                if prev_matches {
                    let can_commute = {
                        let canvases = self.canvases.borrow();
                        let reads_clear = deps
                            .read_canvases
                            .iter()
                            .all(|id| !self.canvases_written_since_last_ore.contains(id));
                        let writes_clear = deps.written_canvases.iter().all(|&w_img| {
                            !self.canvases_written_since_last_ore.contains(&w_img)
                                && !canvases.id_for_identity(w_img).is_some_and(|cid| {
                                    self.canvases_sampled_since_last_ore
                                        .contains(&u64::from(cid))
                                })
                        });
                        reads_clear && writes_clear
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
        self.push_segment(
            DeferredSegment {
                target: SegmentTarget::Ore,
                target_id: 0,
                begin: self.ore_stream_offset,
                end: ore_stream_len,
                starts_frame: false,
                preserve_contents: false,
                restore_state: false,
            },
            HashSet::new(),
        );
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
        self.active_ore_start = Some(0);
        self.active_sampled_canvases.clear();
        self.active_scanned_offset = 0;
        self.active_starts_frame = false;
        self.active_preserve_contents = false;
        self.active_restore_state = false;
        self.open_screen = 0;
        self.has_open_screen = false;
        self.canvas_stack.clear();
        self.ore_stream_offset = 0;
        self.ore_tracked_offset = 0;
        self.has_ore_marker = false;
        self.has_interleaved_ore = false;
        self.segments.clear();
        self.last_ore_segment_idx = None;
        self.canvases_written_since_last_ore.clear();
        self.canvases_sampled_since_last_ore.clear();
        self.unknown_canvas_since_last_ore = false;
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
        self.active_ore_start = self.current_ore_boundary();
        self.active_sampled_canvases.clear();
        self.active_scanned_offset = self.active_begin;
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
    // Owned exclusively by session handles (never retained screen renderers)
    // so dropping the last `DeferredSession` immediately retires the session's
    // recording lease while preserving guards cloned into live snapshots.
    frame_commit_guard: Rc<RefCell<DeferredFrameProducerGuard>>,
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
        self.frame_commit_guard.borrow().retire();
    }
}
impl DeferredSession {
    // Recording holds no device. Web can bind initially unknown caps later.
    pub fn with_caps(caps: ReplayCaps) -> Self {
        let factory = Rc::new(RefCell::new(DeferredFactory::new()));
        let canvases = Rc::new(RefCell::new(ForeignImageRegistry::default()));
        factory.borrow_mut().canvas_registry = Some(canvases.clone());
        let ore = Rc::new(RefCell::new(DeferredOreContext::new(caps)));
        let routing = Rc::new(RefCell::new(SessionRouting::new(
            factory.borrow().buffer.clone(),
            canvases.clone(),
            ore.borrow().stream(),
            Rc::downgrade(&ore),
        )));
        let mut out = Self {
            canvas_retirer: std::sync::Arc::new(super::deferred_canvas::CanvasRetirer::default()),
            attachments: Rc::new(SessionAttachments::default()),
            frame_commit_guard: Rc::new(RefCell::new(DeferredFrameProducerGuard::new())),
            factory,
            ore_context: ore,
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
        let predecode_enabled = real
            .as_ref()
            .is_some_and(|context| context.supports_decoded_rgba8_upload());
        self.factory
            .borrow_mut()
            .set_predecode_enabled(predecode_enabled);
        *self.render_context.borrow_mut() = real;
    }
    pub fn snapshot_predecoded_images(&self) -> Option<PredecodeSnapshot> {
        self.factory.borrow().snapshot_predecoded_images()
    }
    pub fn pending_predecode_len(&self) -> usize {
        self.factory.borrow().pending_predecode_len()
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
    pub(super) fn frame_commit_token(&self) -> Arc<DeferredFrameCommitToken> {
        self.frame_commit_guard.borrow().token()
    }
    pub(super) fn frame_commit_guard(&self) -> DeferredFrameProducerGuard {
        self.frame_commit_guard.borrow().clone()
    }
    pub(super) fn finish_frame_commit(&self, committed: bool) {
        self.frame_commit_guard.borrow().finish(committed);
    }
    pub fn reset_frame(&mut self) {
        {
            let ore_stream = self.ore_context.borrow().stream();
            let ore_stream = ore_stream.borrow();
            self.routing.borrow_mut().sync_ore_tracker_before_reset(
                ore_stream.command_bytes(),
                ore_stream.blob_bytes(),
            );
        }
        self.factory.borrow_mut().reset_frame();
        self.ore_context.borrow_mut().resetFrame();
        // Snapshot replay already took these; inline replay drops them here.
        drop(self.canvas_retirer.take());
        self.routing.borrow_mut().reset_frame();
        *self.frame_commit_guard.borrow_mut() = DeferredFrameProducerGuard::new();
        self.canvas_renderers.borrow_mut().clear();
        // Screen recorders are kept across frames (FFI hosts hold them), so
        // their shadow is ours to clear. Canvas recorders are rebuilt above
        // and start from the replay's start already.
        for shadow in self.screen_shadows.borrow().values() {
            reset_shadow(shadow);
        }
    }
    // Drain idle-session destroys without ending the frame. Return any
    // unconsumed pure-destroy prefix emitted by `reset_frame` plus newly
    // appended destroy tails; keep them in both streams for generation-safe
    // replay without exposing interleaved non-destroy commands.
    pub fn take_pending_destroys(&mut self) -> PendingDestroyBytes {
        self.factory.borrow_mut().prune_dead_images();
        let buffer = self.command_buffer();
        let ore_stream = self.ore_context.borrow().stream();
        let commands = {
            let mut buffer = buffer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut commands = buffer.take_reset_destroys_prefix();
            let begin = buffer.command_bytes().len();
            buffer.drain_destroys();
            if let Some(tail) = buffer.command_bytes().get(begin..) {
                commands.extend_from_slice(tail);
            }
            commands
        };
        let ore_commands = {
            let mut stream = ore_stream.borrow_mut();
            let mut ore_commands = stream.takeResetDestroysPrefix();
            let ore_begin = stream.command_bytes().len();
            stream.drainDestroys();
            if let Some(tail) = stream.command_bytes().get(ore_begin..) {
                ore_commands.extend_from_slice(tail);
            }
            ore_commands
        };
        // An idle session has no replay in flight to hand these to.
        drop(self.canvas_retirer.take());
        if !ore_commands.is_empty() {
            self.routing
                .borrow_mut()
                .ore_tracker
                .advance_slice(&ore_commands, &[], &mut |_| None);
        }
        PendingDestroyBytes {
            commands,
            ore_commands,
        }
    }
    /// Returns whether either deferred command stream currently holds any
    /// unreplayed non-destroy commands since the last `reset_frame()`.
    pub fn has_unreplayed_non_destroy_commands(&self) -> bool {
        let buffer = self.command_buffer();
        let has_2d = buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .has_non_destroy_commands();
        let has_ore = self
            .ore_context
            .borrow()
            .stream()
            .borrow()
            .hasNonDestroyCommands();
        has_2d || has_ore
    }
    /// Takes only the pure-destroy prefix emitted by `reset_frame()` (every
    /// resource in it was already dropped before any post-reset command could
    /// reference it) and prunes dead entries from the image digest map.
    pub fn take_reset_pending_destroys(&mut self) -> PendingDestroyBytes {
        self.factory.borrow_mut().prune_dead_images();
        let buffer = self.command_buffer();
        let ore_stream = self.ore_context.borrow().stream();
        let commands = buffer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take_reset_destroys_prefix();
        let ore_commands = ore_stream.borrow_mut().takeResetDestroysPrefix();
        if !ore_commands.is_empty() {
            self.routing
                .borrow_mut()
                .ore_tracker
                .advance_slice(&ore_commands, &[], &mut |_| None);
        }
        PendingDestroyBytes {
            commands,
            ore_commands,
        }
    }
    /// Discards abandoned unreplayed commands, blobs, and routing state when no
    /// live scene owner remains that can consume the recording, and returns
    /// every pending destroy (pre-reset prefix plus all newly dropped handles)
    /// while leaving both command streams empty.
    pub fn discard_unreplayed_and_take_pending_destroys(&mut self) -> PendingDestroyBytes {
        let mut commands = self
            .command_buffer()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take_reset_destroys_prefix();
        let mut ore_commands = self
            .ore_context
            .borrow()
            .stream()
            .borrow_mut()
            .takeResetDestroysPrefix();

        // Release ORE recording owners (`realResources` / `keepWithRecording`)
        // and routing-retained canvases/images BEFORE resetting the 2D factory
        // so any 2D resource handles dropped during ORE/routing teardown enqueue
        // their destroys and drop their weak image-cache entries before the
        // final drain and prune. Do NOT fold discarded unreplayed ORE commands
        // into `ore_tracker`.
        self.ore_context.borrow_mut().resetFrame();
        drop(self.canvas_retirer.take());
        self.routing.borrow_mut().reset_frame();
        *self.frame_commit_guard.borrow_mut() = DeferredFrameProducerGuard::new();
        self.targets.borrow_mut().open.clear();
        self.canvas_renderers.borrow_mut().clear();
        for shadow in self.screen_shadows.borrow().values() {
            reset_shadow(shadow);
        }
        self.factory.borrow_mut().reset_frame();

        let fresh_commands = self
            .command_buffer()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take_all_destroys_and_clear();
        let fresh_ore_commands = self
            .ore_context
            .borrow()
            .stream()
            .borrow_mut()
            .takeAllDestroysAndClear();
        self.factory.borrow_mut().prune_dead_images();
        commands.extend_from_slice(&fresh_commands);
        ore_commands.extend_from_slice(&fresh_ore_commands);
        if !ore_commands.is_empty() {
            self.routing
                .borrow_mut()
                .ore_tracker
                .advance_slice(&ore_commands, &[], &mut |_| None);
        }

        PendingDestroyBytes {
            commands,
            ore_commands,
        }
    }
    pub fn live_image_cache_len(&self) -> usize {
        self.factory.borrow().live_image_cache_len()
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
    fn has_active_clip(&self) -> Option<bool> {
        self.0.borrow().has_active_clip()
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
    fn is_recording_canvas_content(&self) -> Option<bool> {
        Some(self.routing.borrow().is_recording_canvas_content())
    }
    fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
        Some(self.frame_commit_token())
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
        let ore = self.ore_context.borrow();
        if ore.hasOpenRenderPasses() {
            return None;
        }
        let ore_len = ore.stream().borrow().command_bytes().len() as u32;
        Some(ore_len)
    }
    fn hoist_independent_ore(
        &mut self,
        output_canvas: &RenderCanvasHandle,
        ore_begin: Option<u32>,
    ) {
        // When an enclosing ORE pass is still open, `hoistNestedRenderPass` has
        // moved any completed nested producer strictly BEFORE the outermost open
        // `beginRenderPass`. Flush only that completed prefix so the open canvas
        // observes the producer's output without splitting the unfinished pass.
        if self.ore_context.borrow().hasOpenRenderPasses() {
            let completed_end = {
                let ore_stream = self.ore_context.borrow().stream();
                let ore_stream = ore_stream.borrow();
                let start = self.routing.borrow().ore_stream_offset() as usize;
                completed_prefix_before_open_pass(ore_stream.command_bytes(), start)
            };
            if let Some(end) = completed_end {
                self.routing.borrow_mut().flush_interleaved_ore(end);
            }
            return;
        }
        let output_canvas_id = self
            .routing
            .borrow_mut()
            .register_canvas(output_canvas.clone());
        let ore_stream = self.ore_context.borrow().stream();
        let ore_stream = ore_stream.borrow();
        let ore_bytes = ore_stream.command_bytes();
        let ore_blobs = ore_stream.blob_bytes();
        let ore_len = ore_bytes.len() as u32;
        self.routing.borrow_mut().hoist_independent_ore(
            output_canvas_id,
            ore_begin,
            ore_len,
            ore_bytes,
            ore_blobs,
        );
    }
}

pub(super) fn collect_sampled_canvases(bytes: &[u8], out: &mut HashSet<u64>) {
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
            if handle != INVALID_RENDER_HANDLE && (handle & CANVAS_HANDLE_FLAG) != 0 {
                out.insert(u64::from(handle & CANVAS_HANDLE_MASK));
            }
        }
        pos = end;
    }
}

fn completed_prefix_before_open_pass(ore_bytes: &[u8], start: usize) -> Option<u32> {
    let slice = ore_bytes.get(start..)?;
    let mut reader = OreCommandReader::new(slice, &[]);
    let mut depth = 0usize;
    let mut first_open_offset: Option<usize> = None;
    while let Some(kind) = reader.next::<CommandType>() {
        let cmd_start = reader.position().saturating_sub(CommandType::SIZE);
        match kind {
            CommandType::beginRenderPass => {
                if depth == 0 {
                    first_open_offset = Some(cmd_start);
                }
                depth = depth.saturating_add(1);
            }
            CommandType::finish => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    first_open_offset = None;
                }
            }
            _ => {}
        }
        reader.skip(ore_payload_size_of(kind));
    }
    let rel = first_open_offset?;
    if rel == 0 {
        return None;
    }
    start.checked_add(rel).and_then(|v| u32::try_from(v).ok())
}

fn ore_slice_is_only_destroys(ore_slice: &[u8]) -> bool {
    let mut reader = OreCommandReader::new(ore_slice, &[]);
    while let Some(kind) = reader.next::<CommandType>() {
        if kind != CommandType::destroyResource {
            return false;
        }
        let _: DestroyResourcePOD = reader.read();
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OreCanvasRef {
    Canvas { img_identity: usize, is_color: bool },
    TargetView,
    UnknownCanvas,
}

#[derive(Default)]
pub(super) struct OreSliceDeps {
    pub read_canvases: HashSet<usize>,
    pub written_canvases: HashSet<usize>,
    pub touches_target_view: bool,
    pub has_unknown_dep: bool,
}

impl OreSliceDeps {
    fn record_read(&mut self, r: OreCanvasRef) {
        match r {
            OreCanvasRef::Canvas { img_identity, .. } => {
                self.read_canvases.insert(img_identity);
            }
            OreCanvasRef::TargetView => self.touches_target_view = true,
            OreCanvasRef::UnknownCanvas => self.has_unknown_dep = true,
        }
    }

    fn record_write(&mut self, r: OreCanvasRef, also_reads: bool) {
        match r {
            OreCanvasRef::Canvas { img_identity, .. } => {
                self.written_canvases.insert(img_identity);
                if also_reads {
                    self.read_canvases.insert(img_identity);
                }
            }
            OreCanvasRef::TargetView => self.touches_target_view = true,
            OreCanvasRef::UnknownCanvas => self.has_unknown_dep = true,
        }
    }
}

fn is_imported_real_handle(handle: u32) -> bool {
    handle != INVALID_HANDLE && (handle & REAL_RESOURCE_FLAG) != 0
}

/// Cross-frame tracker of live ORE `wrapCanvasView` handles and `makeBindGroup`
/// handles that captured canvas views (including after the original wrapped
/// view handle is destroyed, because GPU bind groups retain the underlying view).
#[derive(Clone, Default)]
pub(super) struct OreCanvasTracker {
    views: HashMap<u32, (u32, OreCanvasRef)>,
    bind_groups: HashMap<u32, (u32, Vec<OreCanvasRef>)>,
}

impl OreCanvasTracker {
    pub(super) fn clear(&mut self) {
        self.views.clear();
        self.bind_groups.clear();
    }

    pub(super) fn record_destroy(&mut self, handle: u32, generation: u32) {
        if self
            .views
            .get(&handle)
            .is_some_and(|&(g, _)| g == generation)
        {
            self.views.remove(&handle);
        }
        if self
            .bind_groups
            .get(&handle)
            .is_some_and(|&(g, _)| g == generation)
        {
            self.bind_groups.remove(&handle);
        }
    }

    pub(super) fn advance_slice(
        &mut self,
        commands: &[u8],
        blobs: &[u8],
        resolve_img_identity: &mut dyn FnMut(u32) -> Option<usize>,
    ) {
        self.scan_slice_inner(commands, blobs, resolve_img_identity, None);
    }

    pub(super) fn scan_slice(
        &mut self,
        commands: &[u8],
        blobs: &[u8],
        resolve_img_identity: &mut dyn FnMut(u32) -> Option<usize>,
    ) -> OreSliceDeps {
        let mut deps = OreSliceDeps::default();
        self.scan_slice_inner(commands, blobs, resolve_img_identity, Some(&mut deps));
        deps
    }

    fn scan_slice_inner(
        &mut self,
        commands: &[u8],
        blobs: &[u8],
        resolve_img_identity: &mut dyn FnMut(u32) -> Option<usize>,
        mut deps: Option<&mut OreSliceDeps>,
    ) {
        let mut reader = OreCommandReader::new(commands, blobs);
        while let Some(kind) = reader.next::<CommandType>() {
            match kind {
                CommandType::wrapCanvasView => {
                    let pod: WrapCanvasViewPOD = reader.read();
                    self.views.remove(&pod.id);
                    self.bind_groups.remove(&pod.id);
                    let wrapped_ref = if pod.mode == WrapCanvasViewMode::targetView as u32 {
                        Some(OreCanvasRef::TargetView)
                    } else if pod.mode == WrapCanvasViewMode::imageView as u32 {
                        if (pod.canvasId & CANVAS_HANDLE_FLAG) == 0 {
                            None
                        } else {
                            let lookup = pod.canvasId & CANVAS_HANDLE_MASK;
                            Some(match resolve_img_identity(lookup) {
                                Some(img_identity) => OreCanvasRef::Canvas {
                                    img_identity,
                                    is_color: false,
                                },
                                None => OreCanvasRef::UnknownCanvas,
                            })
                        }
                    } else if pod.mode == WrapCanvasViewMode::colorView as u32 {
                        Some(match resolve_img_identity(pod.canvasId) {
                            Some(img_identity) => OreCanvasRef::Canvas {
                                img_identity,
                                is_color: true,
                            },
                            None => OreCanvasRef::UnknownCanvas,
                        })
                    } else if pod.mode == WrapCanvasViewMode::sampleView as u32 {
                        Some(match resolve_img_identity(pod.canvasId) {
                            Some(img_identity) => OreCanvasRef::Canvas {
                                img_identity,
                                is_color: false,
                            },
                            None => OreCanvasRef::UnknownCanvas,
                        })
                    } else {
                        Some(OreCanvasRef::UnknownCanvas)
                    };
                    if let Some(r) = wrapped_ref {
                        self.views.insert(pod.id, (pod.generation, r));
                        if let Some(d) = deps.as_deref_mut() {
                            match r {
                                OreCanvasRef::Canvas { is_color: true, .. } => {
                                    d.record_write(r, false);
                                }
                                _ => d.record_read(r),
                            }
                        }
                    }
                }
                CommandType::makeTextureView => {
                    let m: MakeResourcePOD = reader.read();
                    let p: TextureViewDescPOD = reader.read();
                    self.views.remove(&m.id);
                    self.bind_groups.remove(&m.id);
                    if is_imported_real_handle(p.texture) {
                        self.views
                            .insert(m.id, (m.generation, OreCanvasRef::UnknownCanvas));
                    }
                }
                CommandType::makeBindGroup => {
                    let m: MakeResourcePOD = reader.read();
                    let p: BindGroupDescPOD = reader.read();
                    self.views.remove(&m.id);
                    self.bind_groups.remove(&m.id);
                    let mut refs: Vec<OreCanvasRef> = Vec::new();
                    if p.textureCount > 0 {
                        let byte_len = (p.textureCount as usize).checked_mul(TexEntryPOD::SIZE);
                        let blob_slice = if p.textures.absent() {
                            None
                        } else {
                            usize::try_from(p.textures.offset)
                                .ok()
                                .and_then(|start| {
                                    byte_len.and_then(|len| {
                                        start
                                            .checked_add(len)
                                            .and_then(|end| blobs.get(start..end))
                                    })
                                })
                        };
                        if let Some(raw) = blob_slice {
                            for chunk in raw.as_chunks::<{ TexEntryPOD::SIZE }>().0 {
                                let entry = TexEntryPOD::decode(chunk);
                                if is_imported_real_handle(entry.view) {
                                    if !refs.contains(&OreCanvasRef::UnknownCanvas) {
                                        refs.push(OreCanvasRef::UnknownCanvas);
                                    }
                                    if let Some(d) = deps.as_deref_mut() {
                                        d.has_unknown_dep = true;
                                    }
                                } else if let Some(&(_, r)) = self.views.get(&entry.view) {
                                    if !refs.contains(&r) {
                                        refs.push(r);
                                    }
                                    if let Some(d) = deps.as_deref_mut() {
                                        d.record_read(r);
                                    }
                                }
                            }
                        } else {
                            refs.push(OreCanvasRef::UnknownCanvas);
                            if let Some(d) = deps.as_deref_mut() {
                                d.has_unknown_dep = true;
                            }
                        }
                    }
                    if !refs.is_empty() {
                        self.bind_groups.insert(m.id, (m.generation, refs));
                    }
                }
                CommandType::setBindGroup => {
                    let cmd: SetBindGroupCmd = reader.read();
                    if let Some(d) = deps.as_deref_mut() {
                        if is_imported_real_handle(cmd.bindGroup) {
                            d.has_unknown_dep = true;
                        } else if let Some((_, refs)) = self.bind_groups.get(&cmd.bindGroup) {
                            for &r in refs {
                                d.record_read(r);
                            }
                        }
                    }
                }
                CommandType::beginRenderPass => {
                    let cmd: BeginRenderPassCmd = reader.read();
                    if let Some(d) = deps.as_deref_mut() {
                        let color_count = (cmd.colorCount as usize).min(cmd.colors.len());
                        for color in cmd.colors.iter().take(color_count) {
                            if is_imported_real_handle(color.view) {
                                d.has_unknown_dep = true;
                            } else if let Some(&(_, r)) = self.views.get(&color.view) {
                                d.record_write(r, color.loadOp == LoadOp::load);
                            }
                            if is_imported_real_handle(color.resolveTarget) {
                                d.has_unknown_dep = true;
                            } else if let Some(&(_, r)) = self.views.get(&color.resolveTarget) {
                                d.record_write(r, false);
                            }
                        }
                        if is_imported_real_handle(cmd.depthStencil.view) {
                            d.has_unknown_dep = true;
                        } else if let Some(&(_, r)) = self.views.get(&cmd.depthStencil.view) {
                            d.record_write(r, true);
                        }
                    }
                }
                CommandType::destroyResource => {
                    let pod: DestroyResourcePOD = reader.read();
                    self.record_destroy(pod.handle, pod.generation);
                }
                CommandType::makeBuffer
                | CommandType::makeTexture
                | CommandType::makeSampler
                | CommandType::makeShaderModule
                | CommandType::makeBindGroupLayout
                | CommandType::makePipeline => {
                    let m: MakeResourcePOD = reader.read();
                    self.views.remove(&m.id);
                    self.bind_groups.remove(&m.id);
                    reader.skip(ore_payload_size_of(kind).saturating_sub(MakeResourcePOD::SIZE));
                }
                _ => {
                    reader.skip(ore_payload_size_of(kind));
                }
            }
        }
    }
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
