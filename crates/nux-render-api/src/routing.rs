//! Factory and deferred-canvas routing from upstream e949498e.
//!
//! The source forward-declared pointers retain the same context/canvas identity
//! through closure-scoped Rust owners, without importing a concrete backend.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    sync::{
        Arc, Weak as SyncWeak,
        atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering},
    },
};

use crate::{
    ColorInt, Factory, GUARANTEED_TEXTURE_SIZE, PersistentFactoryWeak, RenderCanvas, RenderImage,
    Renderer,
};

/// Tri-state deferred frame completion and in-flight lease token.
///
/// Separates two distinct lifecycle questions that an `AtomicBool` conflates:
/// - **Committed** (`is_committed()`): whether the deferred frame's ORE work
///   replayed and submitted cleanly, so GPU pipelines, views, BindGroups, and
///   static filter caches created in that frame may be trusted on later frames.
/// - **In-flight** (`is_in_flight()`): whether the deferred frame is still open
///   for recording or awaiting replay, so `OffscreenTargetPool` must keep any
///   canvas written or sampled during that frame pinned against reuse/aliasing.
///
/// External caches may hold strong `Arc<DeferredFrameCommitToken>` references
/// to inspect `is_committed()` across frames without ever pinning pooled
/// canvases after frame completion or abandonment, because the deferred frame
/// producer (`DeferredSession` / `DeferredFrame`) holds a
/// [`DeferredFrameProducerGuard`] that transitions `PENDING -> ABANDONED` on
/// drop if the frame never commits.
#[derive(Debug)]
pub struct DeferredFrameCommitToken {
    state: AtomicU8,
    active_producers: AtomicUsize,
    has_producer_guards: bool,
}

impl DeferredFrameCommitToken {
    const STATE_PENDING: u8 = 0;
    const STATE_COMMITTED: u8 = 1;
    const STATE_ABANDONED: u8 = 2;

    /// Creates a new pending (in-flight, uncommitted) standalone deferred frame token.
    #[inline]
    pub fn new_pending() -> Self {
        Self {
            state: AtomicU8::new(Self::STATE_PENDING),
            active_producers: AtomicUsize::new(0),
            has_producer_guards: false,
        }
    }

    /// Creates an already-committed standalone deferred frame token (primarily for tests).
    #[inline]
    pub fn new_committed() -> Self {
        Self {
            state: AtomicU8::new(Self::STATE_COMMITTED),
            active_producers: AtomicUsize::new(0),
            has_producer_guards: false,
        }
    }

    /// Returns `true` only once the deferred frame replayed and submitted cleanly.
    #[inline]
    pub fn is_committed(&self) -> bool {
        self.state.load(Ordering::Acquire) == Self::STATE_COMMITTED
    }

    /// Returns `true` while any recording or snapshot producer for this deferred
    /// frame is still open/awaiting replay (or, for standalone tokens without
    /// producer guards, while the state is `PENDING`).
    #[inline]
    pub fn is_in_flight(&self) -> bool {
        if self.has_producer_guards {
            self.active_producers.load(Ordering::Acquire) > 0
        } else {
            self.state.load(Ordering::Acquire) == Self::STATE_PENDING
        }
    }

    /// Returns `true` when the deferred frame was abandoned or failed replay/submission.
    #[inline]
    pub fn is_abandoned(&self) -> bool {
        self.state.load(Ordering::Acquire) == Self::STATE_ABANDONED
    }

    /// Marks the deferred frame as cleanly committed (`is_committed() == true`).
    #[inline]
    pub fn mark_committed(&self) {
        self.state.store(Self::STATE_COMMITTED, Ordering::Release);
    }

    /// Marks the deferred frame as abandoned/failed (`is_committed() == false`,
    /// `is_abandoned() == true`).
    #[inline]
    pub fn mark_abandoned(&self) {
        self.state.store(Self::STATE_ABANDONED, Ordering::Release);
    }

    /// Completes replay of a standalone token, marking it committed on `true`
    /// and abandoned on `false`.
    #[inline]
    pub fn finish(&self, committed: bool) {
        if committed {
            self.mark_committed();
        } else {
            self.mark_abandoned();
        }
    }
}

impl Default for DeferredFrameCommitToken {
    fn default() -> Self {
        Self::new_pending()
    }
}

