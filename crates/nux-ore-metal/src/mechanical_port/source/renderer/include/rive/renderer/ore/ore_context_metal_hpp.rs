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
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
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
#[inline]
pub(crate) fn is_command_buffer_committed(status: MTLCommandBufferStatus) -> bool {
    !matches!(
        status,
        MTLCommandBufferStatus::NotEnqueued | MTLCommandBufferStatus::Enqueued
    )
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) fn command_buffer_completion_result_from_status(
    status: MTLCommandBufferStatus,
    error: Option<String>,
) -> Result<(), String> {
    if status == MTLCommandBufferStatus::Completed {
        Ok(())
    } else {
        Err(error
            .unwrap_or_else(|| format!("Metal command buffer completed with status {status:?}")))
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) enum UncommittedTextureHazard {
    None,
    ActiveCommandBuffer {
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        external_rive_cb: bool,
    },
    ActiveRenderPass,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
#[derive(Default)]
struct ExternalRiveHazardInner {
    /// Live adopted `RiveRenderImage` refcounts keyed by root `MTLTexture` pointer.
    live_adopted_refcounts: HashMap<usize, usize>,
    /// Adopted or blitted texture identities dropped/uploaded during the current
    /// uncommitted Rive `SharedFrameCommandBuffer`. Promoted into
    /// `retiring_until_cb` when that CB commits, or cleared if discarded empty.
    pending_uncommitted_textures: HashSet<usize>,
    /// Retired adopted or blitted texture identities fenced until a specific
    /// committed Rive CB completes (pruned as soon as that CB finishes).
    retiring_until_cb: Vec<(usize, SendSyncMetalCommandBuffer)>,
    uncommitted_rive_cb: Option<SendSyncMetalCommandBuffer>,
    committed_rive_cbs: VecDeque<SendSyncMetalCommandBuffer>,
}

/// Shared hazard tracker between `MechanicalRenderContext` (Rive) and
/// `ORE::ContextMetal` created eagerly before ORE exists so early
/// `adopt_metal_image_texture` registrations are never missed, unrelated ORE
/// textures never suffer false Rive hazards, and adopted texture identities
/// retire cleanly as soon as their owners and in-flight GPU CBs release.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
#[derive(Clone, Default)]
pub struct ExternalRiveHazardTracker {
    inner: Arc<Mutex<ExternalRiveHazardInner>>,
}

/// RAII lease attached to an adopted `RiveRenderImageHandle` that retires its
/// root `MTLTexture` identity once the last image owner drops and any active or
/// in-flight Rive command buffers referencing it complete.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub struct AdoptedTextureLease {
    tracker: ExternalRiveHazardTracker,
    texture_id: usize,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl Drop for AdoptedTextureLease {
    fn drop(&mut self) {
        self.tracker.release_adopted_texture(self.texture_id);
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl ExternalRiveHazardTracker {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock_inner(&self) -> MutexGuard<'_, ExternalRiveHazardInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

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

    fn prune_completed(inner: &mut ExternalRiveHazardInner) {
        inner.committed_rive_cbs.retain(|entry| {
            !matches!(
                entry.0.status(),
                MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
            )
        });
        inner.retiring_until_cb.retain(|(_, cb)| {
            !matches!(
                cb.0.status(),
                MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
            )
        });
    }

    /// Acquires a live adoption lease for `texture`'s root `MTLTexture`
    /// identity. While this lease is alive (or while its retiring CB is still
    /// executing on the GPU), ORE `TextureMetal::uploadImpl` fences against
    /// uncommitted and committed Rive command buffers.
    pub fn acquire_adopted_texture(
        &self,
        texture: &ProtocolObject<dyn MTLTexture>,
    ) -> AdoptedTextureLease {
        let texture_id = Self::root_texture_identity(texture);
        if texture_id != 0 {
            let mut inner = self.lock_inner();
            Self::prune_completed(&mut inner);
            let count = inner.live_adopted_refcounts.entry(texture_id).or_insert(0);
            *count = count.saturating_add(1);
        }
        AdoptedTextureLease {
            tracker: self.clone(),
            texture_id,
        }
    }

    fn release_adopted_texture(&self, texture_id: usize) {
        if texture_id == 0 {
            return;
        }
        let mut inner = self.lock_inner();
        Self::prune_completed(&mut inner);
        if let Some(count) = inner.live_adopted_refcounts.get_mut(&texture_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                inner.live_adopted_refcounts.remove(&texture_id);
                // Always retain the identity in `pending_uncommitted_textures`
                // until the next Rive command buffer commits (even if
                // `uncommitted_rive_cb` is not yet registered!), because a
                // caller may drop `Box<dyn RenderImage>` after `draw_image`
                // while `RiveRenderer`'s draw list still retains the texture
                // before `finish()` registers `uncommitted_rive_cb`.
                inner.pending_uncommitted_textures.insert(texture_id);
                if let Some(latest_cb) = inner.committed_rive_cbs.back().map(|cb| cb.0.clone()) {
                    inner
                        .retiring_until_cb
                        .push((texture_id, SendSyncMetalCommandBuffer(latest_cb)));
                }
            }
        }
    }

    pub(crate) fn record_blitted_texture(&self, texture_id: usize) {
        if texture_id == 0 {
            return;
        }
        let mut inner = self.lock_inner();
        inner.pending_uncommitted_textures.insert(texture_id);
    }

    /// Records or clears the currently open uncommitted `SharedFrameCommandBuffer`
    /// that already has at least one Rive flush encoded onto it.
    pub fn set_uncommitted_rive_cb(
        &self,
        command_buffer: Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>>,
    ) {
        let mut inner = self.lock_inner();
        inner.uncommitted_rive_cb = command_buffer.map(SendSyncMetalCommandBuffer);
        Self::prune_completed(&mut inner);
    }

    /// Clears the uncommitted Rive CB if it matches `command_buffer` (used when
    /// an empty uncommitted batch is discarded without committing).
    pub fn clear_uncommitted_rive_cb_if_matching(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    ) {
        let mut inner = self.lock_inner();
        if inner.uncommitted_rive_cb.as_ref().is_some_and(|existing| {
            Retained::as_ptr(&existing.0) == std::ptr::from_ref(command_buffer)
        }) {
            inner.uncommitted_rive_cb = None;
            inner.pending_uncommitted_textures.clear();
        }
        Self::prune_completed(&mut inner);
    }

    /// Promotes a committed Rive command buffer into the in-flight Rive CB set,
    /// preserving any uncommitted blitted/retiring texture fences on that exact
    /// command buffer BEFORE pruning already-completed older CBs.
    pub fn record_committed_rive_cb(
        &self,
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
    ) {
        let mut inner = self.lock_inner();
        let was_uncommitted = inner.uncommitted_rive_cb.as_ref().is_some_and(|existing| {
            Retained::as_ptr(&existing.0) == Retained::as_ptr(&command_buffer)
        });
        if was_uncommitted {
            inner.uncommitted_rive_cb = None;
        }
        let pending_textures = core::mem::take(&mut inner.pending_uncommitted_textures);
        let status = command_buffer.status();
        let in_flight = is_command_buffer_committed(status)
            && !matches!(
                status,
                MTLCommandBufferStatus::Completed | MTLCommandBufferStatus::Error
            );
        if in_flight {
            for tex_id in pending_textures {
                inner.retiring_until_cb.push((
                    tex_id,
                    SendSyncMetalCommandBuffer(command_buffer.clone()),
                ));
            }
            inner
                .committed_rive_cbs
                .push_back(SendSyncMetalCommandBuffer(command_buffer));
        }
        Self::prune_completed(&mut inner);
    }

    pub(crate) fn uncommitted_cb_for_exposed_texture(
        &self,
        texture_id: usize,
    ) -> Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        if texture_id == 0 {
            return None;
        }
        let mut inner = self.lock_inner();
        Self::prune_completed(&mut inner);
        let exposed = inner.live_adopted_refcounts.contains_key(&texture_id)
            || inner.pending_uncommitted_textures.contains(&texture_id)
            || inner
                .retiring_until_cb
                .iter()
                .any(|(id, _)| *id == texture_id);
        if !exposed {
            return None;
        }
        inner
            .uncommitted_rive_cb
            .as_ref()
            .filter(|cb| !is_command_buffer_committed(cb.0.status()))
            .map(|cb| cb.0.clone())
    }

    pub(crate) fn wait_for_committed_reads(&self, texture_id: usize) {
        if texture_id == 0 {
            return;
        }
        let pending: Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>> = {
            let mut inner = self.lock_inner();
            Self::prune_completed(&mut inner);
            let live_or_pending = inner.live_adopted_refcounts.contains_key(&texture_id)
                || inner.pending_uncommitted_textures.contains(&texture_id);
            if live_or_pending {
                inner
                    .committed_rive_cbs
                    .iter()
                    .filter(|entry| is_command_buffer_committed(entry.0.status()))
                    .map(|entry| entry.0.clone())
                    .collect()
            } else {
                inner
                    .retiring_until_cb
                    .iter()
                    .filter(|(id, cb)| *id == texture_id && is_command_buffer_committed(cb.0.status()))
                    .map(|(_, cb)| cb.0.clone())
                    .collect()
            }
        };
        if pending.is_empty() {
            return;
        }
        for cb in pending {
            if is_command_buffer_committed(cb.status()) {
                cb.waitUntilCompleted();
            }
        }
        let mut inner = self.lock_inner();
        Self::prune_completed(&mut inner);
    }

    pub(crate) fn drain_committed(&self) {
        let pending: Vec<Retained<ProtocolObject<dyn MTLCommandBuffer>>> = {
            let mut inner = self.lock_inner();
            inner.uncommitted_rive_cb = None;
            inner.pending_uncommitted_textures.clear();
            Self::prune_completed(&mut inner);
            let mut cbs: Vec<_> = inner
                .committed_rive_cbs
                .drain(..)
                .map(|entry| entry.0)
                .collect();
            for (_, cb) in inner.retiring_until_cb.drain(..) {
                cbs.push(cb.0);
            }
            cbs
        };
        for cb in pending {
            if is_command_buffer_committed(cb.status()) {
                cb.waitUntilCompleted();
            }
        }
    }

    #[cfg(test)]
    pub fn tracked_adopted_count_for_test(&self) -> usize {
        let mut inner = self.lock_inner();
        Self::prune_completed(&mut inner);
        inner
            .live_adopted_refcounts
            .len()
            .saturating_add(inner.pending_uncommitted_textures.len())
            .saturating_add(inner.retiring_until_cb.len())
    }
}

/// Lock-free-to-acquire handle allowing `MechanicalRenderContext` to finalize
/// a **suspended** ORE external command buffer and promote committed external
/// command buffers even while a caller holds a `Factory::ore()` `RefCell` borrow.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
#[derive(Clone)]
pub struct ExternalBatchFinalizer {
    pipelining: Arc<FramePipeliningState>,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl ExternalBatchFinalizer {
    /// Finalizes the suspended external ORE frame on `command_buffer` (installing
    /// ORE's single completion handler without committing) if ORE is currently
    /// suspended on that exact command buffer. Returns `None` if ORE is not
    /// suspended on `command_buffer`.
    pub fn finalize_suspended_external_cb(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    ) -> Option<MetalSubmissionCompletion> {
        let (serial, cb, deferred) = self
            .pipelining
            .take_suspended_external_matching(command_buffer)?;
        let (submission, _) = self.pipelining.finalize_metal_command_buffer(
            serial,
            cb,
            deferred,
            false,
        );
        Some(submission)
    }

    /// Promotes any finalized external command buffers that have now been
    /// committed by the caller into ORE's committed in-flight set.
    pub fn notify_external_command_buffers_committed(&self) {
        self.pipelining.promote_committed_external_commands();
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
type SuspendedExternalPayload = (u64, RetainedMetalCommandBuffer, Vec<AnyResourceHandle>);

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
type SubmittedMetalCommand = (u64, RetainedMetalCommandBuffer);

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
struct SuspendedExternalState {
    serial: u64,
    command_buffer: SendSyncMetalCommandBuffer,
    deferred_bind_groups: Vec<AnyResourceHandle>,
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
    suspended_external: Option<SuspendedExternalState>,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pending_external_commands: VecDeque<(u64, SendSyncMetalCommandBuffer)>,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    promoted_external_commands: VecDeque<(u64, SendSyncMetalCommandBuffer)>,
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    rive_hazard_tracker: Option<ExternalRiveHazardTracker>,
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
                suspended_external: None,
                #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
                pending_external_commands: VecDeque::new(),
                #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
                promoted_external_commands: VecDeque::new(),
                #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
                rive_hazard_tracker: None,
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
    pub(crate) fn attach_rive_hazard_tracker(&self, tracker: Option<ExternalRiveHazardTracker>) {
        self.lock_inner().rive_hazard_tracker = tracker;
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn record_blitted_rive_texture(&self, texture_id: usize) {
        let tracker = self.lock_inner().rive_hazard_tracker.clone();
        if let Some(tracker) = tracker {
            tracker.record_blitted_texture(texture_id);
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn store_suspended_external(
        &self,
        serial: u64,
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        deferred_bind_groups: Vec<AnyResourceHandle>,
    ) {
        self.lock_inner().suspended_external = Some(SuspendedExternalState {
            serial,
            command_buffer: SendSyncMetalCommandBuffer(command_buffer),
            deferred_bind_groups,
        });
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn has_suspended_external(&self) -> bool {
        self.lock_inner().suspended_external.is_some()
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn suspended_external_matches(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    ) -> bool {
        self.lock_inner()
            .suspended_external
            .as_ref()
            .is_some_and(|state| {
                Retained::as_ptr(&state.command_buffer.0) == std::ptr::from_ref(command_buffer)
            })
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn suspended_external_cb_clone(
        &self,
    ) -> Option<Retained<ProtocolObject<dyn MTLCommandBuffer>>> {
        self.lock_inner()
            .suspended_external
            .as_ref()
            .map(|state| state.command_buffer.0.clone())
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn take_suspended_external_matching(
        &self,
        command_buffer: &ProtocolObject<dyn MTLCommandBuffer>,
    ) -> Option<SuspendedExternalPayload> {
        let mut inner = self.lock_inner();
        let matches = inner
            .suspended_external
            .as_ref()
            .is_some_and(|state| {
                Retained::as_ptr(&state.command_buffer.0) == std::ptr::from_ref(command_buffer)
            });
        if !matches {
            return None;
        }
        let state = inner.suspended_external.take()?;
        if inner.active_recording_cb.as_ref().is_some_and(|(_, cb)| {
            Retained::as_ptr(&cb.0) == Retained::as_ptr(&state.command_buffer.0)
        }) {
            inner.active_recording_cb = None;
        }
        Some((
            state.serial,
            state.command_buffer.0,
            state.deferred_bind_groups,
        ))
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn take_any_suspended_external(&self) -> Option<SuspendedExternalPayload> {
        let mut inner = self.lock_inner();
        let state = inner.suspended_external.take()?;
        if inner.active_recording_cb.as_ref().is_some_and(|(_, cb)| {
            Retained::as_ptr(&cb.0) == Retained::as_ptr(&state.command_buffer.0)
        }) {
            inner.active_recording_cb = None;
        }
        Some((
            state.serial,
            state.command_buffer.0,
            state.deferred_bind_groups,
        ))
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn clear_suspended_external_on_drop(&self) {
        let mut inner = self.lock_inner();
        inner.active_recording_cb = None;
        inner.suspended_external = None;
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn finalize_metal_command_buffer(
        self: &Arc<Self>,
        finished_serial: u64,
        command_buffer: Retained<ProtocolObject<dyn MTLCommandBuffer>>,
        deferred_bind_groups: Vec<AnyResourceHandle>,
        commit: bool,
    ) -> (MetalSubmissionCompletion, Option<SubmittedMetalCommand>) {
        let deferred_bind_groups = Arc::new(Mutex::new(deferred_bind_groups));
        if is_command_buffer_committed(command_buffer.status()) {
            // Metal forbids `addCompletedHandler:` once committed (`>= Committed`).
            // Wait synchronously so deferred bind groups never drop ahead of GPU
            // completion, advance serial retirement, and report an error.
            command_buffer.waitUntilCompleted();
            deferred_bind_groups
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clear();
            let mut guard = self.record_submitted_with_state(finished_serial, true, None);
            guard.mark_serial_completed();
            let message =
                "Metal external command buffer was already committed before ORE finalization"
                    .to_owned();
            self.record_error(message.clone());
            let submission = MetalSubmissionCompletion::new();
            submission.complete(Err(message));
            guard.retire();
            return (submission, None);
        }
        let submission = MetalSubmissionCompletion::new();
        let submission_for_handler = submission.clone();
        let submission_for_drop = submission.clone();
        let pipelining_for_handler = Arc::clone(self);
        let pipelining_for_drop = Arc::clone(self);
        let in_flight_guard = Mutex::new(Some(self.record_submitted_with_state(
            finished_serial,
            commit,
            Some(Box::new(move || {
                let message =
                    "Metal command buffer completion handler dropped without invocation".to_owned();
                pipelining_for_drop.record_error(message.clone());
                submission_for_drop.complete(Err(message));
            })),
        )));

        let completion = block2::RcBlock::new(
            move |command_buffer: std::ptr::NonNull<
                ProtocolObject<dyn objc2_metal::MTLCommandBuffer>,
            >| {
                // SAFETY: Metal supplies the live command buffer for the
                // duration of its copied completion block.
                let command_buffer = unsafe { command_buffer.as_ref() };
                let result = command_buffer_completion_result_from_status(
                    command_buffer.status(),
                    command_buffer
                        .error()
                        .map(|error| format!("Metal command buffer failed: {error:?}")),
                );
                if let Err(ref error) = result {
                    pipelining_for_handler.record_error(error.clone());
                }
                let taken_guard = in_flight_guard
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
                {
                    let mut deferred = deferred_bind_groups
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    deferred.clear();
                }
                if let Some(mut guard) = taken_guard {
                    guard.mark_serial_completed();
                    submission_for_handler.complete(result);
                    guard.retire();
                } else {
                    submission_for_handler.complete(result);
                }
            },
        );
        // Metal allows `addCompletedHandler:` on both `NotEnqueued` and
        // `Enqueued` command buffers; every captured owner is retained until
        // Metal invokes the block.
        unsafe {
            command_buffer.addCompletedHandler(std::ptr::from_ref(&*completion).cast_mut());
        }
        if commit {
            command_buffer.commit();
            (submission, Some((finished_serial, command_buffer)))
        } else {
            self.lock_inner()
                .pending_external_commands
                .push_back((finished_serial, SendSyncMetalCommandBuffer(command_buffer)));
            (submission, None)
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn promote_committed_external_commands(&self) {
        let mut inner = self.lock_inner();
        let mut still_pending = VecDeque::new();
        let mut newly_committed_serials = Vec::new();
        while let Some((serial, cb)) = inner.pending_external_commands.pop_front() {
            if is_command_buffer_committed(cb.0.status()) {
                newly_committed_serials.push(serial);
                inner.promoted_external_commands.push_back((serial, cb));
            } else {
                still_pending.push_back((serial, cb));
            }
        }
        inner.pending_external_commands = still_pending;
        for serial in newly_committed_serials {
            if let Some(entry) = inner.in_flight.iter_mut().find(|e| e.serial == serial) {
                entry.committed = true;
            }
            let occupancy = Self::committed_fifo_occupancy(&inner);
            inner.peak_in_flight = inner.peak_in_flight.max(occupancy);
        }
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn take_promoted_external_commands(
        &self,
    ) -> Vec<(u64, Retained<ProtocolObject<dyn MTLCommandBuffer>>)> {
        self.promote_committed_external_commands();
        let mut inner = self.lock_inner();
        let retired = inner.retired_serial;
        inner
            .pending_external_commands
            .retain(|(serial, _)| *serial > retired);
        inner
            .promoted_external_commands
            .drain(..)
            .filter(|(serial, _)| *serial > retired)
            .map(|(serial, cb)| (serial, cb.0))
            .collect()
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn take_pending_external_commands_for_drop(
        &self,
    ) -> Vec<(u64, Retained<ProtocolObject<dyn MTLCommandBuffer>>)> {
        let mut inner = self.lock_inner();
        let mut all: Vec<_> = inner
            .promoted_external_commands
            .drain(..)
            .map(|(serial, cb)| (serial, cb.0))
            .collect();
        all.extend(
            inner
                .pending_external_commands
                .drain(..)
                .map(|(serial, cb)| (serial, cb.0)),
        );
        all
    }

    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn drain_committed_rive_cbs(&self) {
        let tracker = self.lock_inner().rive_hazard_tracker.clone();
        if let Some(tracker) = tracker {
            tracker.drain_committed();
        }
    }

    /// Checks whether `texture_id` has an uncommitted intra-CB ordering hazard
    /// on either ORE's active/suspended command buffer OR (strictly for
    /// textures exposed to Rive) an uncommitted shared Rive command buffer, so
    /// `TextureMetal::uploadImpl` can serialize CPU pixel uploads via a GPU
    /// blit encoder rather than racing earlier passes with CPU `replaceRegion`.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub(crate) fn check_uncommitted_texture_hazard(
        &self,
        texture_id: usize,
    ) -> UncommittedTextureHazard {
        if texture_id == 0 {
            return UncommittedTextureHazard::None;
        }
        let (active_render_passes, tracker) = {
            let inner = self.lock_inner();
            let used_serial = inner.texture_use_serials.get(&texture_id).copied();
            if let Some(use_serial) = used_serial {
                if let Some((active_serial, ref active_cb)) = inner.active_recording_cb
                    && use_serial == active_serial
                    && !is_command_buffer_committed(active_cb.0.status())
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
                // Also preserve ordering against finalized-but-uncommitted
                // external command buffers (`end_frame_external()` called
                // before caller commits): a CPU `replaceRegion` would be
                // clobbered when an earlier blit/pass on that CB executes.
                if let Some((_, pending_cb)) = inner
                    .pending_external_commands
                    .iter()
                    .rev()
                    .find(|(serial, cb)| {
                        *serial == use_serial && !is_command_buffer_committed(cb.0.status())
                    })
                {
                    return if inner.active_render_passes > 0 {
                        UncommittedTextureHazard::ActiveRenderPass
                    } else {
                        UncommittedTextureHazard::ActiveCommandBuffer {
                            command_buffer: pending_cb.0.clone(),
                            external_rive_cb: false,
                        }
                    };
                }
            }
            (inner.active_render_passes, inner.rive_hazard_tracker.clone())
        };
        if let Some(tracker) = tracker
            && let Some(rive_cb) = tracker.uncommitted_cb_for_exposed_texture(texture_id)
        {
            return if active_render_passes > 0 {
                UncommittedTextureHazard::ActiveRenderPass
            } else {
                UncommittedTextureHazard::ActiveCommandBuffer {
                    command_buffer: rive_cb,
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
            let tracker = inner.rive_hazard_tracker.clone();
            drop(inner);
            if let Some(tracker) = tracker {
                tracker.wait_for_committed_reads(texture_id);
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
/// Sized to accommodate coexisting 2D shader hooks, built-in CSS filter /
/// Scene3D shaders, and custom `Material3d` shaders across multi-route
/// transitions while keeping memory strictly bounded.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) const MAX_PREWARMED_METAL_LIBRARIES: usize = 128;

/// Maximum cached prewarmed Metal render pipelines per `ContextMetal`.
/// Sized at 3x `MAX_PREWARMED_METAL_LIBRARIES` so each cached shader library
/// can retain default, instanced (`vs_main_instanced`), and dynamic
/// `AlphaBlend` PSOs (or multi-pass / 4-pass `css_filter` PSOs) simultaneously
/// without premature LRU eviction.
#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) const MAX_PREWARMED_METAL_PIPELINES: usize = 384;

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
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum MetalPrewarmPriority {
    /// Opportunistically cached on a synchronous `makeShaderModule` / `makePipeline` miss.
    SyncMiss = 0,
    /// Speculative prewarm (dynamic `AlphaBlend`, secondary `instanced`, deferred routes).
    Speculative = 1,
    /// Active mounted Frame-0 shader/PSO variant.
    Active = 2,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) enum MetalPrewarmLibraryState {
    Pending,
    Compiling,
    Ready(Result<SendSyncMetalLibrary, String>),
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct MetalPrewarmLibraryEntry {
    pub(crate) state: MetalPrewarmLibraryState,
    /// Admission priority governing eviction: lower-priority misses or
    /// speculative prewarms never evict higher-priority entries.
    pub(crate) priority: MetalPrewarmPriority,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) enum MetalPrewarmPipelineState {
    Pending,
    Compiling,
    Ready(Result<SendSyncMetalPipeline, String>),
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct MetalPrewarmPipelineEntry {
    pub(crate) state: MetalPrewarmPipelineState,
    /// Admission priority governing eviction: lower-priority misses or
    /// speculative prewarms never evict higher-priority active PSOs.
    pub(crate) priority: MetalPrewarmPriority,
    /// Strongly retain the owning `MTLLibrary` object(s) while this PSO key
    /// lives in `pipelines` so raw library pointers cannot suffer ABA even
    /// when a PSO is cached directly by `makePipeline` (bypassing `libraries`).
    pub(crate) _vertex_lib: SendSyncMetalLibrary,
    pub(crate) _fragment_lib: Option<SendSyncMetalLibrary>,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) enum MetalPrewarmJob {
    Library {
        priority: MetalPrewarmPriority,
        seq: u64,
        source: Arc<str>,
    },
    Pipeline {
        priority: MetalPrewarmPriority,
        seq: u64,
        source: Arc<str>,
        hint: ShaderPrewarmPipelineHint,
        key: MetalPrewarmPsoKey,
    },
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
impl MetalPrewarmJob {
    pub(crate) fn sort_key(&self) -> (std::cmp::Reverse<MetalPrewarmPriority>, u64) {
        match self {
            Self::Library { priority, seq, .. } | Self::Pipeline { priority, seq, .. } => {
                (std::cmp::Reverse(*priority), *seq)
            }
        }
    }
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct MetalShaderPrewarmerInner {
    pub(crate) libraries: HashMap<Arc<str>, MetalPrewarmLibraryEntry>,
    pub(crate) library_lru: VecDeque<Arc<str>>,
    pub(crate) pending_hints: HashMap<Arc<str>, Vec<(u64, ShaderPrewarmPipelineHint)>>,
    pub(crate) pipelines: HashMap<MetalPrewarmPsoKey, MetalPrewarmPipelineEntry>,
    pub(crate) pipeline_lru: VecDeque<MetalPrewarmPsoKey>,
    pub(crate) queue: VecDeque<MetalPrewarmJob>,
    pub(crate) next_submit_seq: u64,
    pub(crate) eviction_generation: Arc<AtomicU64>,
    pub(crate) shutdown: bool,
}

#[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
pub(crate) struct MetalShaderPrewarmerState {
    pub(crate) device: SendSyncMetalDevice,
    pub(crate) inner: Mutex<MetalShaderPrewarmerInner>,
    pub(crate) cv: Condvar,
    pub(crate) pso_compile_count: AtomicUsize,
    pub(crate) eviction_generation: Arc<AtomicU64>,
}

/// Bounded lazy background compiler and single-flight cache for `MTLLibrary`
/// and `MTLRenderPipelineState` objects owned by a [`ContextMetal`].
///
/// Spawns zero background worker threads until [`ContextApi::prewarmShaderSource`]
/// is called, coalesces concurrent library/PSO compiles for identical keys,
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
            self.m_pipelining.has_suspended_external()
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
        if matches!(&*self.m_external_state, ExternalCommandBufferState::Recording)
            && self
                .m_mtlCommandBuffer
                .as_ref()
                .is_some_and(|cb| Retained::as_ptr(cb) == std::ptr::from_ref(command_buffer))
        {
            return true;
        }
        self.m_pipelining.suspended_external_matches(command_buffer)
    }

    /// Total number of times frame admission blocked in `wait_for_slot()`
    /// waiting for an in-flight GPU frame to retire.
    pub fn slot_wait_count(&self) -> u64 {
        self.m_pipelining.slot_wait_count()
    }

    /// Attaches the shared Rive hazard tracker owned by `MechanicalRenderContext`
    /// so `TextureMetal::uploadImpl` fences Rive-adopted textures accurately even
    /// when adopted before ORE was lazily initialized.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn attach_external_rive_hazard_tracker(&self, tracker: Option<ExternalRiveHazardTracker>) {
        self.m_pipelining.attach_rive_hazard_tracker(tracker);
    }

    /// Returns a lock-free-to-acquire finalizer allowing `MechanicalRenderContext`
    /// to finalize suspended external ORE command buffers without borrowing
    /// `RefCell<ContextMetal>`.
    #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
    pub fn external_batch_finalizer(&self) -> ExternalBatchFinalizer {
        ExternalBatchFinalizer {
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
                if is_command_buffer_committed(cb.status()) {
                    self.m_pipelining.mark_serial_committed(serial);
                    self.m_inFlightCommands.push_back((serial, cb));
                } else {
                    still_pending.push_back((serial, cb));
                }
            }
            *self.m_pendingExternalCommands = still_pending;
            for (serial, cb) in self.m_pipelining.take_promoted_external_commands() {
                self.m_inFlightCommands.push_back((serial, cb));
            }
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
                if is_command_buffer_committed(command_buffer.status()) {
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
    /// force-commits any orphaned uncommitted external command buffers so
    /// completion handlers retire cleanly without deadlocking.
    pub(crate) fn drain_all_on_drop(&mut self) {
        self.m_pipelining.clear_active_recording_cb();
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        self.m_pipelining.clear_suspended_external_on_drop();
        *self.m_external_state = ExternalCommandBufferState::None;
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        self.m_pipelining.drain_committed_rive_cbs();
        self.drain_committed_in_flight();
        #[cfg(all(target_vendor = "apple", feature = "metal-backend"))]
        {
            let mut orphaned: Vec<_> = self.m_pendingExternalCommands.drain(..).collect();
            orphaned.extend(self.m_pipelining.take_pending_external_commands_for_drop());
            for (serial, command_buffer) in orphaned {
                if !is_command_buffer_committed(command_buffer.status()) {
                    command_buffer.commit();
                }
                self.m_pipelining.mark_serial_committed(serial);
                if is_command_buffer_committed(command_buffer.status()) {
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
