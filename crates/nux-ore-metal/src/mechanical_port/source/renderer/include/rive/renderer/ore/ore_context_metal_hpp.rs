/*
 * Copyright 2025 Rive
 */

// #pragma once

// #include "rive/renderer/ore/ore_context.hpp"

// #import <Metal/Metal.h>

// #include <atomic>
// #include <memory>

// Mechanical translation of the complete pinned source header
// renderer/include/rive/renderer/ore/ore_context_metal.hpp.
// Upstream source revision: e949498e05483a852c10fbbdad2cd1941c15aebc
// e949 public override: bool usesDeferredFrameReplay() const override { return true; }
// Its executable dispatch lives with ContextApi in ore_context_metal_mm.rs.

#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
#![allow(non_upper_case_globals)]
use super::*;

use crate::mechanical_port::source::renderer::src::ore::metal::ore_buffer_metal_hpp::{
    BufferErrorSink, BufferMetalContextState,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::mem::ManuallyDrop;
use std::ops::{Deref, DerefMut};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use std::thread::JoinHandle;

use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_resource_hpp::AnyResourceHandle;

// `id<MTLDevice>`, `id<MTLCommandQueue>`, and `id<MTLCommandBuffer>` are
// nullable, strong Objective-C owners under ARC. `Retained<T>` is the
// corresponding Rust owner; `Option` preserves each source `nil` state. The
// non-Apple stand-ins keep this source-shaped translation available to tools
// that inspect it off Apple.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2::rc::Retained;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2::runtime::ProtocolObject;
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
use objc2_metal::{
    MTLCommandBuffer, MTLCommandBufferStatus, MTLCommandQueue, MTLDevice, MTLLibrary,
    MTLRenderPipelineState, MTLTexture,
};

/// Default ring depth for in-flight Metal frames, matching
/// `RenderContextMetalImpl`'s `kBufferRingSize` (= 3) and triple-buffered
/// Metal swapchains.
pub const MAX_IN_FLIGHT_FRAMES: usize = 3;

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
type NativeMetalDevice = Option<Retained<ProtocolObject<dyn MTLDevice>>>;

#[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
type NativeMetalDevice = Option<()>;

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
type NativeMetalQueue = Option<Retained<ProtocolObject<dyn MTLCommandQueue>>>;

#[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
type NativeMetalQueue = Option<()>;

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) type RetainedMetalCommandBuffer = Retained<ProtocolObject<dyn MTLCommandBuffer>>;

#[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
pub(crate) type RetainedMetalCommandBuffer = ();

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
type NativeMetalCommandBuffer = Option<RetainedMetalCommandBuffer>;

#[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
type NativeMetalCommandBuffer = Option<()>;

struct MetalSubmissionCompletionInner {
    result: Option<Result<(), String>>,
    on_error: Option<Arc<dyn Fn() + Send + Sync>>,
}

/// Product-facing result token for one ORE Metal command-buffer completion
/// installed by `endFrame` / `end_frame_with_completion`.
#[derive(Clone)]
pub struct MetalSubmissionCompletion {
    inner: Arc<(Mutex<MetalSubmissionCompletionInner>, Condvar)>,
}

impl MetalSubmissionCompletion {
    pub(crate) fn new() -> Self {
        Self {
            inner: Arc::new((
                Mutex::new(MetalSubmissionCompletionInner {
                    result: None,
                    on_error: None,
                }),
                Condvar::new(),
            )),
        }
    }

    pub fn result(&self) -> Option<Result<(), String>> {
        self.inner
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .result
            .clone()
    }

    pub fn wait(&self) -> Result<(), String> {
        let mut guard = self
            .inner
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while guard.result.is_none() {
            guard = self
                .inner
                .1
                .wait(guard)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
        guard
            .result
            .clone()
            .unwrap_or_else(|| Err("ORE Metal completion missing result".to_owned()))
    }

    pub fn set_error_hook(&self, hook: Arc<dyn Fn() + Send + Sync>) {
        let fire_now = {
            let mut guard = self
                .inner
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            match guard.result.as_ref() {
                Some(Err(_)) => true,
                Some(Ok(())) => false,
                None => {
                    guard.on_error = Some(hook.clone());
                    false
                }
            }
        };
        if fire_now {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || hook()));
        }
    }

    pub(crate) fn complete(&self, result: Result<(), String>) {
        let failed = result.is_err();
        let hook = {
            let mut guard = self
                .inner
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.result = Some(result);
            self.inner.1.notify_all();
            guard.on_error.take()
        };
        if failed {
            if let Some(hook) = hook {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || hook()));
            }
        }
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct SendSyncMetalCommandBuffer(
    pub(crate) Retained<ProtocolObject<dyn MTLCommandBuffer>>,
);
// SAFETY: `MTLCommandBuffer` is an Objective-C reference-counted handle safe
// to retain/release across threads; actual command encoding onto the active
// recording command buffer remains serialized on the recording thread.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
unsafe impl Send for SendSyncMetalCommandBuffer {}
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
unsafe impl Sync for SendSyncMetalCommandBuffer {}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) enum UncommittedTextureHazard {
    None,
    ActiveCommandBuffer {
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        external_rive_cb: bool,
    },
    ActiveRenderPass,
}