/// RAII producer guard owning one outstanding recording or snapshot lease on a
/// [`DeferredFrameCommitToken`].
///
/// Held by the active `DeferredSession` (tied to the session handle lifetime,
/// not retained screen renderers) and cloned into each snapshotted
/// `DeferredFrame`. Every guard retires at most once via [`Self::finish`],
/// [`Self::retire`], or `Drop`; the token stays `is_in_flight() == true` until
/// ALL outstanding recording and snapshot guards have retired, and transitions
/// `PENDING -> ABANDONED` (never overwriting `COMMITTED`) when the last guard
/// retires without committing.
pub struct DeferredFrameProducerGuard {
    token: Arc<DeferredFrameCommitToken>,
    retired: AtomicBool,
}

impl DeferredFrameProducerGuard {
    pub fn new() -> Self {
        let token = Arc::new(DeferredFrameCommitToken {
            state: AtomicU8::new(DeferredFrameCommitToken::STATE_PENDING),
            active_producers: AtomicUsize::new(1),
            has_producer_guards: true,
        });
        Self {
            token,
            retired: AtomicBool::new(false),
        }
    }

    #[inline]
    pub fn token(&self) -> Arc<DeferredFrameCommitToken> {
        Arc::clone(&self.token)
    }

    /// Records the replay outcome for this specific producer (`committed`) and
    /// retires its in-flight lease without prematurely releasing other
    /// outstanding snapshots sharing the same token. A failed replay invalidates
    /// any earlier commitment on the shared token so resources created after an
    /// earlier snapshot are never treated as committed.
    #[inline]
    pub fn finish(&self, committed: bool) {
        if committed {
            self.token.mark_committed();
        } else {
            self.token.mark_abandoned();
        }
        self.retire();
    }

    /// Retires this producer's in-flight lease idempotently; if this was the
    /// final live producer and the token is still `PENDING`, transitions it to
    /// `ABANDONED`.
    #[inline]
    pub fn retire(&self) {
        if !self.retired.swap(true, Ordering::AcqRel)
            && self.token.active_producers.fetch_sub(1, Ordering::AcqRel) == 1
        {
            let _ = self.token.state.compare_exchange(
                DeferredFrameCommitToken::STATE_PENDING,
                DeferredFrameCommitToken::STATE_ABANDONED,
                Ordering::Release,
                Ordering::Relaxed,
            );
        }
    }
}

impl Default for DeferredFrameProducerGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for DeferredFrameProducerGuard {
    fn clone(&self) -> Self {
        self.token.active_producers.fetch_add(1, Ordering::Relaxed);
        Self {
            token: Arc::clone(&self.token),
            retired: AtomicBool::new(false),
        }
    }
}

impl Drop for DeferredFrameProducerGuard {
    fn drop(&mut self) {
        self.retire();
    }
}

/// Set of non-owning [`DeferredFrameCommitToken`] leases tracking every open
/// deferred frame that wrote or sampled a canvas.
///
/// Uses a single inline slot for the common non-overlapping case (zero heap
/// allocation) and spills to a small `Vec` only when two or more distinct
/// deferred frames simultaneously overlap on the same canvas (e.g. pipelined
/// frames A and B both reading a warm static cache, where abandoning B first
/// must NOT release the canvas while A is still awaiting replay).
#[derive(Default, Clone)]
pub struct DeferredFrameLeases {
    first: Option<SyncWeak<DeferredFrameCommitToken>>,
    extra: Vec<SyncWeak<DeferredFrameCommitToken>>,
}

impl DeferredFrameLeases {
    #[inline]
    pub fn new() -> Self {
        Self::default()
    }

    #[inline]
    pub fn from_arc(token: Option<&Arc<DeferredFrameCommitToken>>) -> Self {
        Self {
            first: token.filter(|t| t.is_in_flight()).map(Arc::downgrade),
            extra: Vec::new(),
        }
    }

    #[inline]
    pub fn from_weak(token: Option<SyncWeak<DeferredFrameCommitToken>>) -> Self {
        let first = token.filter(|w| w.upgrade().is_some_and(|t| t.is_in_flight()));
        Self {
            first,
            extra: Vec::new(),
        }
    }

    #[inline]
    fn weak_is_in_flight(weak: &SyncWeak<DeferredFrameCommitToken>) -> bool {
        weak.upgrade().is_some_and(|tok| tok.is_in_flight())
    }

