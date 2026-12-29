//! Frame-managed pool of offscreen [`RenderCanvasHandle`] targets shared by
//! `PushIsolation` (CSS group opacity / element filters), `PushShaderEffect`,
//! and backdrop snapshot paths.
//!
//! ## Deferred-Replay Aliasing Invariant
//! Within a single frame, every active capture must own a distinct
//! [`RenderCanvasHandle`] because `DeferredSession` / `DeferredReplayer` records
//! canvas command segments and screen `draw_image` references before GPU replay
//! runs. Canvases checked out during frame `N` are returned to the available
//! pool on [`OffscreenTargetPool::begin_frame`] at the start of frame `N + 1`,
//! eliminating per-frame GPU texture allocations while guaranteeing zero
//! same-frame aliasing hazards.

use std::rc::Rc;

use nux_render_api::{
    CanvasDomainTag, DeferredCanvasHost, DeferredFrameLeases, Factory, RenderCanvasHandle,
    RenderCanvasPool,
};

/// Maximum aggregate RGBA8 backing bytes retained by the offscreen target pool
/// (`64 MiB`, matching `MAX_SHADER_AGGREGATE_TARGET_BYTES`).
pub const MAX_POOL_TARGET_BYTES: u64 = 64 * 1024 * 1024;

/// Bucket rounding granularity (in device pixels) for pooled offscreen capture targets.
pub const BUCKET_GRANULARITY_PX: u32 = 64;

/// Hard maximum number of idle canvases retained per `(width, height)` bucket.
pub const MAX_POOL_ENTRIES_PER_BUCKET: usize = 16;

/// Steady-state maximum idle canvases retained per `(width, height)` bucket once
/// surplus burst entries have gone unused for at least [`BURST_TRIM_IDLE_FRAMES`].
pub const MAX_IDLE_ENTRIES_PER_BUCKET: usize = 8;

/// Unused frame threshold before trimming per-bucket surplus down to
/// [`MAX_IDLE_ENTRIES_PER_BUCKET`].
const BURST_TRIM_IDLE_FRAMES: u64 = 30;

/// Number of unused frames before an idle pooled canvas is evicted
/// (`5.0s` at 60 Hz / `2.5s` at 120 Hz ProMotion), keeping periodic pulse,
/// spring, and staggered animations warm while strict byte-cap pressure
/// eviction and scene teardown prevent unbounded VRAM retention.
pub const IDLE_EVICT_FRAMES: u64 = 300;

/// Consecutive steady frames an oversized pooled canvas serves the exact same
/// smaller `(width, height)` before settling back to an exact-size canvas
/// (restoring exact `draw_image` compositing without per-draw subrect meshes).
const OVERSIZED_SETTLE_EXACT_FRAMES: u16 = 30;

/// Faster settle threshold when an oversized pooled canvas is > 2x the
/// requested pixel area and wastes at least `256 KiB` of VRAM.
const OVERSIZED_FAST_SETTLE_EXACT_FRAMES: u16 = 4;
const OVERSIZED_FAST_SETTLE_MIN_EXCESS_BYTES: u64 = 256 * 1024;

/// Rounds `dim` up to the next [`BUCKET_GRANULARITY_PX`] (`64px`) bucket,
/// clamped to `max_dim.max(dim)`.
#[inline]
pub fn round_up_bucket_dim(dim: u32, max_dim: u32) -> u32 {
    if dim == 0 {
        return 0;
    }
    let cap = max_dim.max(dim);
    let rem = dim % BUCKET_GRANULARITY_PX;
    let rounded = if rem == 0 {
        dim
    } else {
        dim.saturating_add(BUCKET_GRANULARITY_PX.saturating_sub(rem))
    };
    rounded.min(cap)
}

struct PooledCanvas {
    canvas: RenderCanvasHandle,
    width: u32,
    height: u32,
    bytes: u64,
    /// Exact (unpadded) RGBA8 bytes requested for the active lease, used by
    /// [`OffscreenTargetPool::release_unused`] to unwind exact/slack accounting.
    last_exact_bytes: u64,
    last_used_frame: u64,
    /// Non-owning handles to every open deferred frame that wrote or sampled
    /// this canvas. While ANY recorded deferred frame is still open / awaiting
    /// replay (`commit_leases.is_in_flight()`), `begin_frame()` and
    /// `recycle_retained_for_domain()` keep this canvas leased in `in_use` so
    /// multi-draw deferred frames, overlapping pipelined frames, warm static
    /// cache hits, or cached ORE color views can never alias an in-flight target.
    commit_leases: DeferredFrameLeases,
    /// Tracks consecutive steady frames where this larger canvas served the
    /// exact same smaller `(width, height)` so settled elements reclaim excess
    /// VRAM and return to the exact-size `draw_image` fast path.
    oversized_req_dims: Option<(u32, u32)>,
    oversized_streak: u16,
}

impl PooledCanvas {
    #[inline]
    fn is_deferred_in_flight(&self) -> bool {
        self.commit_leases.is_in_flight()
    }

    #[inline]
    fn oversized_is_settled_for(&self, width: u32, height: u32, exact_bytes: u64) -> bool {
        if self.oversized_req_dims != Some((width, height)) {
            return false;
        }
        let excess = self.bytes.saturating_sub(exact_bytes);
        let threshold = if self.bytes > exact_bytes.saturating_mul(2)
            && excess >= OVERSIZED_FAST_SETTLE_MIN_EXCESS_BYTES
        {
            OVERSIZED_FAST_SETTLE_EXACT_FRAMES
        } else {
            OVERSIZED_SETTLE_EXACT_FRAMES
        };
        self.oversized_streak.saturating_add(1) >= threshold
    }

    #[inline]
    fn record_oversized_use(&mut self, width: u32, height: u32) {
        if self.oversized_req_dims == Some((width, height)) {
            self.oversized_streak = self.oversized_streak.saturating_add(1);
        } else {
            self.oversized_req_dims = Some((width, height));
            self.oversized_streak = 1;
        }
    }
}

/// Reusable pool of offscreen [`RenderCanvasHandle`]s with per-frame lease
/// tracking, byte-budget enforcement, and idle eviction.
pub struct OffscreenTargetPool {
    domain: Option<CanvasDomainTag>,
    available: Vec<PooledCanvas>,
    in_use: Vec<PooledCanvas>,
    total_bytes: u64,
    frame_counter: u64,
    max_bytes: u64,
    /// Aggregate exact (unpadded) bytes requested across the previous frame,
    /// used to reserve pool capacity for sibling captures before granting bucket
    /// headroom so earlier filters never starve later captures.
    prev_frame_exact_bytes: u64,
    /// Aggregate exact (unpadded) bytes requested so far in the current frame.
    curr_frame_exact_bytes: u64,
    /// Aggregate slack bytes (`backing_bytes - exact_bytes`) granted so far in
    /// the current frame.
    curr_frame_slack_bytes: u64,
    /// Remaining frames in exact-only pressure recovery mode after a capture was
    /// denied while active leases held bucket slack.
    pressure_exact_only_frames: u32,
}

impl Default for OffscreenTargetPool {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for OffscreenTargetPool {
    fn drop(&mut self) {
        self.clear();
    }
}

impl OffscreenTargetPool {
    /// Creates an empty target pool capped at [`MAX_POOL_TARGET_BYTES`].
    pub fn new() -> Self {
        Self::with_max_bytes(MAX_POOL_TARGET_BYTES)
    }

    /// Creates an empty target pool with a custom aggregate byte limit.
    pub fn with_max_bytes(max_bytes: u64) -> Self {
        Self {
            domain: None,
            available: Vec::new(),
            in_use: Vec::new(),
            total_bytes: 0,
            frame_counter: 0,
            max_bytes,
            prev_frame_exact_bytes: 0,
            curr_frame_exact_bytes: 0,
            curr_frame_slack_bytes: 0,
            pressure_exact_only_frames: 0,
        }
    }

    /// Scopes pooled canvases to `factory`'s active rendering domain
    /// (`render_context` / `persistent_context` and `ore()` context), clearing
    /// any canvases allocated under a different renderer or GPU device before
    /// leasing or adopting them.
    pub fn sync_render_domain(&mut self, factory: &mut dyn Factory) {
        let cur = CanvasDomainTag::from_factory(factory);
        if let Some(prev) = &self.domain
            && !prev.matches(&cur)
        {
            self.clear();
        }
        self.domain = Some(cur);
    }

    /// Starts a new frame: returns finished prior-frame leases to the available
    /// pool while keeping any canvas still referenced by an open deferred
    /// recording or in-flight frame (`Rc::strong_count > 1`) leased, and evicts
    /// entries unused for at least [`IDLE_EVICT_FRAMES`].
    pub fn begin_frame(&mut self) {
        self.frame_counter = self.frame_counter.saturating_add(1);
        self.prev_frame_exact_bytes = self.curr_frame_exact_bytes;
        self.curr_frame_exact_bytes = 0;
        self.curr_frame_slack_bytes = 0;
        self.pressure_exact_only_frames = self.pressure_exact_only_frames.saturating_sub(1);
        let now = self.frame_counter;
        let mut still_in_use = Vec::new();
        for mut entry in self.in_use.drain(..) {
            entry.commit_leases.prune_finished();
            if Rc::strong_count(&entry.canvas) > 1 || entry.is_deferred_in_flight() {
                entry.last_used_frame = now;
                still_in_use.push(entry);
            } else {
                entry.commit_leases.clear();
                self.available.push(entry);
            }
        }
        self.in_use = still_in_use;
        let mut evicted_any = false;
        let mut retained = Vec::with_capacity(self.available.len());
        for entry in self.available.drain(..) {
            if Rc::strong_count(&entry.canvas) == 1
                && now.saturating_sub(entry.last_used_frame) >= IDLE_EVICT_FRAMES
            {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
                drop(entry);
                evicted_any = true;
            } else {
                retained.push(entry);
            }
        }
        // Enforce bounded per-bucket retention: keep newest entries first so
        // sustained multi-element frames reuse up to `MAX_POOL_ENTRIES_PER_BUCKET`
        // targets per bucket while burst surplus unused for `>= BURST_TRIM_IDLE_FRAMES`
        // trims immediately down to `MAX_IDLE_ENTRIES_PER_BUCKET`.
        retained.sort_by(|a, b| {
            (a.width, a.height)
                .cmp(&(b.width, b.height))
                .then_with(|| b.last_used_frame.cmp(&a.last_used_frame))
        });
        let mut bounded = Vec::with_capacity(retained.len());
        let mut cur_dims: Option<(u32, u32)> = None;
        let mut bucket_kept = 0usize;
        for entry in retained {
            let dims = (entry.width, entry.height);
            if cur_dims != Some(dims) {
                cur_dims = Some(dims);
                bucket_kept = 0;
            }
            let evictable = Rc::strong_count(&entry.canvas) == 1;
            let age = now.saturating_sub(entry.last_used_frame);
            let over_hard_cap = bucket_kept >= MAX_POOL_ENTRIES_PER_BUCKET;
            let over_idle_cap =
                bucket_kept >= MAX_IDLE_ENTRIES_PER_BUCKET && age >= BURST_TRIM_IDLE_FRAMES;
            if evictable && (over_hard_cap || over_idle_cap) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
                drop(entry);
                evicted_any = true;
            } else {
                bucket_kept = bucket_kept.saturating_add(1);
                bounded.push(entry);
            }
        }
        self.available = bounded;
        // If a prior-frame exact-rescue temporarily pushed retained bytes above
        // `self.max_bytes` by that frame's voluntary bucket slack, immediately
        // trim evictable idle entries (oldest first, breaking ties by largest
        // backing bytes so oversized bucketed targets drop before exact ones).
        while self.total_bytes > self.max_bytes {
            let victim = self
                .available
                .iter()
                .enumerate()
                .filter(|(_, e)| Rc::strong_count(&e.canvas) == 1)
                .min_by(|(_, a), (_, b)| {
                    a.last_used_frame
                        .cmp(&b.last_used_frame)
                        .then_with(|| b.bytes.cmp(&a.bytes))
                })
                .map(|(i, _)| i);
            let Some(pos) = victim else {
                break;
            };
            let evicted = self.available.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            drop(evicted);
            evicted_any = true;
        }
        if evicted_any {
            nux_render_api::notify_pooled_canvas_evicted();
        }
    }

