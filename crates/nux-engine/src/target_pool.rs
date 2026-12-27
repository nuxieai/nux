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

use nux_render_api::{DeferredCanvasHost, RenderCanvasHandle};

/// Maximum aggregate RGBA8 backing bytes retained by the offscreen target pool
/// (`64 MiB`, matching `MAX_SHADER_AGGREGATE_TARGET_BYTES`).
pub const MAX_POOL_TARGET_BYTES: u64 = 64 * 1024 * 1024;

/// Number of unused frames before an idle pooled canvas is evicted.
pub const IDLE_EVICT_FRAMES: u64 = 60;

struct PooledCanvas {
    canvas: RenderCanvasHandle,
    width: u32,
    height: u32,
    bytes: u64,
    last_used_frame: u64,
}

/// Reusable pool of offscreen [`RenderCanvasHandle`]s with per-frame lease
/// tracking, byte-budget enforcement, and idle eviction.
pub struct OffscreenTargetPool {
    available: Vec<PooledCanvas>,
    in_use: Vec<PooledCanvas>,
    total_bytes: u64,
    frame_counter: u64,
    max_bytes: u64,
}

impl Default for OffscreenTargetPool {
    fn default() -> Self {
        Self::new()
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
            available: Vec::new(),
            in_use: Vec::new(),
            total_bytes: 0,
            frame_counter: 0,
            max_bytes,
        }
    }

    /// Starts a new frame: returns finished prior-frame leases to the available
    /// pool while keeping any canvas still referenced by an open deferred
    /// recording or in-flight frame (`Rc::strong_count > 1`) leased, and evicts
    /// entries unused for at least [`IDLE_EVICT_FRAMES`].
    pub fn begin_frame(&mut self) {
        self.frame_counter = self.frame_counter.saturating_add(1);
        let now = self.frame_counter;
        let mut still_in_use = Vec::new();
        for mut entry in self.in_use.drain(..) {
            if Rc::strong_count(&entry.canvas) > 1 {
                entry.last_used_frame = now;
                still_in_use.push(entry);
            } else {
                self.available.push(entry);
            }
        }
        self.in_use = still_in_use;
        let mut retained = Vec::with_capacity(self.available.len());
        for entry in self.available.drain(..) {
            if Rc::strong_count(&entry.canvas) == 1
                && now.saturating_sub(entry.last_used_frame) >= IDLE_EVICT_FRAMES
            {
                self.total_bytes = self.total_bytes.saturating_sub(entry.bytes);
            } else {
                retained.push(entry);
            }
        }
        self.available = retained;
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
        if width == 0 || height == 0 {
            return None;
        }
        let needed_bytes = u64::from(width)
            .checked_mul(u64::from(height))
            .and_then(|px| px.checked_mul(4))?;
        if needed_bytes > self.max_bytes {
            return None;
        }

        // Fast path: reuse an unreferenced available canvas with exact matching dimensions.
        if let Some(pos) = self.available.iter().position(|e| {
            e.width == width && e.height == height && Rc::strong_count(&e.canvas) == 1
        }) {
            let mut entry = self.available.swap_remove(pos);
            entry.last_used_frame = self.frame_counter;
            let handle = Rc::clone(&entry.canvas);
            self.in_use.push(entry);
            return Some(handle);
        }

        // Evict least-recently-used available canvases until `needed_bytes` fits.
        while self.total_bytes.saturating_add(needed_bytes) > self.max_bytes {
            let oldest_pos = self
                .available
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.last_used_frame)
                .map(|(i, _)| i);
            let Some(pos) = oldest_pos else {
                // Active leases in the current frame already fill the budget.
                return None;
            };
            let evicted = self.available.swap_remove(pos);
            self.total_bytes = self.total_bytes.saturating_sub(evicted.bytes);
        }

        let canvas = host.make_content_canvas(width, height)?;
        let handle = Rc::clone(&canvas);
        self.total_bytes = self.total_bytes.saturating_add(needed_bytes);
        self.in_use.push(PooledCanvas {
            canvas,
            width,
            height,
            bytes: needed_bytes,
            last_used_frame: self.frame_counter,
        });
        Some(handle)
    }

    /// Leases an offscreen canvas covering at least `(width, height)` for
    /// `PushIsolation` and `PushFilter` captures, eliminating per-frame
    /// reallocation thrashing when translating/viewport-clamped bounds shift by
    /// 1-3px per frame:
    ///
    /// 1. Exact match in `available` -> immediate reuse.
    /// 2. Smallest `available` canvas within `+128px` on each axis -> reuse
    ///    with zero allocation (handles shrinking/jittering bounds).
    /// 3. If an `available` canvas was just outgrown within `128px` (active
    ///    upward resize), allocates a 64px-bucketed canvas (up to `max_dim`)
    ///    so subsequent growth frames reuse it.
    /// 4. Otherwise allocates exact `(width, height)` with zero wasted padding.
    ///
    /// Returns `(canvas, actual_width, actual_height)`.
    pub fn acquire_for_isolation(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        self.acquire_for_isolation_with_cap(host, width, height, max_dim, self.max_bytes)
    }

    /// Like [`Self::acquire_for_isolation`], additionally bounding reused or
    /// bucketed canvas slack to at most `max_bucket_bytes` (falling back to exact
    /// `(width, height)` when headroom would exceed `max_bucket_bytes`).
    pub fn acquire_for_isolation_with_cap(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
        max_bucket_bytes: u64,
    ) -> Option<(RenderCanvasHandle, u32, u32)> {
        if width == 0 || height == 0 {
            return None;
        }
        let bucket_cap = max_bucket_bytes.min(self.max_bytes);
        // 1. Exact dimension hit.
        if let Some(pos) = self.available.iter().position(|e| {
            e.width == width && e.height == height && Rc::strong_count(&e.canvas) == 1
        }) {
            let mut entry = self.available.swap_remove(pos);
            entry.last_used_frame = self.frame_counter;
            let handle = Rc::clone(&entry.canvas);
            let (ew, eh) = (entry.width, entry.height);
            self.in_use.push(entry);
            return Some((handle, ew, eh));
        }

        // 2. Reuse smallest available canvas that covers `(width, height)` within 128px slack
        //    and within `bucket_cap`.
        const MAX_SLACK: u32 = 128;
        let max_w = width.saturating_add(MAX_SLACK);
        let max_h = height.saturating_add(MAX_SLACK);
        if let Some(pos) = self
            .available
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                Rc::strong_count(&e.canvas) == 1
                    && e.width >= width
                    && e.height >= height
                    && e.width <= max_w
                    && e.height <= max_h
                    && e.bytes <= bucket_cap
            })
            .min_by_key(|(_, e)| e.bytes)
            .map(|(i, _)| i)
        {
            let mut entry = self.available.swap_remove(pos);
            entry.last_used_frame = self.frame_counter;
            let handle = Rc::clone(&entry.canvas);
            let (ew, eh) = (entry.width, entry.height);
            self.in_use.push(entry);
            return Some((handle, ew, eh));
        }

        // 3. Detect active upward resize from a recently-used slightly smaller canvas
        //    and round up to 64px buckets (+64px headroom) so remaining animation frames hit.
        let is_growing = self.available.iter().any(|e| {
            Rc::strong_count(&e.canvas) == 1
                && (e.width <= width && e.height <= height)
                && (e.width < width || e.height < height)
                && width.saturating_sub(e.width) <= MAX_SLACK
                && height.saturating_sub(e.height) <= MAX_SLACK
        });
        let (alloc_w, alloc_h) = if is_growing {
            let align64 = |v: u32| -> u32 {
                let rem = v % 64;
                if rem == 0 {
                    v
                } else {
                    v.saturating_add(64u32.saturating_sub(rem))
                }
            };
            let bw = align64(width.saturating_add(64)).min(max_dim.max(width));
            let bh = align64(height.saturating_add(64)).min(max_dim.max(height));
            let in_use_bytes = self
                .in_use
                .iter()
                .fold(0u64, |acc, e| acc.saturating_add(e.bytes));
            let bucket_bytes = u64::from(bw)
                .checked_mul(u64::from(bh))
                .and_then(|px| px.checked_mul(4));
            if bucket_bytes.is_some_and(|b| {
                b <= bucket_cap && in_use_bytes.saturating_add(b) <= self.max_bytes
            }) {
                (bw, bh)
            } else {
                (width, height)
            }
        } else {
            (width, height)
        };

        if let Some(handle) = self.acquire(host, alloc_w, alloc_h) {
            return Some((handle, alloc_w, alloc_h));
        }
        if alloc_w != width || alloc_h != height {
            let handle = self.acquire(host, width, height)?;
            return Some((handle, width, height));
        }
        None
    }

    /// Releases all pooled canvases (called on `Sleep` or scene reset).
    pub fn clear(&mut self) {
        self.available.clear();
        self.in_use.clear();
        self.total_bytes = 0;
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
    fn acquire_for_isolation_preserves_exact_initial_size_reuses_slack_and_buckets_growth() {
        let mut pool = OffscreenTargetPool::new();
        let mut host = CountingHost { allocations: 0 };

        // 1. Brand-new static isolation target allocates exact requested dimensions.
        pool.begin_frame();
        let r0 = pool.acquire_for_isolation(&mut host, 300, 150, 4096);
        assert!(r0.is_some(), "initial isolation acquire should succeed");
        if let Some((c0, w0, h0)) = r0 {
            assert_eq!((w0, h0), (300, 150));
            assert_eq!(host.allocations, 1);
            drop(c0);
        }

        // 2. Shrinking bounds within +128px slack reuse existing backing with zero allocations.
        pool.begin_frame();
        let r1 = pool.acquire_for_isolation(&mut host, 290, 140, 4096);
        assert!(r1.is_some(), "slack reuse acquire should succeed");
        if let Some((c1, w1, h1)) = r1 {
            assert_eq!((w1, h1), (300, 150));
            assert_eq!(host.allocations, 1);
            drop(c1);
        }

        // 3. Active upward growth from an available slightly smaller target allocates
        //    a 64px-bucketed canvas (+64px headroom) so subsequent growth frames hit.
        pool.begin_frame();
        let r2 = pool.acquire_for_isolation(&mut host, 305, 155, 4096);
        assert!(r2.is_some(), "growth bucket acquire should succeed");
        if let Some((c2, w2, h2)) = r2 {
            assert_eq!((w2, h2), (384, 256));
            assert_eq!(host.allocations, 2);
            drop(c2);
        }

        // 4. Subsequent growth steps up to (384, 256) reuse with zero allocations.
        for (req_w, req_h) in [(320, 170), (350, 200), (384, 256)] {
            pool.begin_frame();
            let r = pool.acquire_for_isolation(&mut host, req_w, req_h, 4096);
            assert!(r.is_some(), "bucketed reuse acquire should succeed");
            if let Some((c, w, h)) = r {
                assert_eq!((w, h), (384, 256));
                assert_eq!(host.allocations, 2);
                drop(c);
            }
        }

        // 5. Growth clamped to `max_dim` never exceeds `max_dim`.
        pool.begin_frame();
        let r3 = pool.acquire_for_isolation(&mut host, 390, 260, 400);
        assert!(r3.is_some(), "clamped growth acquire should succeed");
        if let Some((c3, w3, h3)) = r3 {
            assert_eq!((w3, h3), (400, 384));
            assert_eq!(host.allocations, 3);
            drop(c3);
        }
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
        let mut cap_host = CappedHost { max_w: 130 };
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

        // When a larger canvas (320x320 = 409,600 bytes) sits in `available`,
        // a tight `max_bucket_bytes` (200,000) must NOT reuse it for a 204x200 request.
        pool.begin_frame();
        let big = pool.acquire(&mut host, 320, 320).unwrap();
        drop(big);
        pool.begin_frame();
        let tight = pool
            .acquire_for_isolation_with_cap(&mut host, 204, 200, 4096, 200_000)
            .unwrap();
        assert_eq!((tight.1, tight.2), (204, 200));
    }
}