    /// Removes any leases whose deferred frame has already committed, been
    /// abandoned, or been dropped.
    pub fn prune_finished(&mut self) {
        if self.first.as_ref().is_some_and(|w| !Self::weak_is_in_flight(w)) {
            self.first = None;
        }
        if !self.extra.is_empty() {
            self.extra.retain(Self::weak_is_in_flight);
            if self.first.is_none() && !self.extra.is_empty() {
                self.first = Some(self.extra.swap_remove(0));
            }
        }
    }

    #[inline]
    fn contains_arc(&self, token: &Arc<DeferredFrameCommitToken>) -> bool {
        let ptr = Arc::as_ptr(token);
        if self
            .first
            .as_ref()
            .is_some_and(|w| w.strong_count() > 0 && std::ptr::eq(w.as_ptr(), ptr))
        {
            return true;
        }
        self.extra
            .iter()
            .any(|w| w.strong_count() > 0 && std::ptr::eq(w.as_ptr(), ptr))
    }

    /// Records that open deferred frame `token` wrote or sampled this canvas,
    /// preserving any earlier overlapping in-flight leases.
    pub fn record(&mut self, token: &Arc<DeferredFrameCommitToken>) {
        if !token.is_in_flight() {
            self.prune_finished();
            return;
        }
        if self.contains_arc(token) {
            return;
        }
        self.prune_finished();
        let weak = Arc::downgrade(token);
        if self.first.is_none() {
            self.first = Some(weak);
        } else {
            self.extra.push(weak);
        }
    }

    /// Merges all still-in-flight leases from `other` into `self`.
    pub fn merge_from(&mut self, other: Self) {
        self.prune_finished();
        if let Some(w) = other.first
            && let Some(tok) = w.upgrade()
            && tok.is_in_flight()
        {
            self.record(&tok);
        }
        for w in other.extra {
            if let Some(tok) = w.upgrade()
                && tok.is_in_flight()
            {
                self.record(&tok);
            }
        }
    }

    /// Returns `true` if ANY recorded deferred frame is still open/in-flight.
    #[inline]
    pub fn is_in_flight(&self) -> bool {
        self.first.as_ref().is_some_and(Self::weak_is_in_flight)
            || self.extra.iter().any(Self::weak_is_in_flight)
    }

    /// Clears all recorded leases.
    #[inline]
    pub fn clear(&mut self) {
        self.first = None;
        self.extra.clear();
    }
}

pub type OreContextHandle = Rc<RefCell<dyn nux_ore_metal::context::ContextApi>>;
pub type WeakOreContextHandle = Weak<RefCell<dyn nux_ore_metal::context::ContextApi>>;
pub type RenderCanvasHandle = Rc<RefCell<Box<dyn RenderCanvas>>>;
pub type DeferredCanvasHostHandle = Rc<RefCell<dyn DeferredCanvasHost>>;

/// Returns a weak handle to the stable underlying ORE context identity,
/// unwrapping ephemeral forwarding wrappers (such as `OwnedContext`) via
/// `inlineReplayContext()` when available.
#[inline]
pub fn stable_ore_weak(ore: &OreContextHandle) -> WeakOreContextHandle {
    ore.borrow()
        .inlineReplayContext()
        .filter(|w| w.strong_count() > 0)
        .unwrap_or_else(|| Rc::downgrade(ore))
}

/// Returns `true` when `weak` still points to the same live underlying ORE
/// context as `ore`, unwrapping ephemeral forwarding wrappers via
/// `inlineReplayContext()` when available to prevent both false mismatches
/// across per-draw wrappers and raw-pointer ABA hazards after context teardown.
#[inline]
pub fn weak_ore_matches(weak: &WeakOreContextHandle, ore: &OreContextHandle) -> bool {
    let Some(prev_raw) = weak.upgrade() else {
        return false;
    };
    if Rc::ptr_eq(&prev_raw, ore) {
        return true;
    }
    let prev_stable = stable_ore_weak(&prev_raw);
    let cur_stable = stable_ore_weak(ore);
    prev_stable
        .upgrade()
        .zip(cur_stable.upgrade())
        .is_some_and(|(a, b)| Rc::ptr_eq(&a, &b))
}

/// Keep the typed canvas owner behind the lower ORE forward-declaration seam.
pub fn canvas_texture_info(
    canvas: &RenderCanvasHandle,
) -> nux_ore_metal::context::CanvasTextureInfo {
    let value = canvas.borrow();
    let mut info = value
        .ore_texture_info()
        .unwrap_or(nux_ore_metal::context::CanvasTextureInfo {
            canvas: std::ptr::null_mut(),
            texture: std::ptr::null_mut(),
            width: value.width(),
            height: value.height(),
            owner: None,
        });
    // A backend may project through a retained typed bridge instead of the
    // source allocation itself. Keep that projection alongside the canvas.
    info.owner = Some(Rc::new((Rc::clone(canvas), info.owner.take())));
    info
}