    /// Leases an offscreen canvas of exact dimensions `(width, height)` for the
    /// current frame, reusing an idle pooled canvas when available or allocating
    /// a new one through `host` if the pool budget allows.
    ///
    /// Returns `None` if dimensions are zero, allocation fails, or the
    /// aggregate byte budget (`self.max_bytes`) would be exceeded even after
    /// evicting idle entries.
    pub fn acquire(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
    ) -> Option<RenderCanvasHandle> {
        self.acquire_with_bucket_limit(host, width, height, false)
    }

    fn acquire_with_bucket_limit(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        decline_over_bucket_cap: bool,
    ) -> Option<RenderCanvasHandle> {
        let exact_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|px| px.checked_mul(4))?;
        let handle = self.acquire_inner(
            host,
            width,
            height,
            exact_bytes,
            true,
            decline_over_bucket_cap,
        )?;
        self.curr_frame_exact_bytes = self.curr_frame_exact_bytes.saturating_add(exact_bytes);
        Some(handle)
    }

    /// Live aggregate slack bytes (`backing_bytes - last_exact_bytes`) held across
    /// every active lease in `self.in_use` (including in-flight handles retained
    /// across `begin_frame()` by open deferred recordings).
    #[inline]
    fn active_in_use_slack_bytes(&self) -> u64 {
        self.in_use.iter().fold(0u64, |acc, e| {
            acc.saturating_add(e.bytes.saturating_sub(e.last_exact_bytes))
        })
    }

    /// Live aggregate exact (unpadded) bytes held across every active lease in
    /// `self.in_use` (including in-flight handles retained across `begin_frame()`).
    #[inline]
    fn active_in_use_exact_bytes(&self) -> u64 {
        self.in_use
            .iter()
            .fold(0u64, |acc, e| acc.saturating_add(e.last_exact_bytes))
    }

    /// Returns a freshly leased canvas back to the available pool within the
    /// same frame when a speculative reservation or `begin_canvas_content` is
    /// aborted before any content is recorded into it.
    pub(crate) fn release_unused(&mut self, handle: &RenderCanvasHandle) {
        if let Some(pos) = self
            .in_use
            .iter()
            .position(|e| Rc::ptr_eq(&e.canvas, handle))
        {
            let mut entry = self.in_use.swap_remove(pos);
            let slack = entry.bytes.saturating_sub(entry.last_exact_bytes);
            self.curr_frame_exact_bytes = self
                .curr_frame_exact_bytes
                .saturating_sub(entry.last_exact_bytes);
            self.curr_frame_slack_bytes = self.curr_frame_slack_bytes.saturating_sub(slack);
            entry.commit_leases.clear();
            self.available.push(entry);
        }
    }

    fn acquire_inner(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        exact_bytes: u64,
        allow_slack_rescue: bool,
        decline_over_bucket_cap: bool,
    ) -> Option<RenderCanvasHandle> {
        if width == 0 || height == 0 {
            return None;
        }
        let needed_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|px| px.checked_mul(4))?;
        if needed_bytes > self.max_bytes {
            return None;
        }

        let lease_tokens =
            DeferredFrameLeases::from_arc(host.deferred_frame_commit_token().as_ref());

        // Fast path: reuse an unreferenced available canvas with exact matching dimensions.
        // Order-preserving `remove(pos)` keeps pooled canvas assignment deterministic across
        // frames so multi-element grids retain 100% BindGroup and view cache affinity.
        if let Some(pos) = self.available.iter().position(|e| {
            e.width == width && e.height == height && Rc::strong_count(&e.canvas) == 1
        }) {
            let mut entry = self.available.remove(pos);
            entry.last_used_frame = self.frame_counter;
            entry.last_exact_bytes = exact_bytes;
            entry.commit_leases = lease_tokens;
            entry.oversized_req_dims = None;
            entry.oversized_streak = 0;
            let handle = Rc::clone(&entry.canvas);
            self.in_use.push(entry);
            return Some(handle);
        }

        // For callers with a retained per-surface fallback (transient ORE filter /
        // shader / glyph outputs via `RenderCanvasPool`), decline allocating past
        // the reusable per-bucket cap so `begin_frame()` never enters a steady-state
        // evict-and-reallocate loop on > 16 same-sized glyphs or cards.
        if decline_over_bucket_cap {
            let active_in_bucket = self
                .in_use
                .iter()
                .filter(|e| e.width == width && e.height == height)
                .count();
            if active_in_bucket >= MAX_POOL_ENTRIES_PER_BUCKET {
                return None;
            }
        }

        // Evict least-recently-used available canvases until `needed_bytes` fits.
        let mut evicted_any = false;
        while self.total_bytes.saturating_add(needed_bytes) > self.max_bytes {
            let oldest_pos = self
                .available
                .iter()
                .enumerate()
                .filter(|(_, e)| Rc::strong_count(&e.canvas) == 1)
                .min_by_key(|(_, e)| e.last_used_frame)
                .map(|(i, _)| i);
            let Some(pos) = oldest_pos else {
                // Active leases (including in-flight deferred frames) already fill
                // `self.max_bytes`. If any live lease holds voluntary bucket slack,
                // arm exact-only recovery for upcoming frames AND rescue this exact
                // request whenever live exact demand itself fits strictly within
                // `self.max_bytes` so bucket slack can NEVER displace an exact capture.
                let active_slack = self.active_in_use_slack_bytes();
                if active_slack > 0 {
                    self.pressure_exact_only_frames = 2;
                    let exact_in_use = self.total_bytes.saturating_sub(active_slack);
                    // Only grant over-cap exact rescue for pool-only callers
                    // (`!decline_over_bucket_cap`). Transient output callers that
                    // already have a retained per-surface fallback would otherwise
                    // enter a steady-state alloc-then-evict loop at every
                    // `begin_frame()` whenever simultaneous outputs exceed `max_bytes`.
                    if !decline_over_bucket_cap
                        && allow_slack_rescue
                        && exact_in_use.saturating_add(needed_bytes) <= self.max_bytes
                    {
                        break;
                    }
                }
                if evicted_any {
                    nux_render_api::notify_pooled_canvas_evicted();
                }
                return None;
            };
            let evicted = self.available.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
            drop(evicted);
            evicted_any = true;
        }
        if evicted_any {
            nux_render_api::notify_pooled_canvas_evicted();
        }

        let canvas = host.make_content_canvas(width, height)?;
        let handle = Rc::clone(&canvas);
        self.total_bytes = self.total_bytes.saturating_add(needed_bytes);
        self.in_use.push(PooledCanvas {
            canvas,
            width,
            height,
            bytes: needed_bytes,
            last_exact_bytes: exact_bytes,
            last_used_frame: self.frame_counter,
            commit_leases: lease_tokens,
            oversized_req_dims: None,
            oversized_streak: 0,
        });
        Some(handle)
    }

    /// Leases an offscreen canvas covering at least `(width, height)` (clamped
    /// to `max_dim`), eliminating per-frame GPU texture/PLS thrashing across
    /// animating, springing, rotating, and viewport-clamped capture bounds while
    /// preserving exact-first allocation on cold mounts so sibling captures near
    /// the pool limit are never starved:
    ///
    /// 1. Exact `(width, height)` hit in `available` -> immediate reuse (`slack = 0`).
    /// 2. Canonical 64px bucket `(round_up_bucket_dim(width), round_up_bucket_dim(height))`
    ///    hit in `available` -> immediate reuse with zero allocation.
    /// 3. Smallest covering `available` canvas within `+128px` slack on each axis
    ///    -> reuse with zero allocation (handles shrinking/oscillating bounds).
    /// 4. If a recently-used (`age <= 4`) `available` canvas within `±128px` on
    ///    both axes was just outgrown on at least one axis (including opposing-axis
    ///    rotations where width grows while height shrinks), allocates a 64px-bucketed
    ///    canvas covering both prior and current bounds (+32px minimum headroom on
    ///    the growing axis, clamped to `max_dim`), bounded by `max_bucket_bytes` and
    ///    the pool-wide slack reservation; otherwise allocates exact `(width, height)`.
    ///
    /// Returns `(canvas, actual_width, actual_height)`.
    pub fn acquire_bucketed(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        self.acquire_bucketed_with_cap(host, width, height, max_dim, self.max_bytes)
    }

    /// Like [`Self::acquire_bucketed`], additionally bounding reused or bucketed
    /// canvas backing bytes to at most `max_bucket_bytes` (falling back to exact
    /// `(width, height)` when bucketed headroom would exceed `max_bucket_bytes`).
    pub fn acquire_bucketed_with_cap(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
        max_bucket_bytes: u64,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        self.acquire_bucketed_with_cap_inner(host, width, height, max_dim, max_bucket_bytes, false)
    }

    fn acquire_bucketed_with_cap_inner(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
        max_bucket_bytes: u64,
        decline_over_bucket_cap: bool,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        if width == 0 || height == 0 {
            return None;
        }
        let exact_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|px| px.checked_mul(4))?;
        let bucket_cap = max_bucket_bytes.min(self.max_bytes);
        // Reserve 1/8 of the pool budget (8 MiB of 64 MiB) as a simultaneous-growth
        // safety margin and cap aggregate live voluntary slack (including in-flight
        // deferred frames held across `begin_frame()`) to at most 1/8 of `self.max_bytes`
        // so temporary exact-rescue headroom stays strictly bounded.
        let max_live_slack = self.max_bytes / 8;
        let slack_ceiling = self.max_bytes.saturating_sub(max_live_slack);
        let active_exact = self.active_in_use_exact_bytes();
        let active_slack = self.active_in_use_slack_bytes();
        let projected_exact = self
            .prev_frame_exact_bytes
            .max(self.curr_frame_exact_bytes.max(active_exact).saturating_add(exact_bytes));
        let remaining_pool_slack = if self.pressure_exact_only_frames > 0 {
            0
        } else {
            slack_ceiling
                .saturating_sub(projected_exact)
                .min(max_live_slack)
                .saturating_sub(active_slack)
        };

        let bucket_w = round_up_bucket_dim(width, max_dim);
        let bucket_h = round_up_bucket_dim(height, max_dim);
        let lease_tokens =
            DeferredFrameLeases::from_arc(host.deferred_frame_commit_token().as_ref());

        // 1. Exact dimension hit (zero slack, always allowed even under pressure).
        if let Some(pos) = self.available.iter().position(|e| {
            e.width == width && e.height == height && Rc::strong_count(&e.canvas) == 1
        }) {
            let mut entry = self.available.remove(pos);
            entry.last_used_frame = self.frame_counter;
            entry.last_exact_bytes = exact_bytes;
            entry.commit_leases = lease_tokens;
            entry.oversized_req_dims = None;
            entry.oversized_streak = 0;
            let handle = Rc::clone(&entry.canvas);
            let (ew, eh) = (entry.width, entry.height);
            self.in_use.push(entry);
            self.curr_frame_exact_bytes = self.curr_frame_exact_bytes.saturating_add(exact_bytes);
            return Some((handle, ew, eh));
        }

        // 2. Canonical 64px bucket hit (zero extra VRAM, zero new GPU allocs),
        //    unless this oversized entry has settled on exact `(width, height)`
        //    and should shrink back to exact dimensions.
        if (bucket_w != width || bucket_h != height)
            && let Some(pos) = self.available.iter().position(|e| {
                let slack = e.bytes.saturating_sub(exact_bytes);
                e.width == bucket_w
                    && e.height == bucket_h
                    && Rc::strong_count(&e.canvas) == 1
                    && e.bytes <= bucket_cap
                    && slack <= remaining_pool_slack
                    && !e.oversized_is_settled_for(width, height, exact_bytes)
            })
        {
            let mut entry = self.available.remove(pos);
            entry.last_used_frame = self.frame_counter;
            entry.last_exact_bytes = exact_bytes;
            entry.commit_leases = lease_tokens;
            entry.record_oversized_use(width, height);
            let slack = entry.bytes.saturating_sub(exact_bytes);
            let handle = Rc::clone(&entry.canvas);
            let (ew, eh) = (entry.width, entry.height);
            self.in_use.push(entry);
            self.curr_frame_exact_bytes = self.curr_frame_exact_bytes.saturating_add(exact_bytes);
            self.curr_frame_slack_bytes = self.curr_frame_slack_bytes.saturating_add(slack);
            return Some((handle, ew, eh));
        }

        // 3. Reuse smallest available canvas that covers `(width, height)` within
        //    either `+128px` slack on each axis OR `<= 2x` pixel area (so `@3x`
        //    cards/pills share idle canvases with 0 new allocs without letting tiny
        //    icons hijack full-screen targets), bounded by `bucket_cap` and
        //    `remaining_pool_slack`, unless settled at exact `(width, height)`.
        const MAX_SLACK: u32 = 128;
        let max_w = width.saturating_add(MAX_SLACK);
        let max_h = height.saturating_add(MAX_SLACK);
        let max_area_bytes = exact_bytes.saturating_mul(2);
        if remaining_pool_slack > 0
            && let Some(pos) = self
                .available
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    let slack = e.bytes.saturating_sub(exact_bytes);
                    Rc::strong_count(&e.canvas) == 1
                        && e.width >= width
                        && e.height >= height
                        && ((e.width <= max_w && e.height <= max_h) || e.bytes <= max_area_bytes)
                        && e.bytes <= bucket_cap
                        && slack <= remaining_pool_slack
                        && !e.oversized_is_settled_for(width, height, exact_bytes)
                })
                .min_by_key(|(_, e)| e.bytes)
                .map(|(i, _)| i)
        {
            let mut entry = self.available.remove(pos);
            entry.last_used_frame = self.frame_counter;
            entry.last_exact_bytes = exact_bytes;
            entry.commit_leases = lease_tokens;
            entry.record_oversized_use(width, height);
            let slack = entry.bytes.saturating_sub(exact_bytes);
            let handle = Rc::clone(&entry.canvas);
            let (ew, eh) = (entry.width, entry.height);
            self.in_use.push(entry);
            self.curr_frame_exact_bytes = self.curr_frame_exact_bytes.saturating_add(exact_bytes);
            self.curr_frame_slack_bytes = self.curr_frame_slack_bytes.saturating_add(slack);
            return Some((handle, ew, eh));
        }

        // 4. Detect active resize from a recently-used nearby canvas (including
        //    opposing-axis rotations where width grows while height shrinks) and
        //    allocate a 64px-bucketed target covering both prior and current extents.
        //    Cold mounts (no recent nearby canvas) allocate exact `(width, height)`
        //    so sibling captures near the 64 MiB limit are never starved on Frame 0
        //    and static non-animating elements waste zero padding VRAM.
        const RESIZE_HISTORY_FRAMES: u64 = 30;
        const GROW_MIN_HEADROOM_PX: u32 = 32;
        let prior_resize = if remaining_pool_slack > 0 {
            self.available
                .iter()
                .filter(|e| {
                    Rc::strong_count(&e.canvas) == 1
                        && self.frame_counter.saturating_sub(e.last_used_frame)
                            <= RESIZE_HISTORY_FRAMES
                        && (e.width < width || e.height < height)
                        && width.abs_diff(e.width) <= MAX_SLACK
                        && height.abs_diff(e.height) <= MAX_SLACK
                })
                .min_by_key(|e| {
                    u64::from(width.abs_diff(e.width))
                        .saturating_add(u64::from(height.abs_diff(e.height)))
                })
                .map(|e| (e.width, e.height))
        } else {
            None
        };
        let (alloc_w, alloc_h) = if let Some((prev_w, prev_h)) = prior_resize {
            let clamped_max_w = max_dim.max(width);
            let clamped_max_h = max_dim.max(height);
            let target_w = if width > prev_w {
                round_up_bucket_dim(
                    width.saturating_add(GROW_MIN_HEADROOM_PX).min(clamped_max_w),
                    clamped_max_w,
                )
            } else {
                round_up_bucket_dim(width.max(prev_w).min(clamped_max_w), clamped_max_w)
            };
            let target_h = if height > prev_h {
                round_up_bucket_dim(
                    height.saturating_add(GROW_MIN_HEADROOM_PX).min(clamped_max_h),
                    clamped_max_h,
                )
            } else {
                round_up_bucket_dim(height.max(prev_h).min(clamped_max_h), clamped_max_h)
            };
            let in_use_bytes = self
                .in_use
                .iter()
                .fold(0u64, |acc, e| acc.saturating_add(e.bytes));
            let bucket_bytes = u64::from(target_w)
                .checked_mul(u64::from(target_h))
                .and_then(|px| px.checked_mul(4));
            if bucket_bytes.is_some_and(|b| {
                let slack = b.saturating_sub(exact_bytes);
                b <= bucket_cap
                    && slack <= remaining_pool_slack
                    && in_use_bytes.saturating_add(b) <= self.max_bytes
            }) {
                (target_w, target_h)
            } else {
                (width, height)
            }
        } else {
            (width, height)
        };

        let is_exact_alloc = alloc_w == width && alloc_h == height;
        if let Some(handle) = self.acquire_inner(
            host,
            alloc_w,
            alloc_h,
            exact_bytes,
            is_exact_alloc,
            decline_over_bucket_cap,
        ) {
            // If we just allocated an exact replacement because an oversized
            // pooled entry settled on `(width, height)`, evict that settled
            // oversized entry now so excess VRAM is reclaimed immediately.
            if is_exact_alloc
                && let Some(settled_pos) = self.available.iter().position(|e| {
                    Rc::strong_count(&e.canvas) == 1
                        && e.oversized_is_settled_for(width, height, exact_bytes)
                })
            {
                let evicted = self.available.remove(settled_pos);
                self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
                drop(evicted);
                nux_render_api::notify_pooled_canvas_evicted();
            }
            let actual_bytes = u64::from(alloc_w)
                .saturating_mul(u64::from(alloc_h))
                .saturating_mul(4);
            self.curr_frame_exact_bytes = self.curr_frame_exact_bytes.saturating_add(exact_bytes);
            self.curr_frame_slack_bytes = self
                .curr_frame_slack_bytes
                .saturating_add(actual_bytes.saturating_sub(exact_bytes));
            return Some((handle, alloc_w, alloc_h));
        }
        if !is_exact_alloc {
            if decline_over_bucket_cap {
                let bucket_full = self
                    .in_use
                    .iter()
                    .filter(|e| e.width == alloc_w && e.height == alloc_h)
                    .count()
                    >= MAX_POOL_ENTRIES_PER_BUCKET;
                if bucket_full {
                    return None;
                }
            }
            let handle = self.acquire_inner(
                host,
                width,
                height,
                exact_bytes,
                true,
                decline_over_bucket_cap,
            )?;
            self.curr_frame_exact_bytes = self.curr_frame_exact_bytes.saturating_add(exact_bytes);
            return Some((handle, width, height));
        }
        None
    }

    /// Leases a 64px-bucketed offscreen canvas for `PushIsolation` and `PushFilter`
    /// captures (alias for [`Self::acquire_bucketed`]).
    pub fn acquire_for_isolation(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        self.acquire_bucketed(host, width, height, max_dim)
    }

    /// Like [`Self::acquire_for_isolation`], additionally bounding reused or
    /// bucketed canvas slack to at most `max_bucket_bytes` (alias for
    /// [`Self::acquire_bucketed_with_cap`]).
    pub fn acquire_for_isolation_with_cap(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
        max_bucket_bytes: u64,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        self.acquire_bucketed_with_cap(host, width, height, max_dim, max_bucket_bytes)
    }

    /// Detaches an idle pooled canvas covering `(width, height)` for cross-frame
    /// retention (removing it from pool byte accounting so the caller manages its
    /// lifetime and later recycles it via [`Self::recycle_retained`]).
    pub fn take_retained(
        &mut self,
        width: u32,
        height: u32,
        allow_oversized: bool,
        max_bucket_bytes: u64,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        if width == 0 || height == 0 {
            return None;
        }
        let exact_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|px| px.checked_mul(4))?;
        if let Some(pos) = self.available.iter().position(|e| {
            e.width == width && e.height == height && Rc::strong_count(&e.canvas) == 1
        }) {
            let entry = self.available.remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            return Some((entry.canvas, entry.width, entry.height));
        }
        if allow_oversized {
            const MAX_SLACK: u32 = 128;
            let max_w = width.saturating_add(MAX_SLACK);
            let max_h = height.saturating_add(MAX_SLACK);
            let max_area_bytes = exact_bytes.saturating_mul(2);
            let cap = max_bucket_bytes.min(self.max_bytes);
            if let Some(pos) = self
                .available
                .iter()
                .enumerate()
                .filter(|(_, e)| {
                    Rc::strong_count(&e.canvas) == 1
                        && e.width >= width
                        && e.height >= height
                        && ((e.width <= max_w && e.height <= max_h) || e.bytes <= max_area_bytes)
                        && e.bytes <= cap
                })
                .min_by_key(|(_, e)| e.bytes)
                .map(|(i, _)| i)
            {
                let entry = self.available.remove(pos);
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
                return Some((entry.canvas, entry.width, entry.height));
            }
        }
        None
    }

    /// Recycles a retired, resized, or evicted retained canvas back into the pool
    /// (bounded by `self.max_bytes` and `MAX_POOL_ENTRIES_PER_BUCKET`), dropping
    /// it cleanly with an eviction notification if the pool is already full or
    /// belongs to a different rendering domain.
    pub fn recycle_retained(&mut self, canvas: RenderCanvasHandle) {
        self.recycle_retained_for_domain(canvas, None, DeferredFrameLeases::new());
    }

    /// Like [`Self::recycle_retained`], verifying that `domain` matches this
    /// pool's bound rendering domain before admitting `canvas` (rejecting and
    /// dropping canvases from stale or destroyed devices/renderers) and
    /// preserving all active deferred frame leases (`deferred_leases`) so
    /// canvases written or sampled earlier in one or more open deferred frames
    /// stay pinned in `in_use` until every such frame commits or is abandoned.
    pub fn recycle_retained_for_domain(
        &mut self,
        canvas: RenderCanvasHandle,
        domain: Option<&CanvasDomainTag>,
        mut deferred_leases: DeferredFrameLeases,
    ) {
        if let Some(d) = domain
            && d.is_dead()
        {
            drop(canvas);
            nux_render_api::notify_pooled_canvas_evicted();
            return;
        }
        match (&self.domain, domain) {
            (Some(pool_domain), Some(canvas_domain)) => {
                if !pool_domain.matches(canvas_domain) {
                    drop(canvas);
                    nux_render_api::notify_pooled_canvas_evicted();
                    return;
                }
            }
            (Some(pool_domain), None) => {
                if pool_domain.is_bound_to_context() {
                    drop(canvas);
                    nux_render_api::notify_pooled_canvas_evicted();
                    return;
                }
            }
            (None, Some(canvas_domain)) => {
                self.domain = Some(canvas_domain.clone());
            }
            (None, None) => {}
        }
        let (width, height) = {
            let c = canvas.borrow();
            (c.width(), c.height())
        };
        if width == 0 || height == 0 {
            drop(canvas);
            nux_render_api::notify_pooled_canvas_evicted();
            return;
        }
        deferred_leases.prune_finished();
        let incoming_in_flight = deferred_leases.is_in_flight();
        if let Some(pos) = self.available.iter().position(|e| Rc::ptr_eq(&e.canvas, &canvas)) {
            if incoming_in_flight {
                let mut entry = self.available.swap_remove(pos);
                entry.last_used_frame = self.frame_counter;
                entry.commit_leases.merge_from(deferred_leases);
                self.in_use.push(entry);
            }
            return;
        }
        if let Some(entry) = self.in_use.iter_mut().find(|e| Rc::ptr_eq(&e.canvas, &canvas)) {
            if incoming_in_flight {
                entry.commit_leases.merge_from(deferred_leases);
            }
            return;
        }
        let Some(bytes) = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|px| px.checked_mul(4))
        else {
            drop(canvas);
            nux_render_api::notify_pooled_canvas_evicted();
            return;
        };
        let bucket_count = self
            .available
            .iter()
            .chain(self.in_use.iter())
            .filter(|e| e.width == width && e.height == height)
            .count();
        if bytes > self.max_bytes
            || self.total_bytes.saturating_add(bytes) > self.max_bytes
            || bucket_count >= MAX_POOL_ENTRIES_PER_BUCKET
        {
            drop(canvas);
            nux_render_api::notify_pooled_canvas_evicted();
            return;
        }
        self.total_bytes = self.total_bytes.saturating_add(bytes);
        let entry = PooledCanvas {
            canvas,
            width,
            height,
            bytes,
            last_exact_bytes: bytes,
            last_used_frame: self.frame_counter,
            commit_leases: deferred_leases,
            oversized_req_dims: None,
            oversized_streak: 0,
        };
        if Rc::strong_count(&entry.canvas) == 1 && !entry.is_deferred_in_flight() {
            self.available.push(entry);
        } else {
            self.in_use.push(entry);
        }
    }

    /// Releases all pooled canvases (called on `Sleep` or scene reset).
    pub fn clear(&mut self) {
        let had_entries = !self.available.is_empty() || !self.in_use.is_empty();
        self.domain = None;
        self.available.clear();
        self.in_use.clear();
        self.total_bytes = 0;
        self.prev_frame_exact_bytes = 0;
        self.curr_frame_exact_bytes = 0;
        self.curr_frame_slack_bytes = 0;
        self.pressure_exact_only_frames = 0;
        if had_entries {
            nux_render_api::notify_pooled_canvas_evicted();
        }
    }

    /// Total number of currently retained canvases (`available + in_use`).
    #[inline]
    pub fn retained_count(&self) -> usize {
        self.available.len().saturating_add(self.in_use.len())
    }

    /// Number of canvases checked out during the active frame.
    #[inline]
    pub fn in_use_count(&self) -> usize {
        self.in_use.len()
    }

    /// Total estimated RGBA8 backing bytes currently held by the pool.
    #[inline]
    pub fn total_bytes(&self) -> u64 {
        self.total_bytes
    }
}