/// Lock-free-to-acquire handle bridging shared Rive `MTLCommandBuffer` and
/// adopted-texture lifecycle events into ORE's `FramePipeliningState` without
/// borrowing `RefCell<ContextMetal>`.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
#[derive(Clone)]
pub struct ExternalRiveHazardBridge {
    pipelining: Arc<FramePipeliningState>,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl ExternalRiveHazardBridge {
    fn root_texture_identity(texture: &ProtocolObject<dyn MTLTexture>) -> usize {
        if let Some(mut parent) = texture.parentTexture() {
            while let Some(next) = parent.parentTexture() {
                parent = next;
            }
            Retained::as_ptr(&parent) as usize
        } else {
            std::ptr::from_ref(texture) as usize
        }
    }

    /// Marks `texture`'s underlying root `MTLTexture` as exposed to Rive
    /// (`adopt_metal_image_texture`) so subsequent CPU `replaceRegion` uploads
    /// fence against committed Rive command buffers even when ORE never bound
    /// the texture itself.
    pub fn mark_rive_adopted_texture(&self, texture: &ProtocolObject<dyn MTLTexture>) {
        let id = Self::root_texture_identity(texture);
        if id != 0 {
            self.pipelining.record_rive_adopted_texture(id);
        }
    }

    /// Records or clears the currently open uncommitted `SharedFrameCommandBuffer`
    /// that already has at least one Rive flush encoded onto it.
    pub fn set_uncommitted_rive_cb(
        &self,
        command_buffer: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    ) {
        self.pipelining.set_uncommitted_rive_cb(command_buffer);
    }

    /// Promotes a committed Rive command buffer into the in-flight Rive CB set
    /// and clears it as the uncommitted Rive CB if matching.
    pub fn record_committed_rive_cb(
        &self,
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    ) {
        self.pipelining.record_committed_rive_cb(command_buffer);
    }

    /// Clears the uncommitted Rive CB if it matches `command_buffer` (used when
    /// an empty uncommitted batch is discarded without committing).
    pub fn clear_uncommitted_rive_cb_if_matching(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    ) {
        self.pipelining
            .clear_uncommitted_rive_cb_if_matching(command_buffer);
    }
}

pub(crate) struct ActiveRenderPassGuard {
    pipelining: Arc<FramePipeliningState>,
}

impl Drop for ActiveRenderPassGuard {
    fn drop(&mut self) {
        self.pipelining.end_render_pass();
    }
}

pub(crate) enum ExternalCommandBufferState {
    None,
    Recording,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    Suspended(RetainedMetalCommandBuffer),
}

struct InFlightEntry {
    serial: u64,
    committed: bool,
    serial_completed: bool,
    fully_retired: bool,
}

struct FramePipeliningInner {
    in_flight: VecDeque<InFlightEntry>,
    max_in_flight: usize,
    retired_serial: u64,
    peak_in_flight: usize,
    slot_wait_count: u64,
    // Keyed by underlying root `MTLTexture` pointer identity so multiple
    // wrappers (`makeTexture`, `wrap_native_texture`, `wrapRiveTexture`,
    // `mtlWrapTarget`) share upload fences; pruned as frames retire.
    texture_use_serials: HashMap<usize, u64>,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    active_recording_cb: Option<(u64, SendSyncMetalCommandBuffer)>,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    uncommitted_rive_cb: Option<SendSyncMetalCommandBuffer>,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    committed_rive_cbs: VecDeque<SendSyncMetalCommandBuffer>,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    rive_adopted_textures: HashSet<usize>,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    blitted_rive_textures: HashSet<usize>,
    active_render_passes: usize,
    pending_error: Option<String>,
    had_error: bool,
    on_error: Option<Arc<dyn Fn(String) + Send + Sync>>,
}

/// Bounded in-flight frame coordinator shared between `ContextMetal`,
/// `TextureMetal`, and each committed command buffer's asynchronous completion
/// handler.
///
/// Tracks committed serials in submission order with contiguous FIFO retirement:
/// - `beginFrame` blocks only when `max_in_flight` frames have not yet retired,
///   allowing `< max_in_flight` frames to overlap asynchronously with the GPU;
/// - `mark_serial_completed` advances `completedSerial` monotonically (`Release`)
///   strictly across the contiguous front of completed serials before product
///   result publication;
/// - `retire` pops contiguous fully-retired front entries only AFTER product
///   results are published, ensuring `waitForGPU`, `Drop`, `prune_retired_commands`,
///   and `BufferMetal` backing reuse never observe a premature release even under
///   out-of-order completion handler dispatch.
pub(crate) struct FramePipeliningState {
    inner: Mutex<FramePipeliningInner>,
    completed_cv: Condvar,
    completed_serial: Arc<AtomicU64>,
}

impl FramePipeliningState {
    pub(crate) fn new(completed_serial: Arc<AtomicU64>, max_in_flight: usize) -> Arc<Self> {
        let bounded = max_in_flight.max(1);
        Arc::new(Self {
            inner: Mutex::new(FramePipeliningInner {
                in_flight: VecDeque::with_capacity(bounded),
                max_in_flight: bounded,
                retired_serial: 0,
                peak_in_flight: 0,
                slot_wait_count: 0,
                texture_use_serials: HashMap::new(),
                #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
                active_recording_cb: None,
                #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
                uncommitted_rive_cb: None,
                #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
                committed_rive_cbs: VecDeque::new(),
                #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
                rive_adopted_textures: HashSet::new(),
                #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
                blitted_rive_textures: HashSet::new(),
                active_render_passes: 0,
                pending_error: None,
                had_error: false,
                on_error: None,
            }),
            completed_cv: Condvar::new(),
            completed_serial,
        })
    }

    fn lock_inner(&self) -> MutexGuard<'_, FramePipeliningInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn max_in_flight(&self) -> usize {
        self.lock_inner().max_in_flight
    }

    fn committed_fifo_occupancy(inner: &FramePipeliningInner) -> usize {
        // Count committed entries from the oldest *unretired* committed entry
        // onward: preserves strict contiguous FIFO bounding for out-of-order
        // committed completions while never allowing an uncommitted external CB
        // at the front to pin an already-retired committed frame.
        let mut seen_unretired_committed = false;
        let mut count = 0_usize;
        for entry in &inner.in_flight {
            if !entry.committed {
                continue;
            }
            if !entry.fully_retired {
                seen_unretired_committed = true;
            }
            if seen_unretired_committed {
                count = count.saturating_add(1);
            }
        }
        count
    }

    pub(crate) fn in_flight_count(&self) -> usize {
        Self::committed_fifo_occupancy(&self.lock_inner())
    }

    pub(crate) fn pending_external_count(&self) -> usize {
        self.lock_inner()
            .in_flight
            .iter()
            .filter(|entry| !entry.committed && !entry.fully_retired)
            .count()
    }

    pub(crate) fn peak_in_flight(&self) -> usize {
        self.lock_inner().peak_in_flight
    }

    pub(crate) fn slot_wait_count(&self) -> u64 {
        self.lock_inner().slot_wait_count
    }