/// Recover the typed source canvas while leaving its backend projection alive.
pub fn canvas_texture_owner(
    info: &nux_ore_metal::context::CanvasTextureInfo,
) -> Option<RenderCanvasHandle> {
    info.owner
        .as_ref()?
        .downcast_ref::<(RenderCanvasHandle, Option<Rc<dyn std::any::Any>>)>()
        .map(|(canvas, _)| Rc::clone(canvas))
}

/// `renderer/cmd/deferred_canvas_host.hpp`.
///
/// The returned renderer is a scoped proxy into the host's recording state.
/// The scripting owner invalidates its Lua renderer before ending the content
/// bracket, exactly as it does for an immediate canvas frame.
pub trait DeferredCanvasHost {
    /// Whether the renderer used for composites starts without inherited clips.
    fn composite_drops_clips(&self) -> bool {
        false
    }
    /// Capability of the canvas this host hands out, not merely its factory.
    fn supports_layer_mask(&self) -> bool {
        false
    }
    /// The longest side a canvas from this host can have. A host with no device
    /// to ask answers the size every renderer can hold.
    fn max_canvas_dim(&self) -> u32 {
        GUARANTEED_TEXTURE_SIZE
    }
    /// Allocates the canvas whose content this host is about to take. A
    /// recording host can hand back an unbacked canvas and leave the pixels to
    /// whoever replays, while a host that draws immediately must return one
    /// with a real texture. `None` means this host cannot provide one, and the
    /// caller draws normally instead.
    fn make_content_canvas(&mut self, width: u32, height: u32) -> Option<RenderCanvasHandle>;

    /// The image a composite should sample to get this canvas's pixels.
    /// Usually the canvas's own render image, but a backend that stores canvas
    /// textures bottom-up can hand back a Y-flipped companion instead.
    fn content_canvas_image(&mut self, canvas: &RenderCanvasHandle) -> Option<Rc<dyn RenderImage>>;

    /// A renderer to issue the composite through, or `None` to use the one
    /// that was drawing. The caller re-applies the current transform, since a
    /// fresh renderer shares no state with the original.
    fn composite_renderer(&mut self) -> Option<Box<dyn Renderer>> {
        None
    }

    fn begin_canvas_content(
        &mut self,
        canvas: RenderCanvasHandle,
        clear_color: ColorInt,
    ) -> Option<Box<dyn Renderer>>;
    fn end_canvas_content(&mut self, canvas: &RenderCanvasHandle);

    /// Returns `true` when this host preserves target pixels across
    /// [`Self::resume_canvas_content`] and executes [`Self::flush_interleaved_ore`]
    /// in chronological recording order.
    fn supports_interleaved_ore(&self) -> bool {
        false
    }

    /// Reports whether the host is currently recording into an open offscreen
    /// canvas (`begin_canvas_content` / `resume_canvas_content`) rather than a
    /// screen target, or `None` when the host does not track recording state.
    fn is_recording_canvas_content(&self) -> Option<bool> {
        None
    }

    /// Returns a shared completion & lease token for the currently recording
    /// deferred frame when recorded GPU work executes later during replay
    /// (`None` for immediate backends whose GPU work has already executed inline).
    ///
    /// The token starts pending (`is_in_flight() == true`, `is_committed() == false`),
    /// transitions to committed (`is_committed() == true`, `is_in_flight() == false`)
    /// only once the recorded frame's ORE work replays and submits cleanly, and
    /// transitions to abandoned (`is_committed() == false`, `is_in_flight() == false`)
    /// on frame drop/reset/replay failure/submission failure so pooled canvases
    /// never stay pinned across abandoned frames.
    fn deferred_frame_commit_token(&self) -> Option<Arc<DeferredFrameCommitToken>> {
        None
    }

    /// Re-opens `canvas` for 2D vector drawing while preserving its existing
    /// pixels (`LoadAction::preserveRenderTarget`).
    fn resume_canvas_content(&mut self, _canvas: RenderCanvasHandle) -> Option<Box<dyn Renderer>> {
        None
    }