impl RenderCanvasPool for OffscreenTargetPool {
    fn sync_render_domain(&mut self, factory: &mut dyn Factory) {
        OffscreenTargetPool::sync_render_domain(self, factory);
    }

    fn acquire_bucketed_canvas(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
        max_bucket_bytes: u64,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        self.acquire_bucketed_with_cap_inner(host, width, height, max_dim, max_bucket_bytes, true)
    }

    fn acquire_exact_canvas(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
    ) -> Option<RenderCanvasHandle> {
        self.acquire_with_bucket_limit(host, width, height, true)
    }

    fn release_unused_canvas(&mut self, canvas: &RenderCanvasHandle) {
        self.release_unused(canvas);
    }

    fn take_retained_canvas(
        &mut self,
        width: u32,
        height: u32,
        allow_oversized: bool,
        max_bucket_bytes: u64,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        self.take_retained(width, height, allow_oversized, max_bucket_bytes)
    }

    fn recycle_retained_canvas(
        &mut self,
        canvas: RenderCanvasHandle,
        domain: Option<&CanvasDomainTag>,
        deferred_leases: DeferredFrameLeases,
    ) {
        self.recycle_retained_for_domain(canvas, domain, deferred_leases);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    use nux_render_api::{
        RenderCanvas, RenderCanvasError, RenderCanvasFrame, RenderCanvasFrameMode, RenderImage,
        RenderImageSizeState, Renderer,
    };

    struct StubImage(u32, u32, RenderImageSizeState);
    impl RenderImage for StubImage {
        fn image_size_state(&self) -> &RenderImageSizeState {
            &self.2
        }
        fn width(&self) -> u32 {
            self.0
        }
        fn height(&self) -> u32 {
            self.1
        }
        fn as_any(&self) -> &(dyn std::any::Any + 'static) {
            self
        }
        fn retain_image(&self) -> Rc<dyn RenderImage> {
            Rc::new(StubImage(self.0, self.1, RenderImageSizeState::default()))
        }
        fn image_identity(&self) -> usize {
            std::ptr::from_ref(self) as usize
        }
    }

    struct StubCanvas {
        w: u32,
        h: u32,
    }
    impl RenderCanvas for StubCanvas {
        fn width(&self) -> u32 {
            self.w
        }
        fn height(&self) -> u32 {
            self.h
        }
        fn is_backed(&self) -> bool {
            true
        }
        fn begin_frame_with_mode(
            &mut self,
            _clear_color: u32,
            _mode: RenderCanvasFrameMode,
        ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
            Err(RenderCanvasError::unsupported())
        }
        fn render_image(&self) -> Rc<dyn RenderImage> {
            Rc::new(StubImage(self.w, self.h, RenderImageSizeState::default()))
        }
    }

    struct CountingHost {
        allocations: usize,
    }
    impl DeferredCanvasHost for CountingHost {
        fn make_content_canvas(&mut self, width: u32, height: u32) -> Option<RenderCanvasHandle> {
            self.allocations += 1;
            Some(Rc::new(RefCell::new(Box::new(StubCanvas {
                w: width,
                h: height,
            }))))
        }
        fn begin_canvas_content(
            &mut self,
            _canvas: RenderCanvasHandle,
            _clear_color: u32,
        ) -> Option<Box<dyn Renderer>> {
            None
        }
        fn end_canvas_content(&mut self, _canvas: &RenderCanvasHandle) {}
        fn content_canvas_image(
            &mut self,
            canvas: &RenderCanvasHandle,
        ) -> Option<Rc<dyn RenderImage>> {
            Some(canvas.borrow().render_image())
        }
    }

    #[test]
    fn reuses_across_frames_without_same_frame_aliasing() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        pool.begin_frame();
        let a = pool.acquire(&mut host, 100, 50).unwrap();
        let b = pool.acquire(&mut host, 100, 50).unwrap();
        let a_ptr = Rc::as_ptr(&a);
        let b_ptr = Rc::as_ptr(&b);
        assert!(!Rc::ptr_eq(&a, &b), "same-frame leases must stay distinct");
        assert_eq!(host.allocations, 2);
        assert_eq!(pool.in_use_count(), 2);

        // While external references (e.g. an open deferred recording) still hold `a` and `b`,
        // a second `begin_frame()` must NOT reuse them so earlier recorded draws stay intact.
        pool.begin_frame();
        let c = pool.acquire(&mut host, 100, 50).unwrap();
        assert!(!Rc::ptr_eq(&c, &a) && !Rc::ptr_eq(&c, &b));
        assert_eq!(host.allocations, 3);
        drop(c);

        // Once the recording releases `a` and `b`, the next frame reuses pooled handles
        // with zero new allocations.
        drop(a);
        drop(b);
        pool.begin_frame();
        let a2 = pool.acquire(&mut host, 100, 50).unwrap();
        let b2 = pool.acquire(&mut host, 100, 50).unwrap();
        assert_eq!(host.allocations, 3);
        assert!(!Rc::ptr_eq(&a2, &b2));
        let a2_ptr = Rc::as_ptr(&a2);
        let b2_ptr = Rc::as_ptr(&b2);
        assert!(a2_ptr == a_ptr || a2_ptr == b_ptr || b2_ptr == a_ptr || b2_ptr == b_ptr);
    }