    pub(crate) fn retired_serial(&self) -> u64 {
        self.lock_inner().retired_serial
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn set_active_recording_cb(
        &self,
        active: Option<(u64, Retained<ProtocolObject<dyn MTLCommandBuffer>>)>,
    ) {
        self.lock_inner().active_recording_cb =
            active.map(|(serial, cb)| (serial, SendSyncMetalCommandBuffer(cb)));
    }

    pub(crate) fn clear_active_recording_cb(&self) {
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        {
            self.lock_inner().active_recording_cb = None;
        }
    }

    pub(crate) fn begin_render_pass_guard(self: &Arc<Self>) -> ActiveRenderPassGuard {
        let mut inner = self.lock_inner();
        inner.active_render_passes = inner.active_render_passes.saturating_add(1);
        drop(inner);
        ActiveRenderPassGuard {
            pipelining: Arc::clone(self),
        }
    }

    pub(crate) fn end_render_pass(&self) {
        let mut inner = self.lock_inner();
        inner.active_render_passes = inner.active_render_passes.saturating_sub(1);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn record_rive_adopted_texture(&self, texture_id: usize) {
        if texture_id != 0 {
            self.lock_inner().rive_adopted_textures.insert(texture_id);
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn record_blitted_rive_texture(&self, texture_id: usize) {
        if texture_id != 0 {
            self.lock_inner().blitted_rive_textures.insert(texture_id);
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    fn prune_completed_rive_cbs(inner: &mut FramePipeliningInner) {
        inner.committed_rive_cbs.retain(|entry| {
            !matches!(
                entry.0.status(),
                MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
            )
        });
        if inner.committed_rive_cbs.is_empty() && inner.uncommitted_rive_cb.is_none() {
            inner.blitted_rive_textures.clear();
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn set_uncommitted_rive_cb(
        &self,
        command_buffer: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    ) {
        let mut inner = self.lock_inner();
        inner.uncommitted_rive_cb = command_buffer.map(SendSyncMetalCommandBuffer);
        Self::prune_completed_rive_cbs(&mut inner);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn clear_uncommitted_rive_cb_if_matching(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    ) {
        let mut inner = self.lock_inner();
        if inner
            .uncommitted_rive_cb
            .as_ref()
            .is_some_and(|existing| Retained::as_ptr(&existing.0) == std::ptr::from_ref(command_buffer))
        {
            inner.uncommitted_rive_cb = None;
        }
        Self::prune_completed_rive_cbs(&mut inner);
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn record_committed_rive_cb(
        &self,
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    ) {
        let mut inner = self.lock_inner();
        if inner
            .uncommitted_rive_cb
            .as_ref()
            .is_some_and(|existing| Retained::as_ptr(&existing.0) == Retained::as_ptr(&command_buffer))
        {
            inner.uncommitted_rive_cb = None;
        }
        Self::prune_completed_rive_cbs(&mut inner);
        if !matches!(
            command_buffer.status(),
            MTLCommandBufferStatus::Completed
                | MTLCommandBufferStatus::Error
                | MTLCommandBufferStatus::NotEnqueued
        ) {
            inner
                .committed_rive_cbs
                .push_back(SendSyncMetalCommandBuffer(command_buffer));
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn drain_committed_rive_cbs(&self) {
        let pending: Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>> = {
            let mut inner = self.lock_inner();
            inner.uncommitted_rive_cb = None;
            Self::prune_completed_rive_cbs(&mut inner);
            inner
                .committed_rive_cbs
                .drain(..)
                .map(|entry| entry.0)
                .collect()
        };
        for cb in pending {
            if cb.status() != MTLCommandBufferStatus::NotEnqueued {
                cb.waitUntilCompleted();
            }
        }
        self.lock_inner().blitted_rive_textures.clear();
    }

    /// Checks whether `texture_id` has an uncommitted intra-CB ordering hazard
    /// on either ORE's active/suspended command buffer OR an uncommitted shared
    /// Rive command buffer, so `TextureMetal::uploadImpl` can serialize CPU
    /// pixel uploads via a GPU blit encoder on that command buffer rather than
    /// racing earlier ORE or Rive passes with CPU-immediate `replaceRegion`.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn check_uncommitted_texture_hazard(
        &self,
        texture_id: usize,
    ) -> UncommittedTextureHazard {
        if texture_id == 0 {
            return UncommittedTextureHazard::None;
        }
        let inner = self.lock_inner();
        if let Some((active_serial, ref active_cb)) = inner.active_recording_cb
            && inner
                .texture_use_serials
                .get(&texture_id)
                .copied()
                .is_some_and(|use_serial| use_serial == active_serial)
            && active_cb.0.status() == MTLCommandBufferStatus::NotEnqueued
        {
            return if inner.active_render_passes > 0 {
                UncommittedTextureHazard::ActiveRenderPass
            } else {
                UncommittedTextureHazard::ActiveCommandBuffer {
                    command_buffer: active_cb.0.clone(),
                    external_rive_cb: false,
                }
            };
        }
        if let Some(ref rive_cb) = inner.uncommitted_rive_cb
            && rive_cb.0.status() == MTLCommandBufferStatus::NotEnqueued
        {
            return if inner.active_render_passes > 0 {
                UncommittedTextureHazard::ActiveRenderPass
            } else {
                UncommittedTextureHazard::ActiveCommandBuffer {
                    command_buffer: rive_cb.0.clone(),
                    external_rive_cb: true,
                }
            };
        }
        UncommittedTextureHazard::None
    }

    /// Blocks only when `max_in_flight` committed frames occupy the contiguous
    /// FIFO ring. Never counts or blocks on an uncommitted external CB.
    pub(crate) fn wait_for_slot(&self) {
        let mut inner = self.lock_inner();
        if Self::committed_fifo_occupancy(&inner) >= inner.max_in_flight {
            inner.slot_wait_count = inner.slot_wait_count.saturating_add(1);
            while Self::committed_fifo_occupancy(&inner) >= inner.max_in_flight {
                inner = self
                    .completed_cv
                    .wait(inner)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        }
    }

    /// Records that `texture_id` (root native `MTLTexture` identity) was bound
    /// as a sampled texture or render-pass attachment in `serial`.
    pub(crate) fn record_texture_use(&self, texture_id: usize, serial: u64) {
        if texture_id == 0 || serial == 0 {
            return;
        }
        let mut inner = self.lock_inner();
        inner
            .texture_use_serials
            .entry(texture_id)
            .and_modify(|existing| *existing = (*existing).max(serial))
            .or_insert(serial);
    }

    /// Blocks while any committed in-flight frame using `texture_id` has not
    /// yet retired. Never blocks on an uncommitted external/current-frame use.
    pub(crate) fn wait_for_texture_in_flight_use(&self, texture_id: usize) {
        if texture_id == 0 {
            return;
        }
        let mut inner = self.lock_inner();
        if let Some(target_serial) = inner.texture_use_serials.get(&texture_id).copied() {
            while inner.in_flight.iter().any(|entry| {
                entry.committed && !entry.fully_retired && entry.serial <= target_serial
            }) {
                inner = self
                    .completed_cv
                    .wait(inner)
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
            }
        }
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        {
            let needs_rive_fence = inner.rive_adopted_textures.contains(&texture_id)
                || inner.blitted_rive_textures.contains(&texture_id);
            if needs_rive_fence && !inner.committed_rive_cbs.is_empty() {
                Self::prune_completed_rive_cbs(&mut inner);
                let pending: Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>> = inner
                    .committed_rive_cbs
                    .iter()
                    .map(|entry| entry.0.clone())
                    .collect();
                drop(inner);
                for cb in pending {
                    if cb.status() != MTLCommandBufferStatus::NotEnqueued {
                        cb.waitUntilCompleted();
                    }
                }
                let mut inner = self.lock_inner();
                Self::prune_completed_rive_cbs(&mut inner);
            }
        }
    }

    pub(crate) fn set_error_hook(&self, hook: Option<Arc<dyn Fn(String) + Send + Sync>>) {
        let mut inner = self.lock_inner();
        inner.on_error = hook;
    }

    pub(crate) fn record_error(&self, error: String) {
        let hook = {
            let mut inner = self.lock_inner();
            inner.had_error = true;
            inner.pending_error.get_or_insert_with(|| error.clone());
            inner.on_error.clone()
        };
        if let Some(hook) = hook {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| hook(error)));
        }
    }

    pub(crate) fn has_error(&self) -> bool {
        self.lock_inner().had_error
    }

    pub(crate) fn take_error(&self) -> Option<String> {
        self.lock_inner().pending_error.take()
    }

    /// Blocks while any committed in-flight frame with serial `<= target_serial`
    /// has not yet retired. Never blocks on an uncommitted current-frame serial.
    #[cfg(test)]
    pub(crate) fn wait_until_in_flight_serial_retired(&self, target_serial: u64) {
        let mut inner = self.lock_inner();
        while inner
            .in_flight
            .iter()
            .any(|entry| entry.committed && !entry.fully_retired && entry.serial <= target_serial)
        {
            inner = self
                .completed_cv
                .wait(inner)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    /// Records a frame serial right before its command buffer is committed and
    /// returns a drop-safe guard that retires the slot after product completion
    /// (or on abnormal block drop so waiters never deadlock).
    #[cfg(test)]
    pub(crate) fn record_submitted(
        self: &Arc<Self>,
        serial: u64,
        on_abnormal_drop: Option<Box<dyn FnOnce() + Send>>,
    ) -> InFlightCompletionGuard {
        self.record_submitted_with_state(serial, true, on_abnormal_drop)
    }

    /// Same as `record_submitted`, allowing external shared command buffers to
    /// be tracked as uncommitted (`committed == false`) until the caller
    /// commits them via `mark_serial_committed`.
    pub(crate) fn record_submitted_with_state(
        self: &Arc<Self>,
        serial: u64,
        committed: bool,
        on_abnormal_drop: Option<Box<dyn FnOnce() + Send>>,
    ) -> InFlightCompletionGuard {
        let mut inner = self.lock_inner();
        inner.in_flight.push_back(InFlightEntry {
            serial,
            committed,
            serial_completed: false,
            fully_retired: false,
        });
        if committed {
            let committed_len = Self::committed_fifo_occupancy(&inner);
            if committed_len > inner.peak_in_flight {
                inner.peak_in_flight = committed_len;
            }
        }
        drop(inner);
        InFlightCompletionGuard {
            pipelining: Arc::clone(self),
            serial,
            serial_published: false,
            retired: false,
            on_abnormal_drop,
        }
    }

    pub(crate) fn mark_serial_committed(&self, serial: u64) {
        let mut inner = self.lock_inner();
        if let Some(entry) = inner.in_flight.iter_mut().find(|e| e.serial == serial) {
            entry.committed = true;
            let committed_len = Self::committed_fifo_occupancy(&inner);
            if committed_len > inner.peak_in_flight {
                inner.peak_in_flight = committed_len;
            }
        }
    }

    fn publish_completed_serial(&self, safe_serial: u64) {
        let mut observed = self.completed_serial.load(Ordering::Acquire);
        while safe_serial > observed {
            match self.completed_serial.compare_exchange_weak(
                observed,
                safe_serial,
                Ordering::Release,
                Ordering::Relaxed,
            ) {
                Ok(_) => break,
                Err(actual) => observed = actual,
            }
        }
    }

    /// Phase 1 of completion: mark `serial` done on the GPU and advance
    /// `completedSerial` across the contiguous front without yet freeing the
    /// admission slot or drain waiter (so product result publication happens
    /// strictly before `waitForGPU` / `prune_retired_commands` can proceed).
    pub(crate) fn mark_serial_completed(&self, serial: u64) {
        let mut inner = self.lock_inner();
        if let Some(entry) = inner.in_flight.iter_mut().find(|e| e.serial == serial) {
            entry.serial_completed = true;
        }
        let mut safe_serial = inner.retired_serial;
        for entry in &inner.in_flight {
            if entry.serial_completed {
                safe_serial = safe_serial.max(entry.serial);
            } else {
                break;
            }
        }
        self.publish_completed_serial(safe_serial);
    }

    /// Phase 2 of completion: mark `serial` fully retired (product completion
    /// already published) and pop contiguous retired front entries so ring
    /// slots, `completedSerial`, and `retired_serial` advance together.
    pub(crate) fn retire(&self, serial: u64) {
        let mut inner = self.lock_inner();
        let mut was_committed = false;
        if let Some(entry) = inner.in_flight.iter_mut().find(|e| e.serial == serial) {
            entry.serial_completed = true;
            entry.fully_retired = true;
            was_committed = entry.committed;
        }
        let mut popped_any = false;
        while inner
            .in_flight
            .front()
            .is_some_and(|entry| entry.fully_retired)
        {
            if let Some(entry) = inner.in_flight.pop_front() {
                inner.retired_serial = inner.retired_serial.max(entry.serial);
                popped_any = true;
            }
        }
        let retired = inner.retired_serial;
        if popped_any {
            inner
                .texture_use_serials
                .retain(|_, use_serial| *use_serial > retired);
        }
        let mut safe_serial = retired;
        for entry in &inner.in_flight {
            if entry.serial_completed {
                safe_serial = safe_serial.max(entry.serial);
            } else {
                break;
            }
        }
        self.publish_completed_serial(safe_serial);
        if popped_any || was_committed || inner.in_flight.is_empty() {
            self.completed_cv.notify_all();
        }
    }

    /// Waits strictly for every *committed* in-flight submission to retire.
    /// Never blocks on uncommitted external command buffers still owned by the
    /// caller.
    pub(crate) fn wait_until_committed_drained(&self) {
        let mut inner = self.lock_inner();
        while inner
            .in_flight
            .iter()
            .any(|entry| entry.committed && !entry.fully_retired)
        {
            inner = self
                .completed_cv
                .wait(inner)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }

    pub(crate) fn wait_until_drained(&self) {
        let mut inner = self.lock_inner();
        while !inner.in_flight.is_empty() {
            inner = self
                .completed_cv
                .wait(inner)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

pub(crate) struct InFlightCompletionGuard {
    pipelining: Arc<FramePipeliningState>,
    serial: u64,
    serial_published: bool,
    retired: bool,
    on_abnormal_drop: Option<Box<dyn FnOnce() + Send>>,
}

impl InFlightCompletionGuard {
    pub(crate) fn mark_serial_completed(&mut self) {
        if !self.serial_published {
            self.serial_published = true;
            self.pipelining.mark_serial_completed(self.serial);
        }
    }

    pub(crate) fn retire(&mut self) {
        if !self.retired {
            self.retired = true;
            self.serial_published = true;
            self.on_abnormal_drop = None;
            self.pipelining.retire(self.serial);
        }
    }
}

impl Drop for InFlightCompletionGuard {
    fn drop(&mut self) {
        if !self.retired {
            self.mark_serial_completed();
            if let Some(on_abnormal_drop) = self.on_abnormal_drop.take() {
                let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
                    on_abnormal_drop();
                }));
            }
            self.retire();
        }
    }
}

// namespace rive::ore

// class RenderPassMetal;
// class BindGroupMetal;
// class TextureMetal;
// The source forward declarations are retained for the friend relationships
// below. Each concrete type is owned by its own translation unit.

// class ContextMetal : public Context
// {
// Rust has no class inheritance. `base` is the Context base subobject and is
// kept first to preserve the source inheritance order and owner relationship.
// The concrete Metal type remains the source lite-RTTI/backend identity; it
// is not duplicated as a payload field here.
#[repr(C)]
pub struct ContextMetalMembers {
    // private:
    // friend class RenderPassMetal;
    // friend class BindGroupMetal;
    // friend class TextureMetal;
    // Rust has no friend declarations; these source access boundaries remain
    // visible here, and the owning translation units use their crate-local
    // access to the source-shaped owner.

    // id<MTLDevice> m_mtlDevice = nil;
    // Strong device owner. `None` preserves the source nil state accepted by
    // Make and retained until the context owner is dropped.
    pub(crate) m_mtlDevice: ManuallyDrop<NativeMetalDevice>,
    // id<MTLCommandQueue> m_mtlQueue = nil;
    // Strong queue owner. `None` preserves the source nil state accepted by
    // Make and retained until the context owner is dropped.
    pub(crate) m_mtlQueue: ManuallyDrop<NativeMetalQueue>,
    // id<MTLCommandBuffer> m_mtlCommandBuffer = nil;
    // Optional current recording command-buffer owner. beginFrame replaces
    // this slot; endFrame commits and clears it, and waitForGPU observes only
    // the current slot as in the pinned implementation.
    pub(crate) m_mtlCommandBuffer: ManuallyDrop<NativeMetalCommandBuffer>,
    // std::vector<rcp<BindGroup>> m_deferredBindGroups;
    pub(crate) m_deferredBindGroups: ManuallyDrop<Vec<AnyResourceHandle>>,
    // Authored `uint64_t`, represented atomically only because the Rust safety
    // adapter replaces BufferMetal's raw ContextMetal pointer with shared
    // access to this exact storage.
    pub(crate) m_currentSerial: ManuallyDrop<Arc<AtomicU64>>,
    // Exact shared_ptr<atomic<uint64_t>> completion owner.
    pub(crate) m_completedSerial: ManuallyDrop<Arc<AtomicU64>>,
}

/// Maximum cached prewarmed Metal shader libraries per `ContextMetal`.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) const MAX_PREWARMED_METAL_LIBRARIES: usize = 64;

/// Maximum cached prewarmed Metal render pipelines per `ContextMetal`.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) const MAX_PREWARMED_METAL_PIPELINES: usize = 64;

/// Maximum concurrent background worker threads compiling Metal shader
/// libraries and canonical PSOs per `ContextMetal`.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) const MAX_PREWARM_METAL_WORKERS: usize = 4;

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct SendSyncMetalDevice(pub(crate) Retained<ProtocolObject<dyn MTLDevice>>);
// SAFETY: Apple's Metal specification guarantees `MTLDevice` factory methods
// (`newLibraryWithSource:options:error:` and
// `newRenderPipelineStateWithDescriptor:error:`) are thread-safe.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
unsafe impl Send for SendSyncMetalDevice {}
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
unsafe impl Sync for SendSyncMetalDevice {}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct SendSyncMetalLibrary(pub(crate) Retained<ProtocolObject<dyn MTLLibrary>>);
// SAFETY: `MTLLibrary` is immutable once compiled and safe to retain/clone/drop
// across threads (matching `ShaderModuleMetal`).
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
unsafe impl Send for SendSyncMetalLibrary {}
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
unsafe impl Sync for SendSyncMetalLibrary {}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct SendSyncMetalPipeline(
    pub(crate) Retained<ProtocolObject<dyn MTLRenderPipelineState>>,
);
// SAFETY: `MTLRenderPipelineState` is immutable once compiled and safe to
// retain/clone/drop across threads (matching `PipelineMetal`).
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
unsafe impl Send for SendSyncMetalPipeline {}
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
unsafe impl Sync for SendSyncMetalPipeline {}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) type MetalPrewarmVertexAttrKey = (u32, u32, u8);
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) type MetalPrewarmVertexBufferKey = (u32, u8, Vec<MetalPrewarmVertexAttrKey>);
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) type MetalPrewarmColorTargetKey = (u8, u8, bool, u8, u8, u8, u8, u8, u8);

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MetalPrewarmHintKey {
    pub(crate) vertex_entry: String,
    pub(crate) fragment_entry: Option<String>,
    pub(crate) vertex_buffers: Vec<MetalPrewarmVertexBufferKey>,
    pub(crate) color_targets: Vec<MetalPrewarmColorTargetKey>,
    pub(crate) depth_format: u8,
    pub(crate) sample_count: u32,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MetalPrewarmPsoKey {
    pub(crate) vertex_library_ptr: usize,
    pub(crate) fragment_library_ptr: usize,
    pub(crate) vertex_entry: String,
    pub(crate) fragment_entry: Option<String>,
    pub(crate) vertex_buffers: Vec<MetalPrewarmVertexBufferKey>,
    pub(crate) color_targets: Vec<MetalPrewarmColorTargetKey>,
    pub(crate) depth_format: u8,
    pub(crate) sample_count: u32,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) enum MetalPrewarmLibraryState {
    Pending,
    Compiling,
    Ready(Result<SendSyncMetalLibrary, String>),
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) enum MetalPrewarmPipelineState {
    Pending,
    Compiling,
    Ready(Result<SendSyncMetalPipeline, String>),
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) enum MetalPrewarmJob {
    Library(Arc<str>),
    Pipeline {
        source: Arc<str>,
        hint: ShaderPrewarmPipelineHint,
        key: MetalPrewarmPsoKey,
    },
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct MetalShaderPrewarmerInner {
    pub(crate) libraries: HashMap<Arc<str>, MetalPrewarmLibraryState>,
    pub(crate) library_lru: VecDeque<Arc<str>>,
    pub(crate) pending_hints: HashMap<Arc<str>, Vec<ShaderPrewarmPipelineHint>>,
    pub(crate) pipelines: HashMap<MetalPrewarmPsoKey, MetalPrewarmPipelineState>,
    pub(crate) pipeline_lru: VecDeque<MetalPrewarmPsoKey>,
    pub(crate) queue: VecDeque<MetalPrewarmJob>,
    pub(crate) shutdown: bool,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct MetalShaderPrewarmerState {
    pub(crate) device: SendSyncMetalDevice,
    pub(crate) inner: Mutex<MetalShaderPrewarmerInner>,
    pub(crate) cv: Condvar,
}

/// Bounded lazy background compiler for `MTLLibrary` and canonical
/// `MTLRenderPipelineState` objects owned by a [`ContextMetal`].
///
/// Spawns zero threads until [`ContextApi::prewarmShaderSource`] is called,
/// keeps libraries strongly retained while any dependent PSO key is cached to
/// prevent pointer ABA, and joins all workers cleanly on `Drop`.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct MetalShaderPrewarmer {
    pub(crate) active: AtomicBool,
    pub(crate) state: Option<Arc<MetalShaderPrewarmerState>>,
    pub(crate) workers: Vec<JoinHandle<()>>,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl MetalShaderPrewarmer {
    pub(crate) fn new() -> Self {
        Self {
            active: AtomicBool::new(false),
            state: None,
            workers: Vec::new(),
        }
    }

    pub(crate) fn shutdown(&mut self) {
        if let Some(ref state) = self.state {
            {
                let mut inner = state
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                inner.shutdown = true;
                inner.queue.clear();
                inner.pending_hints.clear();
                inner.pipelines.clear();
                inner.pipeline_lru.clear();
                inner.libraries.clear();
                inner.library_lru.clear();
            }
            state.cv.notify_all();
        }
        for handle in self.workers.drain(..) {
            let _ = handle.join();
        }
        self.state = None;
        self.active.store(false, Ordering::Release);
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl Drop for MetalShaderPrewarmer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
pub(crate) struct MetalShaderPrewarmer;

#[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
impl MetalShaderPrewarmer {
    pub(crate) fn new() -> Self {
        Self
    }

    pub(crate) fn shutdown(&mut self) {}
}

#[repr(C)]
pub struct ContextMetal {
    pub(crate) base: ManuallyDrop<Context>,
    pub(crate) members: ManuallyDrop<ContextMetalMembers>,
    // Nonowning-behavior safety adapter: its serial Arcs alias the two exact
    // authored member allocations above; it owns no parallel serial state.
    pub(crate) m_bufferState: ManuallyDrop<Arc<BufferMetalContextState>>,
    // Bounded ring-buffered frame pipelining coordinator and committed
    // command-buffer handles for deterministic `waitForGPU()` and `Drop`
    // draining. Stored outside `m_pipelining` to prevent any reference cycle
    // with completion blocks.
    pub(crate) m_pipelining: ManuallyDrop<Arc<FramePipeliningState>>,
    pub(crate) m_inFlightCommands: ManuallyDrop<VecDeque<(u64, RetainedMetalCommandBuffer)>>,
    pub(crate) m_pendingExternalCommands: ManuallyDrop<VecDeque<(u64, RetainedMetalCommandBuffer)>>,
    pub(crate) m_lastSubmission: ManuallyDrop<Option<MetalSubmissionCompletion>>,
    pub(crate) m_external_state: ManuallyDrop<ExternalCommandBufferState>,
    pub(crate) m_shaderPrewarmer: ManuallyDrop<MetalShaderPrewarmer>,
}

impl Deref for ContextMetal {
    type Target = ContextMetalMembers;

    fn deref(&self) -> &Self::Target {
        &self.members
    }
}

impl DerefMut for ContextMetal {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.members
    }
}

impl Drop for ContextMetal {
    fn drop(&mut self) {
        // Cancel pending prewarm jobs and join background compiler workers
        // before draining GPU submissions and releasing `m_mtlDevice`.
        self.m_shaderPrewarmer.shutdown();
        // Drain every committed in-flight command buffer AND force-commit any
        // orphaned uncommitted external command buffers before tearing down the
        // Metal queue/device so GPU completion handlers always retire cleanly.
        self.drain_all_on_drop();
        unsafe {
            // The authored `~ContextMetal()` body nils these three ARC owners
            // before C++ begins automatic reverse member destruction.
            #[cfg(test)]
            crate::gpu_resource::record_resource_drop_stage("ContextMetal.commandBuffer");
            *self.m_mtlCommandBuffer = None;
            #[cfg(test)]
            crate::gpu_resource::record_resource_drop_stage("ContextMetal.queue");
            *self.m_mtlQueue = None;
            #[cfg(test)]
            crate::gpu_resource::record_resource_drop_stage("ContextMetal.device");
            *self.m_mtlDevice = None;

            // C++ now performs automatic reverse member destruction. Release
            // the Rust safety adapters first because they are declared after
            // the exact source aggregate, then tear that aggregate down in
            // reverse.
            ManuallyDrop::drop(&mut self.m_shaderPrewarmer);
            ManuallyDrop::drop(&mut self.m_external_state);
            ManuallyDrop::drop(&mut self.m_lastSubmission);
            ManuallyDrop::drop(&mut self.m_pendingExternalCommands);
            ManuallyDrop::drop(&mut self.m_inFlightCommands);
            ManuallyDrop::drop(&mut self.m_pipelining);
            #[cfg(test)]
            crate::gpu_resource::record_resource_drop_stage("ContextMetal.bufferStateAdapter");
            ManuallyDrop::drop(&mut self.m_bufferState);
            #[cfg(test)]
            crate::gpu_resource::record_resource_drop_stage("ContextMetal.completedSerial");
            ManuallyDrop::drop(&mut self.m_completedSerial);
            #[cfg(test)]
            crate::gpu_resource::record_resource_drop_stage("ContextMetal.currentSerial");
            ManuallyDrop::drop(&mut self.m_currentSerial);
            #[cfg(test)]
            crate::gpu_resource::record_resource_drop_stage("ContextMetal.deferredBindGroups");
            ManuallyDrop::drop(&mut self.m_deferredBindGroups);
            ManuallyDrop::drop(&mut self.m_mtlCommandBuffer);
            ManuallyDrop::drop(&mut self.m_mtlQueue);
            ManuallyDrop::drop(&mut self.m_mtlDevice);
            #[cfg(test)]
            crate::gpu_resource::record_resource_drop_stage("ContextMetal.base");
            ManuallyDrop::drop(&mut self.base);
        }
    }
}

impl ContextMetal {
    // public:

    // static std::unique_ptr<ContextMetal> Make(id<MTLDevice> device,
    //                                           id<MTLCommandQueue> queue);
    // Rust spelling of the owning unique_ptr return is
    // `Option<Box<ContextMetal>>`; nullable device and queue arguments remain
    // `NativeMetalDevice` / `NativeMetalQueue` in the source-shaped factory.

    // ~ContextMetal() override;
    // The paired ore_context_metal.mm translation owns the explicit release
    // of the current command buffer, queue, and device. Rust's default drop
    // glue releases all retained handles and source-owned state.

    // rcp<Buffer> makeBuffer(const BufferDesc& desc) override;
    // rcp<Texture> makeTexture(const TextureDesc& desc) override;
    // rcp<TextureView> makeTextureView(const TextureViewDesc& desc) override;
    // rcp<Sampler> makeSampler(const SamplerDesc& desc) override;
    // rcp<ShaderModule> makeShaderModule(const ShaderModuleDesc& desc) override;
    // rcp<BindGroupLayout> makeBindGroupLayout(
    //     const BindGroupLayoutDesc& desc) override;
    // rcp<Pipeline> makePipeline(const PipelineDesc& desc,
    //                            std::string* outError = nullptr) override;
    // rcp<BindGroup> makeBindGroup(const BindGroupDesc& desc) override;

    // std::unique_ptr<RenderPass> beginRenderPass(
    //     const RenderPassDesc& desc,
    //     std::string* outError = nullptr) override;
    // The source nullable result remains an optional owning pass. The paired
    // Metal implementation preserves its non-null command-buffer assertion
    // seam when constructing a render pass.

    // void beginFrame(const FrameDescriptor&) override;
    // void endFrame() override;
    // void waitForGPU() override;

    // rcp<TextureView> wrapCanvasTexture(gpu::RenderCanvas* canvas) override;
    // rcp<TextureView> wrapRiveTexture(gpu::Texture* gpuTex,
    //                                  uint32_t width,
    //                                  uint32_t height) override;

    // ShaderTarget shaderTarget() const override { return ShaderTarget::msl; }
    pub fn shaderTarget(&self) -> ShaderTarget {
        ShaderTarget::msl
    }

    // Buffer versioning serials. currentSerial is the command buffer being
    // recorded. completedSerial is the highest the GPU has finished, so a
    // backing at or below it can be recycled. See ore_buffer_metal.mm.
    // uint64_t currentSerial() const { return m_currentSerial; }
    pub fn currentSerial(&self) -> u64 {
        self.m_currentSerial.load(Ordering::Relaxed)
    }

    // uint64_t completedSerial() const
    // {
    //     return m_completedSerial->load(std::memory_order_acquire);
    // }
    pub fn completedSerial(&self) -> u64 {
        self.m_completedSerial.load(Ordering::Acquire)
    }

    /// Configured maximum number of simultaneously in-flight Metal frames.
    pub fn max_in_flight_frames(&self) -> usize {
        self.m_pipelining.max_in_flight()
    }

    /// Current number of committed Metal frames still executing on the GPU.
    pub fn in_flight_frames(&self) -> usize {
        self.m_pipelining.in_flight_count()
    }

    /// Number of finalized external command-buffer frames awaiting caller commit.
    pub fn pending_external_frames(&self) -> usize {
        self.m_pipelining.pending_external_count()
    }

    /// Returns true if an active ORE frame is currently recording onto a
    /// caller-owned external command buffer.
    pub fn is_recording_external_command_buffer(&self) -> bool {
        matches!(&*self.m_external_state, ExternalCommandBufferState::Recording)
            && self.m_mtlCommandBuffer.is_some()
    }

    /// Returns true if an external command buffer was opened for an earlier ORE
    /// slice in the current display frame and is suspended awaiting either
    /// another ORE slice or finalization before commit.
    pub fn is_suspended_external_command_buffer(&self) -> bool {
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        {
            matches!(
                &*self.m_external_state,
                ExternalCommandBufferState::Suspended(_)
            )
        }
        #[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
        {
            false
        }
    }

    /// Returns true if ORE's active or suspended external command buffer is
    /// `command_buffer`.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn is_external_command_buffer_matching(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    ) -> bool {
        match &*self.m_external_state {
            ExternalCommandBufferState::Recording => self
                .m_mtlCommandBuffer
                .as_ref()
                .is_some_and(|cb| Retained::as_ptr(cb) == std::ptr::from_ref(command_buffer)),
            ExternalCommandBufferState::Suspended(cb) => {
                Retained::as_ptr(cb) == std::ptr::from_ref(command_buffer)
            }
            ExternalCommandBufferState::None => false,
        }
    }

    /// Total number of times frame admission blocked in `wait_for_slot()`
    /// waiting for an in-flight GPU frame to retire.
    pub fn slot_wait_count(&self) -> u64 {
        self.m_pipelining.slot_wait_count()
    }

    /// Returns a lightweight cloneable bridge allowing `MechanicalRenderContext`
    /// to report shared Rive command-buffer and adopted-texture hazard state
    /// into ORE's pipelining coordinator without borrowing `RefCell<ContextMetal>`.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn external_rive_hazard_bridge(&self) -> ExternalRiveHazardBridge {
        ExternalRiveHazardBridge {
            pipelining: Arc::clone(&*self.m_pipelining),
        }
    }

    /// Promotes any finalized external command buffers that have now been
    /// committed by the caller into the committed in-flight set so `waitForGPU`,
    /// `wait_for_slot`, and `TextureMetal::waitForInFlightReads` fence on them.
    pub fn notify_external_command_buffers_committed(&mut self) {
        self.promote_committed_external_commands();
    }

    pub(crate) fn promote_committed_external_commands(&mut self) {
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        {
            let mut still_pending = VecDeque::new();
            while let Some((serial, cb)) = self.m_pendingExternalCommands.pop_front() {
                if cb.status() != MTLCommandBufferStatus::NotEnqueued {
                    self.m_pipelining.mark_serial_committed(serial);
                    self.m_inFlightCommands.push_back((serial, cb));
                } else {
                    still_pending.push_back((serial, cb));
                }
            }
            *self.m_pendingExternalCommands = still_pending;
        }
    }

    /// Peak concurrent in-flight frame count observed on this context.
    pub fn peak_in_flight_frames(&self) -> usize {
        self.m_pipelining.peak_in_flight()
    }

    /// Returns whether any committed ORE command buffer on this context has
    /// failed asynchronously.
    pub fn has_async_gpu_error(&self) -> bool {
        self.m_pipelining.has_error()
    }

    /// Consumes the first unreported asynchronous ORE command-buffer failure,
    /// if any, while keeping `has_async_gpu_error()` latched.
    pub fn take_async_gpu_error(&self) -> Option<String> {
        self.m_pipelining.take_error()
    }

    /// Installs an optional callback invoked whenever an ORE command buffer
    /// fails asynchronously (including when `endFrame()` discards its token).
    pub fn set_async_error_hook(&self, hook: Option<Arc<dyn Fn(String) + Send + Sync>>) {
        self.m_pipelining.set_error_hook(hook);
    }

    /// Takes the completion token produced by the most recent `endFrame()` /
    /// `end_frame_with_completion()` call on this context, if any.
    pub fn take_last_submission(&mut self) -> Option<MetalSubmissionCompletion> {
        self.m_lastSubmission.take()
    }

    pub(crate) fn prune_retired_commands(&mut self) {
        self.promote_committed_external_commands();
        // Prune only after `retire()` has published the product completion
        // result, so `waitForGPU()` / `Drop` never skip a command whose handler
        // published `completedSerial` but has not finished publishing `result()`.
        let retired = self.m_pipelining.retired_serial();
        while self
            .m_inFlightCommands
            .front()
            .is_some_and(|(serial, _)| *serial <= retired)
        {
            self.m_inFlightCommands.pop_front();
        }
        while self
            .m_pendingExternalCommands
            .front()
            .is_some_and(|(serial, _)| *serial <= retired)
        {
            self.m_pendingExternalCommands.pop_front();
        }
    }

    /// Drains strictly *committed* in-flight command buffers. Never commits
    /// uncommitted external command buffers still owned by the caller (e.g., a
    /// live `SharedFrameCommandBuffer` still recording offscreen canvases).
    pub(crate) fn drain_committed_in_flight(&mut self) {
        self.promote_committed_external_commands();
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        {
            while let Some((_serial, command_buffer)) = self.m_inFlightCommands.pop_front() {
                if command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                    command_buffer.waitUntilCompleted();
                }
            }
        }
        #[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
        {
            self.m_inFlightCommands.clear();
        }
        self.m_pipelining.wait_until_committed_drained();
    }

    /// Teardown-only drain used by `Drop`: drains committed frames and
    /// force-commits any orphaned `NotEnqueued` external command buffers so
    /// completion handlers retire cleanly without deadlocking.
    pub(crate) fn drain_all_on_drop(&mut self) {
        self.m_pipelining.clear_active_recording_cb();
        *self.m_external_state = ExternalCommandBufferState::None;
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        self.m_pipelining.drain_committed_rive_cbs();
        self.drain_committed_in_flight();
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        {
            while let Some((serial, command_buffer)) = self.m_pendingExternalCommands.pop_front() {
                if command_buffer.status() == MTLCommandBufferStatus::NotEnqueued {
                    command_buffer.commit();
                }
                self.m_pipelining.mark_serial_committed(serial);
                if command_buffer.status() != MTLCommandBufferStatus::NotEnqueued {
                    command_buffer.waitUntilCompleted();
                }
            }
        }
        #[cfg(not(all(target_vendor = "apple", feature = "metal-backend")))]
        {
            self.m_pendingExternalCommands.clear();
        }
        self.m_pipelining.wait_until_drained();
    }

    // id<MTLDevice> device() const { return m_mtlDevice; }
    // Returning the alias clones the strong ARC-equivalent owner, preserving
    // the source nullable handle result.
    pub fn device(&self) -> NativeMetalDevice {
        (*self.m_mtlDevice).clone()
    }

    // ContextMetal(const ContextMetal&) = delete;
    // ContextMetal& operator=(const ContextMetal&) = delete;
    // Rust's ContextMetal has no Clone implementation; ordinary moves remain
    // the only transfer operation for this source-shaped owner.

    // private:

    // ContextMetal() : Context(nullptr) {}
    pub(crate) fn new() -> Self {
        Self::with_max_in_flight(MAX_IN_FLIGHT_FRAMES)
    }

    pub(crate) fn with_max_in_flight(max_in_flight_frames: usize) -> Self {
        let base = Context::new(Features::default(), None);
        let errorSink: Arc<dyn BufferErrorSink> = base.state.clone();
        let currentSerial = Arc::new(AtomicU64::new(0));
        let completedSerial = Arc::new(AtomicU64::new(0));
        let bufferState = BufferMetalContextState::fromSerials(
            currentSerial.clone(),
            completedSerial.clone(),
            Some(Arc::downgrade(&errorSink)),
        );
        let pipelining = FramePipeliningState::new(completedSerial.clone(), max_in_flight_frames);
        Self {
            base: ManuallyDrop::new(base),
            members: ManuallyDrop::new(ContextMetalMembers {
                m_mtlDevice: ManuallyDrop::new(None),
                m_mtlQueue: ManuallyDrop::new(None),
                m_mtlCommandBuffer: ManuallyDrop::new(None),
                m_deferredBindGroups: ManuallyDrop::new(Vec::new()),
                m_currentSerial: ManuallyDrop::new(currentSerial),
                m_completedSerial: ManuallyDrop::new(completedSerial),
            }),
            m_bufferState: ManuallyDrop::new(bufferState),
            m_pipelining: ManuallyDrop::new(pipelining),
            m_inFlightCommands: ManuallyDrop::new(VecDeque::with_capacity(
                max_in_flight_frames.max(1),
            )),
            m_pendingExternalCommands: ManuallyDrop::new(VecDeque::new()),
            m_lastSubmission: ManuallyDrop::new(None),
            m_external_state: ManuallyDrop::new(ExternalCommandBufferState::None),
            m_shaderPrewarmer: ManuallyDrop::new(MetalShaderPrewarmer::new()),
        }
    }

    // Metal implementation helpers — defined in ore_context_metal.mm.
    // The public make*/begin*/wrap* overrides delegate to these.
    // void mtlPopulateFeatures(id<MTLDevice> device);
    // rcp<Buffer> mtlMakeBuffer(const BufferDesc& desc);
    // rcp<Texture> mtlMakeTexture(const TextureDesc& desc);
    // rcp<TextureView> mtlMakeTextureView(const TextureViewDesc& desc);
    // rcp<Sampler> mtlMakeSampler(const SamplerDesc& desc);
    // rcp<ShaderModule> mtlMakeShaderModule(const ShaderModuleDesc& desc);
    // rcp<Pipeline> mtlMakePipeline(const PipelineDesc& desc,
    //                               std::string* outError);
    // rcp<BindGroup> mtlMakeBindGroup(const BindGroupDesc& desc);
    // std::unique_ptr<RenderPass> mtlBeginRenderPass(
    //     const RenderPassDesc& desc,
    //     std::string* outError);
    // rcp<TextureView> mtlWrapCanvasTexture(gpu::RenderCanvas* canvas);
}

// } // namespace rive::ore