    /// Marks an interleaved ORE synchronization boundary so subsequent canvas
    /// or screen draws sample ORE outputs written before this call.
    fn flush_interleaved_ore(&mut self) {}

    /// Returns the current ORE command stream byte offset when the host supports
    /// hoisting independent ORE producer passes ahead of an open offscreen canvas.
    fn begin_independent_ore(&self) -> Option<u32> {
        None
    }

    /// Synchronizes an independent ORE producer pass (`<shader>` without
    /// `layer_canvas`, `<scene3d>`, `<model3d>`) whose ORE commands started at
    /// `ore_begin` (from [`Self::begin_independent_ore`]) and write solely to
    /// `output_canvas` without reading the currently open offscreen canvas.
    ///
    /// Hosts that support hoisting place the independent ORE slice immediately
    /// before the open offscreen canvas segment (merging adjacent independent
    /// slices into one pre-canvas batch) instead of splitting the open canvas
    /// with a `preserve_contents` round-trip. Falls back to
    /// [`Self::flush_interleaved_ore`] if hoisting is unsupported or a
    /// write-after-read hazard is detected.
    fn hoist_independent_ore(
        &mut self,
        _output_canvas: &RenderCanvasHandle,
        _ore_begin: Option<u32>,
    ) {
        self.flush_interleaved_ore();
    }
}

/// Non-owning identity of the rendering domain (`render_context` /
/// `persistent_context` and stable underlying ORE context) that allocated a
/// [`RenderCanvasHandle`]. Stored on retained surfaces and checked when
/// recycling into a [`RenderCanvasPool`] so canvases allocated on one device
/// or renderer can never enter another device's pool.
#[derive(Clone, Default)]
pub struct CanvasDomainTag {
    render_ctx: Option<PersistentFactoryWeak>,
    ore: Option<WeakOreContextHandle>,
}

impl CanvasDomainTag {
    /// Captures the active rendering domain of `factory`.
    pub fn from_factory(factory: &mut dyn Factory) -> Self {
        let render_ctx = factory
            .render_context()
            .or_else(|| factory.persistent_context())
            .map(|c| c.downgrade());
        let ore = factory.ore().as_ref().map(stable_ore_weak);
        Self { render_ctx, ore }
    }

    /// Returns `true` when this domain is bound to a concrete `render_context`
    /// or ORE context (as opposed to a stateless headless mock factory).
    #[inline]
    pub fn is_bound_to_context(&self) -> bool {
        self.render_ctx.is_some() || self.ore.is_some()
    }

    /// Returns `true` when any bound `render_context` or ORE handle has already
    /// been destroyed.
    #[inline]
    pub fn is_dead(&self) -> bool {
        self.render_ctx.as_ref().is_some_and(|w| !w.is_alive())
            || self.ore.as_ref().is_some_and(|w| w.upgrade().is_none())
    }

    /// Returns `true` when both `self` and `other` belong to the exact same
    /// live rendering domain (ABA-proof via `Weak::upgrade` + `Rc::ptr_eq`).
    pub fn matches(&self, other: &Self) -> bool {
        let ctx_matches = match (&self.render_ctx, &other.render_ctx) {
            (Some(a), Some(b)) => a.ptr_eq_live(b),
            (None, None) => true,
            _ => false,
        };
        let ore_matches = match (&self.ore, &other.ore) {
            (Some(a), Some(b)) => a
                .upgrade()
                .zip(b.upgrade())
                .is_some_and(|(ra, rb)| weak_ore_matches(&stable_ore_weak(&ra), &rb)),
            (None, None) => true,
            _ => false,
        };
        ctx_matches && ore_matches
    }
}

/// Frame-managed pool of offscreen [`RenderCanvasHandle`] targets exposed by
/// `nux-engine`'s `OffscreenTargetPool` so `nux-render-api` GPU runners
/// ([`crate::FilterGpuCache`], [`crate::ShaderHookGpuCache`]) can lease
/// transient per-frame output canvases and recycle retired retained canvases
/// without allocating standalone per-node `RenderCanvas` backings.
pub trait RenderCanvasPool {
    /// Ensures pooled canvases belong to `factory`'s active rendering domain
    /// (backing `render_context` / `persistent_context` and `ore()` context),
    /// clearing stale entries if the caller switched devices or renderers.
    fn sync_render_domain(&mut self, _factory: &mut dyn crate::Factory) {}