    #[test]
    fn evicts_lru_on_budget_and_idle_after_threshold() {
        // Budget fits two 10x10 RGBA8 targets (400 bytes each = 800 bytes).
        let mut pool = OffscreenTargetPool::with_max_bytes(800);
        let mut host = CountingHost { allocations: 0 };

        pool.begin_frame();
        assert!(pool.acquire(&mut host, 10, 10).is_some());
        assert!(pool.acquire(&mut host, 10, 10).is_some());
        // Third same-frame checkout exceeds active budget -> None.
        assert!(pool.acquire(&mut host, 10, 10).is_none());
        assert_eq!(pool.total_bytes(), 800);

        // Next frame: allocating a 12x10 (480B) target evicts one 400B idle entry.
        pool.begin_frame();
        assert!(pool.acquire(&mut host, 12, 10).is_some());
        assert_eq!(pool.retained_count(), 1);
        assert_eq!(pool.total_bytes(), 480);

        // Advance IDLE_EVICT_FRAMES frames without touching the target -> evicted.
        for _ in 0..IDLE_EVICT_FRAMES {
            pool.begin_frame();
        }
        assert_eq!(pool.retained_count(), 0);
        assert_eq!(pool.total_bytes(), 0);
    }

    #[test]
    fn acquire_for_isolation_buckets_to_64px_reuses_slack_and_clamps_to_max_dim() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        // 1. Cold mount allocates exact (300x150) with zero wasted padding.
        pool.begin_frame();
        let r0 = pool.acquire_for_isolation(&mut host, 300, 150, 4096);
        assert!(r0.is_some(), "initial isolation acquire should succeed");
        if let Some((c0, w0, h0)) = r0 {
            assert_eq!((w0, h0), (300, 150));
            assert_eq!(host.allocations, 1);
            drop(c0);
        }

        // 2. Shrinking within 128px slack reuses exact (300x150) with zero allocations.
        pool.begin_frame();
        let r1 = pool.acquire_for_isolation(&mut host, 260, 120, 4096);
        assert!(r1.is_some(), "shrink reuse acquire should succeed");
        if let Some((c1, w1, h1)) = r1 {
            assert_eq!((w1, h1), (300, 150));
            assert_eq!(host.allocations, 1);
            drop(c1);
        }

        // 3. Active resize (305x155) detects nearby 300x150 and allocates 64px-bucketed
        //    headroom (round_up(305+32)=384, round_up(155+32)=192).
        pool.begin_frame();
        let r2 = pool.acquire_for_isolation(&mut host, 305, 155, 4096);
        assert!(r2.is_some(), "resize bucket acquire should succeed");
        if let Some((c2, w2, h2)) = r2 {
            assert_eq!((w2, h2), (384, 192));
            assert_eq!(host.allocations, 2);
            drop(c2);
        }

        // 4. Subsequent variations up to (384, 192) reuse the pooled bucket with ZERO allocs.
        for (req_w, req_h) in [(320, 165), (350, 180), (384, 192), (310, 140)] {
            pool.begin_frame();
            let r = pool.acquire_for_isolation(&mut host, req_w, req_h, 4096);
            assert!(r.is_some(), "bucketed reuse acquire should succeed");
            if let Some((c, w, h)) = r {
                assert_eq!((w, h), (384, 192));
                assert_eq!(host.allocations, 2);
                drop(c);
            }
        }

        // 5. Bucket rounding clamped to `max_dim` never exceeds `max_dim`.
        pool.begin_frame();
        let r3 = pool.acquire_for_isolation(&mut host, 390, 200, 400);
        assert!(r3.is_some(), "clamped growth acquire should succeed");
        if let Some((c3, w3, h3)) = r3 {
            assert_eq!((w3, h3), (400, 256));
            assert_eq!(host.allocations, 3);
            drop(c3);
        }
    }

    #[test]
    fn bucketed_pool_reuses_within_64px_bucket_and_across_rotations_with_zero_warm_allocs() {
        // 1. Starting at 120x80 -> 145x95 -> 130x110 allocates exact cold 120x80, then
        //    buckets on first resize (145x95 -> 192x128), and incurs ZERO warm allocations
        //    across repeated variations inside the bucket.
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };
        pool.begin_frame();
        let (c0, w0, h0) = pool.acquire_bucketed(&mut host, 120, 80, 4096).unwrap();
        assert_eq!((w0, h0), (120, 80));
        drop(c0);

        pool.begin_frame();
        let (first_bucket, bw, bh) = pool.acquire_bucketed(&mut host, 145, 95, 4096).unwrap();
        assert_eq!((bw, bh), (192, 128));
        assert_eq!(host.allocations, 2);
        let bucket_ptr = Rc::as_ptr(&first_bucket);
        drop(first_bucket);

        for _ in 0..10 {
            for (w, h) in [(130, 110), (190, 125), (145, 95), (135, 70), (120, 80)] {
                pool.begin_frame();
                let (c, aw, ah) = pool.acquire_bucketed(&mut host, w, h, 4096).unwrap();
                assert!(aw >= w && ah >= h);
                if (w, h) != (120, 80) {
                    assert_eq!((aw, ah), (192, 128));
                    assert_eq!(
                        Rc::as_ptr(&c),
                        bucket_ptr,
                        "size ({w}x{h}) must reuse the exact same 192x128 pooled target"
                    );
                }
                assert_eq!(host.allocations, 2, "expected 0 warm allocs for ({w}x{h})");
                drop(c);
            }
        }

        // 2. Rotating / aspect-changing bounds (width grows while height shrinks:
        //    200x150 -> 202x149 -> ... -> 250x125 -> 196x156) must bucket on the first
        //    rotation step (256x192) and incur ZERO allocations across all remaining frames.
        let mut rot_pool = OffscreenTargetPool::new();
        let mut rot_host = CountingHost { allocations: 0 };
        rot_pool.begin_frame();
        let (r0, rw, rh) = rot_pool.acquire_bucketed(&mut rot_host, 200, 150, 4096).unwrap();
        assert_eq!((rw, rh), (200, 150));
        drop(r0);

        rot_pool.begin_frame();
        let (r1, rw1, rh1) = rot_pool.acquire_bucketed(&mut rot_host, 202, 149, 4096).unwrap();
        assert_eq!((rw1, rh1), (256, 192));
        assert_eq!(rot_host.allocations, 2);
        let rot_ptr = Rc::as_ptr(&r1);
        drop(r1);

        for step in 2..=25u32 {
            rot_pool.begin_frame();
            let req_w = 200 + step * 2;
            let req_h = 150 - step;
            let (c, aw, ah) = rot_pool
                .acquire_bucketed(&mut rot_host, req_w, req_h, 4096)
                .unwrap();
            assert_eq!((aw, ah), (256, 192));
            assert_eq!(Rc::as_ptr(&c), rot_ptr);
            assert_eq!(rot_host.allocations, 2);
            drop(c);
        }
        // Rotating back in the opposing direction (width shrinks, height grows to 156):
        // STILL hits the 256x192 bucket with ZERO new allocations!
        rot_pool.begin_frame();
        let (rb, aw, ah) = rot_pool.acquire_bucketed(&mut rot_host, 196, 156, 4096).unwrap();
        assert_eq!((aw, ah), (256, 192));
        assert_eq!(Rc::as_ptr(&rb), rot_ptr);
        assert_eq!(rot_host.allocations, 2);
        drop(rb);
    }

    #[test]
    fn cold_frame_sibling_captures_near_64mib_limit_are_never_starved() {
        // Codex P1 regression: three 2364x2364 captures require 67,061,952 bytes exact
        // (<= 64 MiB = 67,108,864 bytes), whereas bucketing the first two to 2368x2368
        // would push total to 67,213,376 bytes and drop the third effect on a cold frame.
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        for frame in 0..3 {
            pool.begin_frame();
            let mut active = Vec::new();
            for idx in 0..3 {
                let (c, w, h) = pool
                    .acquire_bucketed(&mut host, 2364, 2364, 4096)
                    .unwrap_or_else(|| {
                        panic!("frame {frame} sibling #{idx} (2364x2364) must not be starved")
                    });
                assert_eq!((w, h), (2364, 2364));
                active.push(c);
            }
            drop(active);
        }
        assert_eq!(host.allocations, 3, "steady-state frames must reuse all 3 exact targets");

        // Codex Round-2 P1 regression: six captures simultaneously growing by +128px
        // from 1544x1544 (57.21 MB) to 1672x1672 (67,094,016 bytes <= 64 MiB) must
        // NEVER drop the 6th capture on the growth frame even if capture #1 took
        // bucket slack, and must immediately settle strictly <= 64 MiB on the next frame.
        let mut grow6_pool = OffscreenTargetPool::new();
        let mut grow6_host = CountingHost { allocations: 0 };
        for (frame, side) in [(0usize, 1544u32), (1, 1672), (2, 1672), (3, 1672)] {
            grow6_pool.begin_frame();
            let per_cap = MAX_POOL_TARGET_BYTES - 4 * u64::from(side) * u64::from(side);
            let mut active = Vec::new();
            for idx in 0..6 {
                let (c, w, h) = grow6_pool
                    .acquire_bucketed_with_cap(&mut grow6_host, side, side, 4096, per_cap)
                    .unwrap_or_else(|| {
                        panic!("frame {frame} sibling #{idx} ({side}x{side}) must NEVER be dropped")
                    });
                assert!(w >= side && h >= side);
                active.push(c);
            }
            if frame >= 2 {
                assert!(
                    grow6_pool.total_bytes() <= MAX_POOL_TARGET_BYTES,
                    "post-rescue frame {frame} must settle within 64 MiB (got {})",
                    grow6_pool.total_bytes()
                );
            }
            drop(active);
        }

        // Codex Round-3 P1 regression: overlapping in-flight deferred frames retaining
        // bucketed handles across `begin_frame()` (two 2000->2048 targets retained while
        // next frame requests two more 2048x2048 targets; exact sum = 4 * 16 MiB = 64 MiB)
        // must account for live in-flight slack and NEVER drop the 4th capture.
        let mut inflight_pool = OffscreenTargetPool::new();
        let mut inflight_host = CountingHost { allocations: 0 };
        inflight_pool.begin_frame();
        let f0: Vec<_> = (0..2)
            .map(|_| {
                inflight_pool
                    .acquire_bucketed(&mut inflight_host, 2000, 2000, 4096)
                    .unwrap()
                    .0
            })
            .collect();
        drop(f0);

        // Frame 1: grow both to 2048x2048 (bucketed to 2112x2112) and KEEP handles alive.
        inflight_pool.begin_frame();
        let mut retained_inflight = Vec::new();
        for _ in 0..2 {
            let (c, w, h) = inflight_pool
                .acquire_bucketed(&mut inflight_host, 2048, 2048, 4096)
                .expect("frame 1 2048x2048 must succeed");
            assert!(w >= 2048 && h >= 2048);
            retained_inflight.push(c);
        }

        // Frame 2 (while Frame 1 handles are STILL alive): request two more 2048x2048 targets.
        inflight_pool.begin_frame();
        for idx in 0..2 {
            let (c, w, h) = inflight_pool
                .acquire_bucketed(&mut inflight_host, 2048, 2048, 4096)
                .unwrap_or_else(|| {
                    panic!("frame 2 overlapping sibling #{idx} (2048x2048) must not be dropped")
                });
            assert!(w >= 2048 && h >= 2048);
            retained_inflight.push(c);
        }
        drop(retained_inflight);
        inflight_pool.begin_frame();
        assert!(
            inflight_pool.total_bytes() <= MAX_POOL_TARGET_BYTES,
            "releasing overlapping frames must trim retained bytes back within 64 MiB"
        );
    }

    #[test]
    fn per_bucket_caps_burst_trim_release_unused_and_drop_teardown() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        // 1. Burst of 20 same-size targets on Frame 1 -> trimmed to hard cap (16) on Frame 2.
        pool.begin_frame();
        let mut weaks = Vec::new();
        let mut burst = Vec::new();
        for _ in 0..20 {
            let (c, bw, bh) = pool.acquire_bucketed(&mut host, 140, 90, 4096).unwrap();
            assert_eq!((bw, bh), (140, 90));
            weaks.push(Rc::downgrade(&c));
            burst.push(c);
        }
        assert_eq!(pool.retained_count(), 20);
        drop(burst);

        // Frame 2: hard cap trims 20 -> MAX_POOL_ENTRIES_PER_BUCKET (16), and reusing 12
        // sustained targets incurs 0 new allocations!
        pool.begin_frame();
        assert_eq!(pool.retained_count(), MAX_POOL_ENTRIES_PER_BUCKET);
        let mut sustained = Vec::new();
        for _ in 0..12 {
            sustained.push(pool.acquire_bucketed(&mut host, 140, 90, 4096).unwrap().0);
        }
        assert_eq!(host.allocations, 20, "sustained reuse must allocate 0 new targets");
        drop(sustained);

        // Frame 3: only 2 used; after `BURST_TRIM_IDLE_FRAMES` idle frames unused
        // surplus trims down to MAX_IDLE_ENTRIES_PER_BUCKET (8).
        pool.begin_frame();
        let mut pair = Vec::new();
        for _ in 0..2 {
            pair.push(pool.acquire_bucketed(&mut host, 140, 90, 4096).unwrap().0);
        }
        drop(pair);
        for _ in 0..BURST_TRIM_IDLE_FRAMES.saturating_sub(1) {
            pool.begin_frame();
        }
        assert_eq!(
            pool.retained_count(),
            MAX_IDLE_ENTRIES_PER_BUCKET,
            "idle burst surplus must trim down to MAX_IDLE_ENTRIES_PER_BUCKET"
        );
        assert_eq!(
            pool.total_bytes(),
            (MAX_IDLE_ENTRIES_PER_BUCKET as u64) * 140 * 90 * 4
        );

        // 2. `release_unused` unwinds both exact and slack byte accounting accurately
        //    (including bucketed slack from a resize).
        pool.begin_frame();
        let (unused, uw, uh) = pool.acquire_bucketed(&mut host, 145, 95, 4096).unwrap();
        assert_eq!((uw, uh), (192, 128));
        assert_eq!(pool.in_use_count(), 1);
        assert!(pool.curr_frame_slack_bytes > 0);
        pool.release_unused(&unused);
        drop(unused);
        assert_eq!(pool.in_use_count(), 0);
        assert_eq!(pool.curr_frame_exact_bytes, 0);
        assert_eq!(pool.curr_frame_slack_bytes, 0);

        // 3. Dropping the pool releases 100% of retained RenderCanvasHandles cleanly.
        drop(pool);
        assert!(
            weaks.iter().all(|w| w.upgrade().is_none()),
            "dropping OffscreenTargetPool must release every retained RenderCanvasHandle"
        );
    }

    #[test]
    fn acquire_for_isolation_falls_back_to_exact_when_headroom_exceeds_budget_or_host_limit() {
        // Budget fits one active 100x100 (40 KB) + one exact 120x100 (48 KB) = 88 KB,
        // but NOT an active 100x100 + bucketed 192x192 (147 KB).
        let mut pool = OffscreenTargetPool::with_max_bytes(90_000);
        let mut host = CountingHost { allocations: 0 };

        // Frame 1: seed available 100x100 target.
        pool.begin_frame();
        let seed = pool.acquire_for_isolation(&mut host, 100, 100, 4096);
        assert!(seed.is_some());
        drop(seed);

        // Frame 2: lease a 100x100 active target (40 KB in_use) AND trigger upward growth
        // for a second target (120x100 = 48 KB). Bucketed headroom would overflow budget
        // against `in_use_bytes`, so it must fall back cleanly to exact (120, 100).
        pool.begin_frame();
        let seed2 = pool.acquire(&mut host, 100, 100);
        assert!(seed2.is_some());
        // Add a smaller available entry so `is_growing` triggers while `seed2` is in_use.
        let mut pool2 = OffscreenTargetPool::with_max_bytes(100_000);
        let mut host2 = CountingHost { allocations: 0 };
        pool2.begin_frame();
        let s_a = pool2.acquire(&mut host2, 100, 100);
        let s_b = pool2.acquire(&mut host2, 100, 100);
        assert!(s_a.is_some() && s_b.is_some());
        drop(s_a);
        drop(s_b);
        pool2.begin_frame();
        let active = pool2.acquire(&mut host2, 100, 100);
        assert!(active.is_some());
        // Remaining budget after active 40 KB is 60 KB: exact 120x100 (48 KB) fits,
        // while bucketed 192x192 (147 KB) does not.
        let grown = pool2.acquire_for_isolation(&mut host2, 120, 100, 4096);
        assert!(grown.is_some(), "exact fallback must succeed within budget");
        if let Some((_c, w, h)) = grown {
            assert_eq!((w, h), (120, 100));
        }
        drop(active);

        // Host allocation failure on oversized bucketed target falls back to exact dimensions.
        struct CappedHost {
            max_w: u32,
        }
        impl DeferredCanvasHost for CappedHost {
            fn make_content_canvas(&mut self, width: u32, height: u32) -> Option<RenderCanvasHandle> {
                if width > self.max_w {
                    return None;
                }
                Some(Rc::new(RefCell::new(Box::new(StubCanvas {
                    w: width,
                    h: height,
                }))))
            }
            fn begin_canvas_content(
                &mut self,
                _canvas: RenderCanvasHandle,
                _clear_color: u32,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _canvas: &RenderCanvasHandle) {}
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
        }
        let mut cap_pool = OffscreenTargetPool::new();
        // Host rejects the 64px-bucketed width (128 > 124) -> must fall back cleanly to exact 120x100.
        let mut cap_host = CappedHost { max_w: 124 };
        cap_pool.begin_frame();
        let init = cap_pool.acquire_for_isolation(&mut cap_host, 100, 100, 4096);
        assert!(init.is_some());
        drop(init);
        cap_pool.begin_frame();
        let fallback = cap_pool.acquire_for_isolation(&mut cap_host, 120, 100, 4096);
        assert!(fallback.is_some(), "host refusal of bucketed size must fall back to exact");
        if let Some((_c, w, h)) = fallback {
            assert_eq!((w, h), (120, 100));
        }
    }

    #[test]
    fn acquire_for_isolation_with_cap_bounds_slack_and_reuse_to_byte_budget() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        // Exact 200x200 = 160,000 bytes; 204x200 = 163,200 bytes fits in 200,000,
        // while 64px-bucketed 320x320 = 409,600 bytes exceeds 200,000 -> falls back to exact.
        pool.begin_frame();
        let t0 = pool
            .acquire_for_isolation_with_cap(&mut host, 200, 200, 4096, 200_000)
            .unwrap();
        assert_eq!((t0.1, t0.2), (200, 200));
        drop(t0);
        pool.begin_frame();
        let t1 = pool
            .acquire_for_isolation_with_cap(&mut host, 204, 200, 4096, 200_000)
            .unwrap();
        assert_eq!((t1.1, t1.2), (204, 200));
        drop(t1);

        // Use a fresh pool containing ONLY the oversized 320x320 canvas (409,600 bytes)
        // so the exact-match fast path cannot satisfy 204x200 and step 2's `e.bytes <= bucket_cap`
        // guard is actually exercised.
        let mut reuse_pool = OffscreenTargetPool::new();
        let mut reuse_host = CountingHost { allocations: 0 };
        reuse_pool.begin_frame();
        let big = reuse_pool.acquire(&mut reuse_host, 320, 320).unwrap();
        drop(big);
        reuse_pool.begin_frame();
        let tight = reuse_pool
            .acquire_for_isolation_with_cap(&mut reuse_host, 204, 200, 4096, 200_000)
            .unwrap();
        assert_eq!((tight.1, tight.2), (204, 200));
        assert_eq!(reuse_host.allocations, 2);

        // Pool-wide slack reservation + pressure fallback (Codex P1/P2 regressions):
        // Four sibling captures growing 2026x2026 -> 2027x2027 (65.74 MB total <= 64 MiB,
        // leaving only 1.37 MB headroom) must NEVER starve the fourth capture on Frame 1
        // or any subsequent frame.
        for &(start_dim, grow_dim) in &[(2000u32, 2001u32), (2026u32, 2027u32)] {
            let mut quad_pool = OffscreenTargetPool::new();
            let mut quad_host = CountingHost { allocations: 0 };
            let per_filter_cap = MAX_POOL_TARGET_BYTES - u64::from(grow_dim) * u64::from(grow_dim) * 4;
            quad_pool.begin_frame();
            let mut f0_handles = Vec::new();
            for _ in 0..4 {
                let (c, w, h) = quad_pool
                    .acquire_for_isolation_with_cap(
                        &mut quad_host,
                        start_dim,
                        start_dim,
                        4096,
                        per_filter_cap,
                    )
                    .expect("frame 0 sibling capture must fit");
                assert!(w >= start_dim && h >= start_dim);
                f0_handles.push(c);
            }
            drop(f0_handles);
            for _ in 0..4 {
                quad_pool.begin_frame();
                let mut handles = Vec::new();
                for idx in 0..4 {
                    let (c, w, h) = quad_pool
                        .acquire_for_isolation_with_cap(
                            &mut quad_host,
                            grow_dim,
                            grow_dim,
                            4096,
                            per_filter_cap,
                        )
                        .unwrap_or_else(|| {
                            panic!(
                                "sibling filter #{idx} ({start_dim}->{grow_dim}) must not be starved"
                            )
                        });
                    assert!(w >= grow_dim && h >= grow_dim);
                    handles.push(c);
                }
                drop(handles);
            }
        }
        let per_filter_cap = MAX_POOL_TARGET_BYTES - 2001u64 * 2001 * 4;

        // Sudden 4th sibling mounting on the same frame 3 siblings took bucket slack:
        // pressure recovery restores exact-sized leases on the next frame so all 4 succeed.
        let mut burst_pool = OffscreenTargetPool::new();
        let mut burst_host = CountingHost { allocations: 0 };
        burst_pool.begin_frame();
        let mut b0 = Vec::new();
        for _ in 0..3 {
            b0.push(
                burst_pool
                    .acquire_for_isolation_with_cap(&mut burst_host, 2000, 2000, 4096, per_filter_cap)
                    .unwrap()
                    .0,
            );
        }
        drop(b0);
        burst_pool.begin_frame();
        let mut b1 = Vec::new();
        for _ in 0..3 {
            b1.push(
                burst_pool
                    .acquire_for_isolation_with_cap(&mut burst_host, 2001, 2001, 4096, per_filter_cap)
                    .unwrap()
                    .0,
            );
        }
        // 4th filter hits pool pressure on mount frame -> arms exact-only recovery.
        let _ = burst_pool.acquire_for_isolation_with_cap(
            &mut burst_host,
            2001,
            2001,
            4096,
            per_filter_cap,
        );
        drop(b1);
        // Next frame must satisfy ALL 4 sibling captures without starvation.
        burst_pool.begin_frame();
        let mut b2 = Vec::new();
        for idx in 0..4 {
            let (c, w, h) = burst_pool
                .acquire_for_isolation_with_cap(&mut burst_host, 2001, 2001, 4096, per_filter_cap)
                .unwrap_or_else(|| panic!("pressure recovery failed to serve sibling #{idx}"));
            assert_eq!((w, h), (2001, 2001));
            b2.push(c);
        }
        drop(b2);
    }

    #[test]
    fn pulsing_animation_across_240_idle_frames_reuses_target_and_evicts_at_idle_threshold() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        // Frame 0: acquire offscreen target for pulsing opacity/blur animation.
        pool.begin_frame();
        let (c0, w0, h0) = pool
            .acquire_for_isolation(&mut host, 320, 180, 4096)
            .expect("initial pulse target");
        let ptr0 = Rc::as_ptr(&c0);
        assert_eq!((w0, h0), (320, 180));
        assert_eq!(host.allocations, 1);
        drop(c0);

        // Pause > 60 frames (120 frames = 1.0s @ 120 Hz, 240 frames = 2.0s @ 120 Hz):
        // must reuse the exact same target with ZERO reallocations.
        for pause in [120u64, 240u64] {
            for _ in 0..pause {
                pool.begin_frame();
            }
            assert_eq!(
                pool.retained_count(),
                1,
                "target must stay warm across {pause} idle frames"
            );
            let (c, w, h) = pool
                .acquire_for_isolation(&mut host, 320, 180, 4096)
                .expect("post-pause reuse");
            assert_eq!((w, h), (320, 180));
            assert_eq!(Rc::as_ptr(&c), ptr0);
            assert_eq!(host.allocations, 1, "expected 0 reallocs after {pause} idle frames");
            drop(c);
        }

        // Remaining idle for full IDLE_EVICT_FRAMES (300) still evicts cleanly.
        for _ in 0..IDLE_EVICT_FRAMES {
            pool.begin_frame();
        }
        assert_eq!(pool.retained_count(), 0);
        assert_eq!(pool.total_bytes(), 0);
    }

    #[test]
    fn cold_exact_and_near_area_requests_reuse_idle_bucketed_targets_without_tiny_hijack() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        // 1. Seed pool with an idle 64px-bucketed 384x384 target (e.g. from a retired card).
        pool.begin_frame();
        let (seed, _, _) = pool.acquire_bucketed(&mut host, 384, 384, 4096).unwrap();
        let seed_ptr = Rc::as_ptr(&seed);
        assert_eq!(host.allocations, 1);
        drop(seed);

        // Cold exact request 339x339 (same 384x384 bucket) reuses idle bucketed target: 0 allocs!
        pool.begin_frame();
        let (c_card, cw, ch) = pool.acquire_bucketed(&mut host, 339, 339, 4096).unwrap();
        assert_eq!((cw, ch), (384, 384));
        assert_eq!(Rc::as_ptr(&c_card), seed_ptr);
        assert_eq!(host.allocations, 1);
        drop(c_card);

        // 2. `@3x` stepped widths (845x204 -> 675x204 -> 475x204): 845/475 = 1.78 <= 2x area
        //    so all three reuse the idle 845x204 target with ZERO extra allocations.
        let mut pill_pool = OffscreenTargetPool::new();
        let mut pill_host = CountingHost { allocations: 0 };
        pill_pool.begin_frame();
        let (p0, pw0, ph0) = pill_pool
            .acquire_bucketed(&mut pill_host, 845, 204, 4096)
            .unwrap();
        let pill_ptr = Rc::as_ptr(&p0);
        assert_eq!((pw0, ph0), (845, 204));
        drop(p0);
        for &(rw, rh) in &[(675u32, 204u32), (475, 204), (675, 204), (845, 204)] {
            pill_pool.begin_frame();
            let (c, aw, ah) = pill_pool
                .acquire_bucketed(&mut pill_host, rw, rh, 4096)
                .unwrap();
            assert_eq!((aw, ah), (845, 204));
            assert_eq!(Rc::as_ptr(&c), pill_ptr);
            assert_eq!(pill_host.allocations, 1);
            drop(c);
        }

        // 3. Tiny 32x32 icon MUST NOT hijack a huge idle 1280x800 fullscreen target.
        let mut screen_pool = OffscreenTargetPool::new();
        let mut screen_host = CountingHost { allocations: 0 };
        screen_pool.begin_frame();
        let (big, _, _) = screen_pool
            .acquire_bucketed(&mut screen_host, 1280, 800, 4096)
            .unwrap();
        let big_ptr = Rc::as_ptr(&big);
        drop(big);
        screen_pool.begin_frame();
        let (tiny, tw, th) = screen_pool
            .acquire_bucketed(&mut screen_host, 32, 32, 4096)
            .unwrap();
        assert_eq!((tw, th), (32, 32));
        assert_ne!(Rc::as_ptr(&tiny), big_ptr);
        assert_eq!(screen_host.allocations, 2);
        drop(tiny);
    }

    #[test]
    fn fifo_reuse_order_preserves_deterministic_canvas_affinity_across_8_same_size_cards() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        // Frame 0: acquire 8 identical 339x339 cards (matching multi-card grids).
        pool.begin_frame();
        let f0: Vec<_> = (0..8)
            .map(|_| pool.acquire_bucketed(&mut host, 339, 339, 4096).unwrap().0)
            .collect();
        let expected_ptrs: Vec<_> = f0.iter().map(Rc::as_ptr).collect();
        assert_eq!(host.allocations, 8);
        drop(f0);

        // Frames 1..10: every card index must receive the exact same canvas pointer
        // (zero swap_remove permutation -> 100% BindGroup & view cache hit rate).
        for frame in 1..=10 {
            pool.begin_frame();
            let leased: Vec<_> = (0..8)
                .map(|_| pool.acquire_bucketed(&mut host, 339, 339, 4096).unwrap().0)
                .collect();
            let ptrs: Vec<_> = leased.iter().map(Rc::as_ptr).collect();
            assert_eq!(
                ptrs, expected_ptrs,
                "frame {frame}: FIFO order must keep per-card canvas affinity identical"
            );
            assert_eq!(host.allocations, 8);
            drop(leased);
        }
    }

    #[test]
    fn take_retained_and_recycle_retained_handle_in_flight_dedup_caps_and_teardown() {
        let mut pool = OffscreenTargetPool::with_max_bytes(4 * 64 * 64 * 4);
        let mut host = CountingHost { allocations: 0 };

        // 1. Seed a 64x64 target and adopt it via `take_retained` (0 allocs).
        pool.begin_frame();
        let c0 = pool.acquire(&mut host, 64, 64).unwrap();
        let c0_ptr = Rc::as_ptr(&c0);
        drop(c0);
        pool.begin_frame();
        let (adopted, aw, ah) = pool
            .take_retained(64, 64, false, 64 * 64 * 4)
            .expect("should adopt idle 64x64 canvas");
        assert_eq!((aw, ah), (64, 64));
        assert_eq!(Rc::as_ptr(&adopted), c0_ptr);
        assert_eq!(pool.retained_count(), 0);
        assert_eq!(pool.total_bytes(), 0);

        // 2. Recycling while another strong ref is still in-flight routes into `in_use`
        //    (preventing same-frame aliasing) and deduplicates repeat recycles.
        let external_ref = Rc::clone(&adopted);
        pool.recycle_retained(Rc::clone(&adopted));
        pool.recycle_retained(adopted);
        assert_eq!(pool.in_use_count(), 1);
        assert_eq!(pool.available.len(), 0);
        assert_eq!(pool.total_bytes(), 64 * 64 * 4);
        // Another acquire on the same frame must allocate a distinct canvas.
        let other = pool.acquire(&mut host, 64, 64).unwrap();
        assert_ne!(Rc::as_ptr(&other), c0_ptr);
        drop(other);
        drop(external_ref);

        // Next frame moves the recycled canvas to available -> reusable with 0 allocs.
        pool.begin_frame();
        assert_eq!(pool.available.len(), 2);
        let reused = pool.acquire(&mut host, 64, 64).unwrap();
        assert_eq!(Rc::as_ptr(&reused), c0_ptr);
        assert_eq!(host.allocations, 2);
        drop(reused);

        // 3. Recycling past budget evicts older idle entries and stays within max_bytes.
        for _ in 0..6 {
            let extra = host.make_content_canvas(64, 64).unwrap();
            pool.recycle_retained(extra);
        }
        assert!(pool.total_bytes() <= 4 * 64 * 64 * 4);
        assert!(pool.retained_count() <= 4);

        // 4. Explicit clear and Drop release 100% of retained targets.
        let probe = {
            let c = pool.acquire(&mut host, 64, 64).unwrap();
            let w = Rc::downgrade(&c);
            drop(c);
            w
        };
        assert!(probe.strong_count() > 0);
        drop(pool);
        assert_eq!(probe.strong_count(), 0, "Drop must release all pooled canvases");
    }

    #[test]
    fn sync_render_domain_clears_on_context_or_ore_switch_and_preserves_same_domain() {
        use std::rc::Weak;

        use nux_render_api::{
            ColorInt, FillRule, ImageDecodeError, NullFactory, OreContextHandle, PersistentFactory,
            RawPath, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderPaint, RenderPath,
            RenderShader,
        };

        struct StubOre {
            base: nux_ore_metal::context::Context,
            inline: Option<Weak<RefCell<dyn nux_ore_metal::context::ContextApi>>>,
        }
        #[allow(non_snake_case)]
        impl nux_ore_metal::context::ContextApi for StubOre {
            fn contextBase(&self) -> &nux_ore_metal::context::Context {
                &self.base
            }
            fn inlineReplayContext(
                &self,
            ) -> Option<Weak<RefCell<dyn nux_ore_metal::context::ContextApi>>> {
                self.inline.clone()
            }
            fn makeBuffer(
                &mut self,
                _: &nux_ore_metal::types::BufferDesc,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn makeTexture(
                &mut self,
                _: &nux_ore_metal::types::TextureDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn makeTextureViewImpl(
                &mut self,
                _: &nux_ore_metal::types::TextureViewDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn makeSampler(
                &mut self,
                _: &nux_ore_metal::types::SamplerDesc,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn makeShaderModule(
                &mut self,
                _: &nux_ore_metal::types::ShaderModuleDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn makeBindGroupLayout(
                &mut self,
                _: &nux_ore_metal::types::BindGroupLayoutDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn makePipeline(
                &mut self,
                _: &nux_ore_metal::types::PipelineDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn makeBindGroup(
                &mut self,
                _: &nux_ore_metal::types::BindGroupDesc<'_>,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn beginRenderPass(
                &mut self,
                _: &nux_ore_metal::types::RenderPassDesc<'_>,
                _: Option<&mut String>,
            ) -> Option<Box<dyn nux_ore_metal::render_pass::RenderPassApi>> {
                None
            }
            fn beginFrame(&mut self, _: &nux_ore_metal::context::FrameDescriptor) {}
            fn endFrame(&mut self) {}
            fn waitForGPU(&mut self) {}
            fn features(&self) -> nux_ore_metal::types::Features {
                nux_ore_metal::types::Features::default()
            }
            fn lastError(&self) -> String {
                String::new()
            }
            fn clearLastError(&self) {}
            fn setLastError(&self, _: &str) {}
            #[allow(unsafe_code)]
            unsafe fn wrapCanvasTexture(
                &mut self,
                _: *mut std::ffi::c_void,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            #[allow(unsafe_code)]
            unsafe fn wrapRiveTexture(
                &mut self,
                _: *mut std::ffi::c_void,
                _: u32,
                _: u32,
            ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
                None
            }
            fn shaderTarget(&self) -> nux_ore_metal::context::ShaderTarget {
                nux_ore_metal::context::ShaderTarget::wgsl
            }
        }

        struct DomainFactory {
            inner: NullFactory,
            ore: Option<OreContextHandle>,
        }
        impl Factory for DomainFactory {
            fn is_render_context(&self) -> bool {
                true
            }
            fn ore(&mut self) -> Option<OreContextHandle> {
                self.ore.clone()
            }
            fn make_render_buffer(
                &mut self,
                t: RenderBufferType,
                f: RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.inner.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_linear_gradient(sx, sy, ex, ey, c, st)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[ColorInt],
                st: &[f32],
            ) -> Box<dyn RenderShader> {
                self.inner.make_radial_gradient(cx, cy, r, c, st)
            }
            fn make_render_path(&mut self, p: RawPath, fr: FillRule) -> Box<dyn RenderPath> {
                self.inner.make_render_path(p, fr)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.inner.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                self.inner.make_render_paint()
            }
            fn decode_image(&mut self, b: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
                self.inner.decode_image(b)
            }
        }

        let make_ore = |inline: Option<Weak<RefCell<dyn nux_ore_metal::context::ContextApi>>>| -> OreContextHandle {
            Rc::new(RefCell::new(StubOre {
                base: nux_ore_metal::new_context_backend_base(
                    nux_ore_metal::types::Features::default(),
                    None,
                ),
                inline,
            }))
        };

        let ore_a = make_ore(None);
        let ore_a_wrapper = make_ore(Some(Rc::downgrade(&ore_a)));
        let ore_b = make_ore(None);

        let mut fac_a_direct = DomainFactory {
            inner: NullFactory,
            ore: Some(Rc::clone(&ore_a)),
        };
        let mut fac_a_wrapped_ore = DomainFactory {
            inner: NullFactory,
            ore: Some(Rc::clone(&ore_a_wrapper)),
        };
        let mut fac_b_direct = DomainFactory {
            inner: NullFactory,
            ore: Some(Rc::clone(&ore_b)),
        };
        let mut host = CountingHost { allocations: 0 };
        let mut pool = OffscreenTargetPool::new();

        // 1. Seed canvas on Domain A (direct ORE A).
        pool.sync_render_domain(&mut fac_a_direct);
        pool.begin_frame();
        let c0 = pool.acquire(&mut host, 64, 64).unwrap();
        let c0_ptr = Rc::as_ptr(&c0);
        let c0_weak = Rc::downgrade(&c0);
        drop(c0);
        assert_eq!(pool.retained_count(), 1);

        // 2. Ephemeral wrapper forwarding to the SAME underlying ORE A must NOT clear the pool!
        pool.sync_render_domain(&mut fac_a_wrapped_ore);
        pool.begin_frame();
        let c1 = pool.acquire(&mut host, 64, 64).unwrap();
        assert_eq!(Rc::as_ptr(&c1), c0_ptr);
        assert_eq!(host.allocations, 1);
        drop(c1);

        // 3. Switching to a different ORE B via RenderCanvasPool::sync_render_domain MUST clear!
        RenderCanvasPool::sync_render_domain(&mut pool, &mut fac_b_direct);
        assert_eq!(
            pool.retained_count(),
            0,
            "switching ORE context must immediately evict old-domain pooled canvases"
        );
        assert!(
            c0_weak.upgrade().is_none(),
            "old-domain pooled canvas must be dropped on ORE switch"
        );
        pool.begin_frame();
        let c2 = pool.acquire(&mut host, 64, 64).unwrap();
        assert_eq!(host.allocations, 2);
        drop(c2);

        // 4. Switching between two PersistentFactory render contexts (even with ore == None)
        //    MUST also clear old-domain pooled canvases!
        let mut pf1 = PersistentFactory::new(DomainFactory {
            inner: NullFactory,
            ore: None,
        });
        let mut pf2 = PersistentFactory::new(DomainFactory {
            inner: NullFactory,
            ore: None,
        });
        pool.sync_render_domain(&mut pf1);
        pool.begin_frame();
        let p1_c = pool.acquire(&mut host, 64, 64).unwrap();
        let p1_weak = Rc::downgrade(&p1_c);
        drop(p1_c);
        assert_eq!(pool.retained_count(), 1);
        let allocs_before_pf_switch = host.allocations;
        // Same PersistentFactory clone preserves the pool:
        let mut pf1_clone = pf1.clone();
        pool.sync_render_domain(&mut pf1_clone);
        assert_eq!(pool.retained_count(), 1);
        // Distinct PersistentFactory clears immediately:
        pool.sync_render_domain(&mut pf2);
        assert_eq!(
            pool.retained_count(),
            0,
            "switching PersistentFactory render_context must evict old-domain pooled canvases"
        );
        assert!(
            p1_weak.upgrade().is_none(),
            "old PersistentFactory pooled canvas must be dropped on render_context switch"
        );
        pool.begin_frame();
        let p2_c = pool.acquire(&mut host, 64, 64).unwrap();
        assert_eq!(host.allocations, allocs_before_pf_switch + 1);
        drop(p2_c);

        // 5. Regression (Round 2 P1 #1): `recycle_retained_for_domain` MUST reject
        //    canvases tagged with a stale/mismatched or dead domain even after the
        //    pool has already synchronized to the new domain!
        let mut dom_pool = OffscreenTargetPool::new();
        let tag_a = CanvasDomainTag::from_factory(&mut fac_a_direct);
        dom_pool.sync_render_domain(&mut fac_b_direct);
        let stale_a_canvas = host.make_content_canvas(64, 64).unwrap();
        let stale_a_weak = Rc::downgrade(&stale_a_canvas);
        RenderCanvasPool::recycle_retained_canvas(
            &mut dom_pool,
            stale_a_canvas,
            Some(&tag_a),
            DeferredFrameLeases::new(),
        );
        assert_eq!(
            dom_pool.retained_count(),
            0,
            "stale domain-A canvas must be rejected when pool is bound to domain B"
        );
        assert!(
            stale_a_weak.upgrade().is_none(),
            "rejected stale canvas must be dropped immediately"
        );
        // Untagged canvas is also rejected when pool is bound to a concrete render domain.
        let untagged_canvas = host.make_content_canvas(64, 64).unwrap();
        let untagged_weak = Rc::downgrade(&untagged_canvas);
        RenderCanvasPool::recycle_retained_canvas(
            &mut dom_pool,
            untagged_canvas,
            None,
            DeferredFrameLeases::new(),
        );
        assert_eq!(dom_pool.retained_count(), 0);
        assert!(untagged_weak.upgrade().is_none());
        // Dead-domain canvas is rejected even on an unbound pool.
        let mut fresh_pool = OffscreenTargetPool::new();
        let dead_tag = {
            let mut ephem_pf = PersistentFactory::new(DomainFactory {
                inner: NullFactory,
                ore: None,
            });
            CanvasDomainTag::from_factory(&mut ephem_pf)
        };
        assert!(dead_tag.is_dead());
        let dead_canvas = host.make_content_canvas(64, 64).unwrap();
        let dead_weak = Rc::downgrade(&dead_canvas);
        RenderCanvasPool::recycle_retained_canvas(
            &mut fresh_pool,
            dead_canvas,
            Some(&dead_tag),
            DeferredFrameLeases::new(),
        );
        assert_eq!(fresh_pool.retained_count(), 0);
        assert!(dead_weak.upgrade().is_none());
    }

    #[test]
    fn output_pool_declines_leases_above_per_bucket_cap_to_prevent_glyph_churn() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        // Frame 0: 20 identical 32x32 glyph outputs via `RenderCanvasPool`:
        // first 16 lease from the pool, 17..20 return `None` (so the caller's
        // retained fallback holds those 4 steadily without per-frame pool churn).
        pool.begin_frame();
        let mut leased_0 = Vec::new();
        let mut declined_0 = 0usize;
        for _ in 0..20 {
            if let Some(c) = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 32, 32) {
                leased_0.push(c);
            } else {
                declined_0 += 1;
            }
        }
        assert_eq!(leased_0.len(), MAX_POOL_ENTRIES_PER_BUCKET);
        assert_eq!(declined_0, 4);
        assert_eq!(host.allocations, MAX_POOL_ENTRIES_PER_BUCKET);
        drop(leased_0);

        // Frames 1..=10: all 16 pooled canvases reuse cleanly with ZERO warm
        // allocations and ZERO per-frame evictions!
        for frame in 1..=10 {
            pool.begin_frame();
            assert_eq!(pool.retained_count(), MAX_POOL_ENTRIES_PER_BUCKET);
            let mut leased = Vec::new();
            let mut declined = 0usize;
            for _ in 0..20 {
                if let Some(c) =
                    RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 32, 32)
                {
                    leased.push(c);
                } else {
                    declined += 1;
                }
            }
            assert_eq!(leased.len(), MAX_POOL_ENTRIES_PER_BUCKET);
            assert_eq!(declined, 4);
            assert_eq!(
                host.allocations, MAX_POOL_ENTRIES_PER_BUCKET,
                "frame {frame}: >16 identical glyphs must incur 0 warm pool allocations"
            );
            drop(leased);
        }
    }

    #[test]
    fn deferred_frame_commit_token_pins_leases_across_multi_draw_and_unpins_on_commit_or_abandon() {
        use nux_render_api::{DeferredFrameCommitToken, DeferredFrameProducerGuard};
        use std::sync::Arc;

        struct TokenHost {
            allocations: usize,
            token: Option<Arc<DeferredFrameCommitToken>>,
        }
        impl DeferredCanvasHost for TokenHost {
            fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
                self.allocations += 1;
                Some(Rc::new(RefCell::new(Box::new(StubCanvas { w, h }))))
            }
            fn content_canvas_image(
                &mut self,
                canvas: &RenderCanvasHandle,
            ) -> Option<Rc<dyn RenderImage>> {
                Some(canvas.borrow().render_image())
            }
            fn begin_canvas_content(
                &mut self,
                _: RenderCanvasHandle,
                _: nux_render_api::ColorInt,
            ) -> Option<Box<dyn Renderer>> {
                None
            }
            fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
            fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
                self.token.clone()
            }
        }

        let mut pool = OffscreenTargetPool::new();
        let tok0 = Arc::new(DeferredFrameCommitToken::new_pending());
        let mut host = TokenHost {
            allocations: 0,
            token: Some(Arc::clone(&tok0)),
        };

        // Draw 1 within open deferred frame `tok0`: lease c1, then drop strong ref
        // (simulating a warm color-view cache hit where DeferredSession doesn't hold c1).
        pool.begin_frame();
        let c1 = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 64, 64).unwrap();
        let c1_ptr = Rc::as_ptr(&c1);
        drop(c1);

        // Draw 2 within the SAME open deferred frame `tok0` (`is_in_flight() == true`):
        // `begin_frame()` MUST keep c1 pinned in `in_use`, leasing a DISTINCT canvas c2!
        pool.begin_frame();
        assert_eq!(pool.in_use_count(), 1, "uncommitted deferred lease must stay pinned");
        let c2 = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 64, 64).unwrap();
        let c2_ptr = Rc::as_ptr(&c2);
        assert_ne!(c2_ptr, c1_ptr, "multi-draw within one deferred frame must never alias");
        assert_eq!(host.allocations, 2);
        drop(c2);

        // Once deferred replay commits (`tok0.mark_committed()`), next frame immediately reuses both!
        tok0.mark_committed();
        let guard1 = DeferredFrameProducerGuard::new();
        let tok1 = guard1.token();
        // Simulate an external culled filter/pipeline cache retaining a strong Arc to `tok1`!
        let external_strong_ref = Arc::clone(&tok1);
        host.token = Some(Arc::clone(&tok1));
        pool.begin_frame();
        assert_eq!(pool.in_use_count(), 0);
        let r1 = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 64, 64).unwrap();
        let r2 = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 64, 64).unwrap();
        assert_eq!(host.allocations, 2, "committed canvases must return cleanly to pool");
        drop((r1, r2));

        // Abandoned deferred frame: dropping the producer guard transitions `tok1` from
        // PENDING -> ABANDONED even while `external_strong_ref` remains alive forever,
        // immediately unpinning both canvases on the next `begin_frame()`!
        host.token = None;
        drop(guard1);
        assert!(external_strong_ref.is_abandoned());
        assert!(!external_strong_ref.is_committed());
        assert!(!external_strong_ref.is_in_flight());
        pool.begin_frame();
        assert_eq!(
            pool.in_use_count(),
            0,
            "abandoned deferred frame must never leak pinned canvases even with live strong token refs"
        );
        let r3 = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 64, 64).unwrap();
        assert_eq!(host.allocations, 2);
        drop(r3);
        drop(external_strong_ref);

        // Recycled retained canvas with an active in-flight deferred frame token MUST
        // stay in `in_use` (never `available`) even when `Rc::strong_count == 1`, so
        // a subsequent same-sized acquire in the same open deferred frame gets a
        // distinct canvas instead of overwriting the backing texture before replay!
        let guard2 = DeferredFrameProducerGuard::new();
        let tok2 = guard2.token();
        host.token = Some(Arc::clone(&tok2));
        pool.begin_frame();
        let retained_canvas = host.make_content_canvas(96, 96).unwrap();
        let retained_ptr = Rc::as_ptr(&retained_canvas);
        assert_eq!(Rc::strong_count(&retained_canvas), 1);
        RenderCanvasPool::recycle_retained_canvas(
            &mut pool,
            retained_canvas,
            None,
            DeferredFrameLeases::from_arc(Some(&tok2)),
        );
        assert_eq!(
            pool.in_use_count(),
            1,
            "recycled retained canvas with in-flight deferred token must enter in_use"
        );
        let second = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 96, 96).unwrap();
        assert_ne!(
            Rc::as_ptr(&second),
            retained_ptr,
            "same-frame lease must never alias an in-flight recycled retained canvas"
        );
        drop(second);
        // Once `tok2` commits, next frame moves the recycled canvas to `available` for reuse.
        tok2.mark_committed();
        drop(guard2);
        host.token = None;
        pool.begin_frame();
        assert_eq!(pool.in_use_count(), 0);
        let allocs_before_reuse = host.allocations;
        let reused_a = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 96, 96).unwrap();
        let reused_b = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 96, 96).unwrap();
        assert_eq!(host.allocations, allocs_before_reuse);
        assert!(
            Rc::as_ptr(&reused_a) == retained_ptr || Rc::as_ptr(&reused_b) == retained_ptr,
            "committed recycled canvas must return cleanly to available pool on next frame"
        );
        drop((reused_a, reused_b));

        // Overlapping deferred frames A and B: BOTH sample a retained canvas, then
        // newer frame B is abandoned BEFORE older frame A replays! Recycling the
        // canvas MUST still pin it in `in_use` until A finishes!
        let guard_a = DeferredFrameProducerGuard::new();
        let tok_a = guard_a.token();
        let guard_b = DeferredFrameProducerGuard::new();
        let tok_b = guard_b.token();
        let mut overlap_leases = DeferredFrameLeases::new();
        overlap_leases.record(&tok_a);
        overlap_leases.record(&tok_b);
        drop(guard_b); // Newer frame B abandoned BEFORE older frame A replays!
        assert!(tok_b.is_abandoned() && tok_a.is_in_flight());
        pool.begin_frame();
        let overlap_canvas = host.make_content_canvas(112, 112).unwrap();
        let overlap_ptr = Rc::as_ptr(&overlap_canvas);
        RenderCanvasPool::recycle_retained_canvas(&mut pool, overlap_canvas, None, overlap_leases);
        assert_eq!(
            pool.in_use_count(),
            1,
            "abandoning newer frame B must not release canvas while older frame A is still in flight"
        );
        // Even across a subsequent `begin_frame()`, A still pins `overlap_canvas`.
        pool.begin_frame();
        assert_eq!(pool.in_use_count(), 1);
        let distinct = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 112, 112).unwrap();
        assert_ne!(Rc::as_ptr(&distinct), overlap_ptr);
        drop(distinct);
        // Once A commits, next `begin_frame()` releases `overlap_canvas` cleanly!
        tok_a.mark_committed();
        drop(guard_a);
        pool.begin_frame();
        assert_eq!(pool.in_use_count(), 0);
    }

    #[test]
    fn oversized_pooled_outputs_settle_back_to_exact_dimensions_and_reclaim_excess_vram() {
        // 1. Moderate shrink (1024x1024 -> steady 960x960): reuses during transient
        //    frames 1..29, then settles to exact 960x960 on frame 30 and evicts 1024x1024.
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };
        pool.begin_frame();
        let (big, bw, bh) = pool.acquire_bucketed(&mut host, 1024, 1024, 4096).unwrap();
        assert_eq!((bw, bh), (1024, 1024));
        drop(big);
        for frame in 1..OVERSIZED_SETTLE_EXACT_FRAMES {
            pool.begin_frame();
            let (c, cw, ch) = pool.acquire_bucketed(&mut host, 960, 960, 4096).unwrap();
            assert_eq!((cw, ch), (1024, 1024), "frame {frame} should reuse oversized backing");
            assert_eq!(host.allocations, 1);
            drop(c);
        }
        // Frame 30: settled -> allocates exact 960x960 and evicts oversized 1024x1024!
        pool.begin_frame();
        let (exact, ew, eh) = pool.acquire_bucketed(&mut host, 960, 960, 4096).unwrap();
        assert_eq!((ew, eh), (960, 960), "settled resize must return to exact dimensions");
        assert_eq!(host.allocations, 2);
        assert_eq!(pool.retained_count(), 1, "settled oversized 1024x1024 must be evicted");
        assert_eq!(pool.total_bytes(), 960 * 960 * 4);
        let exact_ptr = Rc::as_ptr(&exact);
        drop(exact);
        // Frame 31+: exact fast-path reuse with 0 allocs!
        pool.begin_frame();
        let (steady, sw, sh) = pool.acquire_bucketed(&mut host, 960, 960, 4096).unwrap();
        assert_eq!((sw, sh), (960, 960));
        assert_eq!(Rc::as_ptr(&steady), exact_ptr);
        assert_eq!(host.allocations, 2);
        drop(steady);

        // 2. Dramatic shrink (> 2x area & >= 256 KiB excess within +128px slack:
        //    256x1024 = 1 MiB -> 128x896 = 448 KiB) settles promptly in
        //    OVERSIZED_FAST_SETTLE_EXACT_FRAMES (4) frames!
        let mut fast_pool = OffscreenTargetPool::new();
        let mut fast_host = CountingHost { allocations: 0 };
        fast_pool.begin_frame();
        let (f_big, _, _) = fast_pool
            .acquire_bucketed(&mut fast_host, 256, 1024, 4096)
            .unwrap();
        drop(f_big);
        for frame in 1..OVERSIZED_FAST_SETTLE_EXACT_FRAMES {
            fast_pool.begin_frame();
            let (c, cw, ch) = fast_pool
                .acquire_bucketed(&mut fast_host, 128, 896, 4096)
                .unwrap();
            assert_eq!(
                (cw, ch),
                (256, 1024),
                "frame {frame} should reuse before fast-settle threshold"
            );
            drop(c);
        }
        fast_pool.begin_frame();
        let (f_ex, ew2, eh2) = fast_pool
            .acquire_bucketed(&mut fast_host, 128, 896, 4096)
            .unwrap();
        assert_eq!((ew2, eh2), (128, 896), "fast settle must shrink in 4 steady frames");
        assert_eq!(fast_pool.retained_count(), 1);
        assert_eq!(fast_pool.total_bytes(), 128 * 896 * 4);
        drop(f_ex);
    }

    #[test]
    fn render_canvas_pool_declines_over_cap_slack_rescue_without_begin_frame_thrash() {
        // Regression: when `output_pool` already holds active bucketed canvases
        // with voluntary slack filling `max_bytes`, `RenderCanvasPool::acquire_exact_canvas`
        // (`decline_over_bucket_cap == true`) MUST decline over-cap `exact_rescue`
        // (letting the caller fall back to its own stable retained surface) rather
        // than allocating over-cap and thrashing via `begin_frame()` eviction!
        let mut pool = OffscreenTargetPool::with_max_bytes(4 * 1024 * 1024); // 4 MiB cap
        let mut host = CountingHost { allocations: 0 };

        // Frame 0: warm a 512x512 (1 MiB) canvas, then grow to 544x544 so
        // `acquire_bucketed` allocates a 640x640 (1.6384 MiB) bucketed canvas with slack.
        pool.begin_frame();
        let (a0, _, _) = pool.acquire_bucketed(&mut host, 512, 512, 4096).unwrap();
        drop(a0);
        pool.begin_frame();
        let (a1, aw, ah) = pool.acquire_bucketed(&mut host, 544, 544, 4096).unwrap();
        assert!(aw > 544 || ah > 544, "growing request must create voluntary bucket slack");
        // Fill remaining pool headroom with a second 768x768 (2.359 MiB) lease:
        // total_bytes ~ 3.997 MiB <= 4 MiB, active_slack > 0.
        let b1 = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 768, 768).unwrap();
        let allocs_before = host.allocations;

        // Request an extra 384x384 (576 KiB) exact canvas via `RenderCanvasPool`:
        // `exact_in_use` (544*544*4 + 768*768*4 = 3,543,040 B) + 589,824 B <= 4 MiB,
        // while `total_bytes` (576*576*4 + 768*768*4 = 3,686,400 B) + 589,824 B > 4 MiB!
        // `RenderCanvasPool` callers MUST decline over-cap slack rescue instead of
        // entering an alloc-then-evict thrash loop at `begin_frame()`.
        let declined = RenderCanvasPool::acquire_exact_canvas(&mut pool, &mut host, 384, 384);
        assert!(
            declined.is_none(),
            "RenderCanvasPool caller with retained fallback must decline over-cap slack rescue instead of entering an alloc-then-evict thrash loop"
        );
        assert_eq!(host.allocations, allocs_before);
        assert!(
            pool.total_bytes() <= 4 * 1024 * 1024,
            "pool must stay strictly within max_bytes"
        );
        drop((a1, b1));
    }
}