    /// Leases a 64px-bucketed offscreen canvas covering at least `(width, height)`
    /// (clamped to `max_dim` and bounded by `max_bucket_bytes`) for the current
    /// frame, returning `(canvas, backing_width, backing_height)`.
    ///
    /// Returned canvases remain exclusively leased for the current frame (zero
    /// same-frame aliasing in deferred replay) and return to the available pool
    /// on the next frame start once `Rc::strong_count == 1`.
    fn acquire_bucketed_canvas(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
        max_dim: u32,
        max_bucket_bytes: u64,
    ) -> Option<(RenderCanvasHandle, u32, u32)>;

    /// Leases an exact `(width, height)` offscreen canvas for the current frame
    /// (used when the consumer requires 1:1 UV or matching depth dimensions).
    fn acquire_exact_canvas(
        &mut self,
        host: &mut dyn DeferredCanvasHost,
        width: u32,
        height: u32,
    ) -> Option<RenderCanvasHandle>;

    /// Returns a freshly leased canvas back to the available pool within the
    /// same frame when wrapping or pass setup aborts before any GPU work uses it.
    fn release_unused_canvas(&mut self, canvas: &RenderCanvasHandle);

    /// Takes ownership of an idle pooled canvas covering `(width, height)` for
    /// cross-frame retention (e.g. static leaf-image filter cache or `nux_prev`
    /// temporal feedback), removing it from pool byte accounting so the caller
    /// owns its lifetime and later recycles it via [`Self::recycle_retained_canvas`].
    fn take_retained_canvas(
        &mut self,
        width: u32,
        height: u32,
        allow_oversized: bool,
        max_bucket_bytes: u64,
    ) -> Option<(RenderCanvasHandle, u32, u32)>;

    /// Recycles a retired, resized, or evicted retained canvas back into the pool
    /// so future frames reuse its GPU backing textures instead of destroying them.
    ///
    /// When `domain` is supplied (or the pool is bound to a concrete render
    /// domain), implementations MUST discard canvases whose originating domain
    /// does not match the pool's active render domain.
    ///
    /// When `deferred_leases` contains any open/in-flight deferred frame that
    /// read or wrote `canvas`, implementations MUST retain the canvas in
    /// `in_use` (never `available`) until ALL such deferred frames have
    /// committed or been abandoned.
    fn recycle_retained_canvas(
        &mut self,
        canvas: RenderCanvasHandle,
        domain: Option<&CanvasDomainTag>,
        deferred_leases: DeferredFrameLeases,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Factory, NullFactory, RenderCanvasError, RenderCanvasFrame, RenderImage};
    use std::cell::Cell;

    struct ProjectionDrop(Rc<Cell<bool>>);
    impl Drop for ProjectionDrop {
        fn drop(&mut self) {
            self.0.set(true);
        }
    }
    struct ProjectingCanvas(Rc<Cell<bool>>);
    impl RenderCanvas for ProjectingCanvas {
        fn is_backed(&self) -> bool {
            true
        }
        fn width(&self) -> u32 {
            3
        }
        fn height(&self) -> u32 {
            4
        }
        fn render_image(&self) -> Rc<dyn RenderImage> {
            Rc::from(NullFactory::new().decode_image(&[]).unwrap())
        }
        fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
            Some(nux_ore_metal::context::CanvasTextureInfo {
                canvas: std::ptr::null_mut(),
                texture: std::ptr::null_mut(),
                width: self.width(),
                height: self.height(),
                owner: Some(Rc::new(ProjectionDrop(self.0.clone()))),
            })
        }
        fn begin_frame_with_mode(
            &mut self,
            _: ColorInt,
            _mode: crate::RenderCanvasFrameMode,
        ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
            Err(RenderCanvasError::unsupported())
        }
    }

    #[test]
    fn canvas_packet_retains_both_typed_canvas_and_backend_projection() {
        let dropped = Rc::new(Cell::new(false));
        let canvas: RenderCanvasHandle =
            Rc::new(RefCell::new(Box::new(ProjectingCanvas(dropped.clone()))));
        let info = canvas_texture_info(&canvas);
        assert!(
            !dropped.get(),
            "forming the packet must not drop the bridge"
        );
        let recovered = canvas_texture_owner(&info).expect("typed canvas owner");
        assert!(Rc::ptr_eq(&canvas, &recovered));
        drop(info);
        assert!(
            dropped.get(),
            "the packet owns the independent bridge retain"
        );
    }
}
