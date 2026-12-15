/*
 * Mechanical translation of the complete pinned source file.
 * Upstream source revision: 0d8bb5a342f84a53119a6817c46ad1739cb7b696
 * The literal source is retained below in declaration/order form.
 */

// /*
//  * Copyright 2022 Rive
//  */
//
// #pragma once
//
// #include "rive/math/raw_path.hpp"
// #include "rive/renderer.hpp"
// #include "rive/renderer/trivial_block_allocator.hpp"
//
// #include <memory>
// #include <optional>
//
// namespace rive
// {
// class GrInnerFanTriangulator;
// struct StrokeParams;
//
// // RenderPath implementation for Rive's pixel local storage renderer.
// class RiveRenderPath : public LITE_RTTI_OVERRIDE(RenderPath, RiveRenderPath)
// {
// public:
//     RiveRenderPath() = default;
//     RiveRenderPath(FillRule fillRule, RawPath& rawPath);
//
//     void rewind() override;
//     void fillRule(FillRule rule) override { m_fillRule = rule; }
//
//     void moveTo(float x, float y) override;
//     void lineTo(float x, float y) override;
//     void cubicTo(float ox, float oy, float ix, float iy, float x, float y)
//         override;
//     void close() override;
//
//     void addPath(CommandPath* p, const Mat2D& m) override
//     {
//         addRenderPath(p->renderPath(), m);
//     }
//     void addRenderPath(const RenderPath* path, const Mat2D& matrix) override;
//     void addRenderPathBackwards(const RenderPath* path,
//                                 const Mat2D& transform) override;
//     void addRawPath(const RawPath& path) override;
//     const RawPath& getRawPath() const { return m_rawPath; }
//     FillRule getFillRule() const { return m_fillRule; }
//
//     const AABB& getBounds() const;
//     // Approximates the area of the path by linearizing it with a coarse
//     // tolerance of 8px in artboard space.
//     constexpr static float kCoarseAreaTolerance = 8;
//     float getCoarseArea() const;
//     // Determine if the path's signed, post-transform area is positive.
//     bool isClockwiseDominant(const Mat2D& viewMatrix) const;
//     uint64_t getRawPathMutationID() const;
//
//     // Returns this path's cached triangulation, or null if it doesn't have one
//     // for its current geometry.
//     // NOTE: An inner-fan triangulation of this path is transform- and
//     // fill-rule-independent (both are applied when its output is emitted), so
//     // one instance serves every draw and transform.
//     GrInnerFanTriangulator* cachedTriangulator() const;
//
//     // Builds a triangulation.
//     //
//     // Generational: the first sighting for a given geometry builds it in
//     // 'perFrameAllocator', where it dies with the frame, so a path that mutates
//     // every frame is never charged for retaining a triangulation it can't
//     // reuse. Only on the second sighting does the path allocate persistent
//     // storage of its own and cache the triangulator.
//     //
//     // Costs real CPU time, so callers gate this; see cachedTriangulator().
//     GrInnerFanTriangulator* createTriangulator(
//         TrivialBlockAllocator& perFrameAllocator) const;
//
//     // 1-dimensional feathering along the normal vector quits looking like a
//     // blur when there is strong curvature. This method returns a copy of the
//     // path with shorter, flatter curves that will more accurately depict a
//     // gaussian blur when drawn with the given feather.
//     //
//     // TODO: Move this work to the GPU.
//     rcp<RiveRenderPath> makeSoftenedCopyForFeathering(float feather,
//                                                       float matrixMaxScale);
//
// #ifdef DEBUG
//     // Allows ref holders to guarantee the rawPath doesn't mutate during a
//     // specific time.
//     void lockRawPathMutations() const { ++m_rawPathMutationLockCount; }
//     void unlockRawPathMutations() const
//     {
//         assert(m_rawPathMutationLockCount > 0);
//         --m_rawPathMutationLockCount;
//     }
// #endif
//
//     static float calculateBoundsOutset(const std::optional<StrokeParams>&,
//                                        float feather);
//
//     IAABB calculatePixelBounds(const Mat2D& matrix,
//                                const std::optional<StrokeParams>& strokeParams,
//                                float feather) const;
//
// private:
//     FillRule m_fillRule = FillRule::nonZero;
//     RawPath m_rawPath;
//     mutable AABB m_bounds;
//     mutable float m_coarseArea;
//     mutable uint64_t m_rawPathMutationID;
//
//     // Cached inner-fan triangulation, in a dedicated allocator so it outlives
//     // any single frame. Allocated only once a path has been asked to
//     // triangulate the same geometry twice; invalidated when
//     // m_rawPathMutationID changes. See createTriangulator().
//     mutable std::unique_ptr<TrivialBlockAllocator> m_triangulatorAllocator;
//     mutable GrInnerFanTriangulator* m_cachedTriangulator = nullptr;
//     mutable uint64_t m_cachedTriangulatorMutationID = 0;
//     // Geometry seen once, but not yet a second time, so not cached yet.
//     // Mutation IDs start at 1, so 0 means "nothing seen".
//     mutable uint64_t m_triangulatorFirstSightingMutationID = 0;
//
//     enum Dirt
//     {
//         kPathBoundsDirt = 1 << 0,
//         kRawPathMutationIDDirt = 1 << 1,
//         kPathCoarseAreaDirt = 1 << 2,
//         kAllDirt = ~0,
//     };
//
//     mutable uint32_t m_dirt = kAllDirt;
//     RIVE_DEBUG_CODE(mutable int m_rawPathMutationLockCount = 0;)
// };
// } // namespace rive
#![allow(dead_code)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
use crate::mechanical_port::source::include::rive::refcnt_hpp::{
    rcp, static_rcp_cast, RefCntTarget,
};
use crate::mechanical_port::source::include::rive::renderer_hpp::{RenderPath, RenderPathContract};
use crate::mechanical_port::source::include::utils::lite_rtti_hpp::{
    LiteRttiBase, LiteRttiCastFrom, LiteRttiTypeId, CONST_ID,
};
use nux_render_api::{
    Aabb, FillRule, Mat2D, PathVerb, RawPath, RawPathRef, RenderPath as ApiRenderPath, Vec2D,
};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Cached object-space midpoint-fan fill tessellation retained on a static `RiveRenderPath`.
///
/// Keyed by `(mutation_id, scale_octave, directions)` so panning, rotating, and zooming within
/// a 2x scale octave share immutable pre-compiled logical spans and contours via `Rc` with zero
/// per-frame cloning or allocation. Straight-line-only paths store `scale_octave: None` and stay
/// valid across all zoom scales.
pub(crate) struct CachedFillTessellation {
    pub(crate) mutation_id: u64,
    pub(crate) scale_octave: Option<i16>,
    pub(crate) directions: u8,
    pub(crate) spans: Vec<crate::tessellation_relocation::LogicalTessSpan>,
    pub(crate) contours: Vec<crate::gpu::ContourData>,
    pub(crate) base_instance: u32,
    pub(crate) instance_count: u32,
}

#[repr(C)]
pub struct RiveRenderPath {
    pub(crate) base: RenderPath,
    pub m_fillRule: FillRule,
    pub m_rawPath: RawPath,
    pub m_bounds: Cell<Aabb>,
    pub m_coarseArea: Cell<f32>,
    pub m_rawPathMutationID: Cell<u64>,
    pub(crate) m_cachedTriangulator:
        RefCell<Option<Rc<crate::gr_triangulator::InnerFanTriangulator>>>,
    pub(crate) m_cachedTriangulatorMutationID: Cell<u64>,
    pub(crate) m_triangulatorFirstSightingMutationID: Cell<u64>,
    pub(crate) m_cachedFillTessellation: RefCell<Option<Rc<CachedFillTessellation>>>,
    pub(crate) m_fillFirstSightingMutationID: Cell<u64>,
    #[cfg(test)]
    pub(crate) m_fillCacheHits: Cell<u32>,
    pub m_dirt: Cell<u32>,
    #[cfg(debug_assertions)]
    pub m_rawPathMutationLockCount: Cell<i32>,
}
impl Default for RiveRenderPath {
    fn default() -> Self {
        Self {
            base: unsafe { RenderPath::new_for_owner::<Self>() },
            m_fillRule: FillRule::NonZero,
            m_rawPath: RawPath::new(),
            m_bounds: Cell::new(Aabb::new(0.0, 0.0, 0.0, 0.0)),
            m_coarseArea: Cell::new(0.0),
            m_rawPathMutationID: Cell::new(0),
            m_cachedTriangulator: RefCell::new(None),
            m_cachedTriangulatorMutationID: Cell::new(0),
            m_triangulatorFirstSightingMutationID: Cell::new(0),
            m_cachedFillTessellation: RefCell::new(None),
            m_fillFirstSightingMutationID: Cell::new(0),
            #[cfg(test)]
            m_fillCacheHits: Cell::new(0),
            m_dirt: Cell::new(u32::MAX),
            #[cfg(debug_assertions)]
            m_rawPathMutationLockCount: Cell::new(0),
        }
    }
}
impl RiveRenderPath {
    pub const kCoarseAreaTolerance: f32 = 8.0;
    pub fn new_with_raw_path(fill_rule: FillRule, raw_path: &mut RawPath) -> Self {
        let mut path = Self::default();
        path.m_fillRule = fill_rule;
        path.m_rawPath.swap(raw_path);
        path.m_rawPath.prune_empty_segments();
        path
    }
    pub fn getRawPath(&self) -> &RawPath {
        &self.m_rawPath
    }
    pub fn getFillRule(&self) -> FillRule {
        self.m_fillRule
    }
    pub fn getBounds(&self) -> Aabb {
        if self.m_dirt.get() & Self::K_PATH_BOUNDS_DIRT != 0 {
            // The source caches RawPath::bounds() until the next owner mutation.
            self.m_bounds.set(
                self.m_rawPath
                    .bounds()
                    .unwrap_or(Aabb::new(0.0, 0.0, 0.0, 0.0)),
            );
            self.m_dirt
                .set(self.m_dirt.get() & !Self::K_PATH_BOUNDS_DIRT);
        }
        self.m_bounds.get()
    }
    pub fn getCoarseArea(&self) -> f32 {
        if self.m_dirt.get() & Self::K_PATH_COARSE_AREA_DIRT != 0 {
            self.m_coarseArea.set(
                crate::mechanical_port::source::renderer::src::rive_render_path_cpp::coarse_area(
                    &self.m_rawPath,
                ),
            );
            self.m_dirt
                .set(self.m_dirt.get() & !Self::K_PATH_COARSE_AREA_DIRT);
        }
        self.m_coarseArea.get()
    }
    pub fn isClockwiseDominant(&self, view: Mat2D) -> bool {
        let a = self.getCoarseArea();
        a * crate::draw::mat2d_determinant(view) >= 0.0
    }
    pub fn getRawPathMutationID(&self) -> u64 {
        static UNIQUE_ID_COUNTER: AtomicU64 = AtomicU64::new(0);
        if self.m_dirt.get() & Self::K_RAW_PATH_MUTATION_ID_DIRT != 0 {
            self.m_rawPathMutationID.set(
                UNIQUE_ID_COUNTER
                    .fetch_add(1, Ordering::SeqCst)
                    .wrapping_add(1),
            );
            self.m_dirt
                .set(self.m_dirt.get() & !Self::K_RAW_PATH_MUTATION_ID_DIRT);
        }
        self.m_rawPathMutationID.get()
    }
    pub(crate) fn cachedTriangulator(
        &self,
    ) -> Option<Rc<crate::gr_triangulator::InnerFanTriangulator>> {
        crate::mechanical_port::source::renderer::src::rive_render_path_cpp::cached_triangulator(
            self,
        )
    }
    pub(crate) fn createTriangulator(
        &self,
        per_frame_allocator: &mut crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::TrivialBlockAllocator,
    ) -> Rc<crate::gr_triangulator::InnerFanTriangulator> {
        crate::mechanical_port::source::renderer::src::rive_render_path_cpp::create_triangulator(
            self,
            per_frame_allocator,
        )
    }
    pub fn makeSoftenedCopyForFeathering(&self, feather: f32, matrix_max_scale: f32) -> rcp<Self> {
        crate::mechanical_port::source::include::rive::refcnt_hpp::make_rcp(|| {
            crate::mechanical_port::source::renderer::src::rive_render_path_cpp::softened_copy(
                self,
                feather,
                matrix_max_scale,
            )
        })
    }
    pub fn rewind(&mut self) {
        self.assertRawPathMutationsUnlocked();
        self.m_rawPath.rewind();
        self.m_cachedFillTessellation.borrow_mut().take();
        self.m_fillFirstSightingMutationID.set(0);
        self.m_dirt.set(u32::MAX);
    }
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.assertRawPathMutationsUnlocked();
        self.m_rawPath.move_to(x, y);
        self.m_dirt.set(u32::MAX);
    }
    pub fn line_to(&mut self, x: f32, y: f32) {
        self.assertRawPathMutationsUnlocked();
        self.m_rawPath.inject_implicit_move_if_needed_for_owner();
        let point = Vec2D::new(x, y);
        if self.m_rawPath.points().last().copied() != Some(point) {
            self.m_rawPath.line(point);
        }
        self.m_dirt.set(u32::MAX);
    }
    pub fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        self.assertRawPathMutationsUnlocked();
        self.m_rawPath.inject_implicit_move_if_needed_for_owner();
        let points = [Vec2D::new(ox, oy), Vec2D::new(ix, iy), Vec2D::new(x, y)];
        if self.m_rawPath.points().last().copied() != Some(points[0])
            || points[0] != points[1]
            || points[1] != points[2]
        {
            self.m_rawPath.cubic(points[0], points[1], points[2]);
        }
        self.m_dirt.set(u32::MAX);
    }
    pub fn close(&mut self) {
        self.assertRawPathMutationsUnlocked();
        self.m_rawPath.close();
        self.m_dirt.set(u32::MAX);
    }
    #[cfg(debug_assertions)]
    pub(crate) fn assertRawPathMutationsUnlocked(&self) {
        assert_eq!(self.m_rawPathMutationLockCount.get(), 0);
    }
    #[cfg(not(debug_assertions))]
    pub(crate) fn assertRawPathMutationsUnlocked(&self) {}
    #[cfg(debug_assertions)]
    pub fn lockRawPathMutations(&self) {
        self.m_rawPathMutationLockCount
            .set(self.m_rawPathMutationLockCount.get() + 1);
    }
    #[cfg(not(debug_assertions))]
    pub fn lockRawPathMutations(&self) {}
    #[cfg(debug_assertions)]
    pub fn unlockRawPathMutations(&self) {
        assert!(self.m_rawPathMutationLockCount.get() > 0);
        self.m_rawPathMutationLockCount
            .set(self.m_rawPathMutationLockCount.get() - 1);
    }
    #[cfg(not(debug_assertions))]
    pub fn unlockRawPathMutations(&self) {}
}
impl RiveRenderPath {
    pub(crate) const K_PATH_BOUNDS_DIRT: u32 = 1 << 0;
    pub(crate) const K_RAW_PATH_MUTATION_ID_DIRT: u32 = 1 << 1;
    pub(crate) const K_PATH_COARSE_AREA_DIRT: u32 = 1 << 2;

    fn addRenderPathSelf(&mut self, matrix: &Mat2D) {
        self.assertRawPathMutationsUnlocked();
        let source = self.m_rawPath.clone();
        let verb_start = self.m_rawPath.verbs().len();
        let point_start = self.m_rawPath.points().len();
        self.m_rawPath.add_path(&source, *matrix);
        if *matrix != Mat2D::IDENTITY {
            self.m_rawPath
                .prune_empty_segments_from_offsets(verb_start, point_start);
        }
        self.m_dirt.set(u32::MAX);
    }
}

impl LiteRttiBase for RiveRenderPath {
    fn canRTTICastTo(&self, id: u32) -> bool {
        self.base.canRTTICastTo(id)
    }
    fn setRttiPredicate(&mut self, predicate: fn(u32) -> bool) {
        self.base.setRttiPredicate(predicate);
    }
}
impl LiteRttiTypeId for RiveRenderPath {
    const LITE_RTTI_TYPE_ID: u32 = CONST_ID("RiveRenderPath");
}
impl LiteRttiCastFrom<RenderPath> for RiveRenderPath {
    unsafe fn from_base(base: *mut RenderPath) -> *mut Self {
        base.cast()
    }
}
unsafe impl RefCntTarget for RiveRenderPath {
    fn r#ref(&self) {
        RefCntTarget::r#ref(&self.base);
    }
    unsafe fn unref(&self) {
        unsafe { RefCntTarget::unref(&self.base) };
    }
}
unsafe impl RenderPathContract for RiveRenderPath {
    fn rewind(&mut self) {
        self.rewind();
    }
    fn fillRule(&mut self, rule: FillRule) {
        self.m_fillRule = rule;
    }
    fn moveTo(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
    }
    fn lineTo(&mut self, x: f32, y: f32) {
        self.line_to(x, y);
    }
    fn cubicTo(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        self.cubic_to(ox, oy, ix, iy, x, y);
    }
    fn close(&mut self) {
        self.close();
    }
    unsafe fn addRenderPath(&mut self, path: *const RenderPath, matrix: &Mat2D) {
        self.assertRawPathMutationsUnlocked();
        let other = unsafe { &*(path.cast::<RiveRenderPath>()) };
        let verb_start = self.m_rawPath.verbs().len();
        let point_start = self.m_rawPath.points().len();
        self.m_rawPath.add_path(&other.m_rawPath, *matrix);
        if *matrix != Mat2D::IDENTITY {
            self.m_rawPath
                .prune_empty_segments_from_offsets(verb_start, point_start);
        }
        self.m_dirt.set(u32::MAX);
    }
    unsafe fn addRenderPathBackwards(&mut self, path: *const RenderPath, matrix: &Mat2D) {
        self.assertRawPathMutationsUnlocked();
        let other = unsafe { &*(path.cast::<RiveRenderPath>()) };
        let verb_start = self.m_rawPath.verbs().len();
        let point_start = self.m_rawPath.points().len();
        self.m_rawPath
            .add_path_backwards_with_transform(&other.m_rawPath, *matrix);
        if *matrix != Mat2D::IDENTITY {
            self.m_rawPath
                .prune_empty_segments_from_offsets(verb_start, point_start);
        }
        self.m_dirt.set(u32::MAX);
    }
    fn addRawPath(&mut self, path: RawPathRef<'_>) {
        self.assertRawPathMutationsUnlocked();
        if path.verbs().contains(&PathVerb::Quad) {
            let (verbs, points) = quads_as_cubics(path);
            self.m_rawPath
                .add_path_view(RawPathRef::new(&verbs, &points));
        } else {
            self.m_rawPath.add_path_view(path);
        }
        self.m_dirt.set(u32::MAX);
    }
}

/// Superset of upstream: `RiveRenderPath::addRawPath` keeps a quad, and every
/// reader of the stored path (draw.cpp's tessellation, computeCoarseArea,
/// makeSoftenedCopyForFeathering) treats one as RIVE_UNREACHABLE. A script's
/// `Path:quadTo` reaches here through `addUntrustedRawPath`, so one drawing
/// script would stop the renderer. Each quad is stored as the cubic it
/// already is, elevated as upstream `RawPath::addTo` does: the same curve.
fn quads_as_cubics(path: RawPathRef<'_>) -> (Vec<PathVerb>, Vec<Vec2D>) {
    let source = path.points();
    let mut verbs = Vec::with_capacity(path.verbs().len());
    let mut points = Vec::with_capacity(source.len() + path.verbs().len());
    let mut index = 0;
    for &verb in path.verbs() {
        match verb {
            PathVerb::Move | PathVerb::Line => {
                points.push(source[index]);
                index += 1;
                verbs.push(verb);
            }
            PathVerb::Quad => {
                // RawPath injects a move before a leading segment, so a quad
                // always follows a point.
                let start = points.last().copied().unwrap_or(source[index]);
                let control = source[index];
                let end = source[index + 1];
                points.push(Vec2D::lerp(start, control, 2.0 / 3.0));
                points.push(Vec2D::lerp(end, control, 2.0 / 3.0));
                points.push(end);
                index += 2;
                verbs.push(PathVerb::Cubic);
            }
            PathVerb::Cubic => {
                points.extend_from_slice(&source[index..index + 3]);
                index += 3;
                verbs.push(verb);
            }
            PathVerb::Close => verbs.push(verb),
        }
    }
    (verbs, points)
}
impl ApiRenderPath for RiveRenderPath {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn rewind(&mut self) {
        self.rewind();
    }
    fn fill_rule(&mut self, rule: FillRule) {
        self.m_fillRule = rule;
    }
    fn add_render_path(&mut self, path: &dyn ApiRenderPath, matrix: Mat2D) {
        if let Some(other) = path.as_any().downcast_ref::<Self>() {
            unsafe {
                self.addRenderPath(other.base.base.renderPath_const(), &matrix);
            }
        }
    }
    fn add_render_path_self(&mut self, matrix: Mat2D) {
        self.addRenderPathSelf(&matrix);
    }
    fn add_render_path_backwards(&mut self, path: &dyn ApiRenderPath, matrix: Mat2D) {
        if let Some(other) = path.as_any().downcast_ref::<Self>() {
            unsafe {
                self.addRenderPathBackwards(other.base.base.renderPath_const(), &matrix);
            }
        }
    }
    fn add_raw_path(&mut self, path: RawPathRef<'_>) {
        self.addRawPath(path);
    }
    fn move_to(&mut self, x: f32, y: f32) {
        self.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.line_to(x, y);
    }
    fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        self.cubic_to(ox, oy, ix, iy, x, y);
    }
    fn close(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod upstream_1db281b3_triangulation_cache_tests {
    use super::RiveRenderPath;
    use crate::mechanical_port::source::include::rive::renderer_hpp::RenderPathContract;
    use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::TrivialBlockAllocator;
    use nux_render_api::FillRule;
    use std::rc::Rc;

    fn triangle(path: &mut RiveRenderPath, x: f32) {
        path.move_to(x, 0.0);
        path.line_to(x + 100.0, 0.0);
        path.line_to(x, 100.0);
        path.close();
    }

    fn obtain(
        path: &RiveRenderPath,
        allocator: &mut TrivialBlockAllocator,
    ) -> Rc<crate::gr_triangulator::InnerFanTriangulator> {
        path.cachedTriangulator()
            .unwrap_or_else(|| path.createTriangulator(allocator))
    }

    #[test]
    fn triangulation_cache_reuses_an_unmutated_path() {
        let mut allocator = TrivialBlockAllocator::default();
        let mut path = RiveRenderPath::default();
        triangle(&mut path, 0.0);

        let first = obtain(&path, &mut allocator);
        assert!(first.max_vertex_count(FillRule::NonZero) > 0);
        assert!(path.cachedTriangulator().is_none());

        let second = obtain(&path, &mut allocator);
        assert!(!Rc::ptr_eq(&first, &second));
        let cached = path.cachedTriangulator().unwrap();
        assert!(Rc::ptr_eq(&second, &cached));
        assert!(Rc::ptr_eq(&cached, &path.cachedTriangulator().unwrap()));
    }

    #[test]
    fn triangulation_cache_does_not_retain_single_use_geometry() {
        let mut allocator = TrivialBlockAllocator::default();
        let mut path = RiveRenderPath::default();
        for x in [0.0, 200.0, 400.0, 600.0] {
            triangle(&mut path, x);
            let triangulator = obtain(&path, &mut allocator);
            assert!(triangulator.max_vertex_count(FillRule::NonZero) > 0);
            assert!(path.cachedTriangulator().is_none());
        }
    }

    #[test]
    fn triangulation_cache_repromotes_after_mutation() {
        let mut allocator = TrivialBlockAllocator::default();
        let mut path = RiveRenderPath::default();
        triangle(&mut path, 0.0);
        let first_id = path.getRawPathMutationID();
        obtain(&path, &mut allocator);
        let cached = obtain(&path, &mut allocator);
        assert!(Rc::ptr_eq(&cached, &path.cachedTriangulator().unwrap()));

        triangle(&mut path, 200.0);
        assert_ne!(path.getRawPathMutationID(), first_id);
        let first_after_mutation = obtain(&path, &mut allocator);
        assert!(path.cachedTriangulator().is_none());
        let repromoted = obtain(&path, &mut allocator);
        assert!(!Rc::ptr_eq(&first_after_mutation, &repromoted));
        assert!(Rc::ptr_eq(&repromoted, &path.cachedTriangulator().unwrap()));
    }

    #[test]
    fn triangulation_cache_invalidates_on_every_mutation_kind() {
        let mut allocator = TrivialBlockAllocator::default();
        let mut path = RiveRenderPath::default();
        triangle(&mut path, 0.0);
        obtain(&path, &mut allocator);
        obtain(&path, &mut allocator);
        let mut last_mutation_id = path.getRawPathMutationID();

        let repromote = |path: &RiveRenderPath,
                         allocator: &mut TrivialBlockAllocator,
                         last_mutation_id: &mut u64| {
            let mutation_id = path.getRawPathMutationID();
            assert_ne!(mutation_id, *last_mutation_id);
            *last_mutation_id = mutation_id;
            let first = obtain(path, allocator);
            assert!(path.cachedTriangulator().is_none());
            let second = obtain(path, allocator);
            assert!(!Rc::ptr_eq(&first, &second));
            assert!(Rc::ptr_eq(&second, &path.cachedTriangulator().unwrap()));
        };

        path.line_to(120.0, 120.0);
        repromote(&path, &mut allocator, &mut last_mutation_id);

        path.cubic_to(150.0, 50.0, 250.0, 150.0, 300.0, 300.0);
        repromote(&path, &mut allocator, &mut last_mutation_id);

        let mut extra = nux_render_api::RawPath::new();
        extra.move_to(400.0, 0.0);
        extra.line_to(500.0, 0.0);
        extra.line_to(400.0, 100.0);
        extra.close();
        path.addRawPath(extra.as_ref());
        repromote(&path, &mut allocator, &mut last_mutation_id);

        path.rewind();
        assert_ne!(path.getRawPathMutationID(), last_mutation_id);
        assert_eq!(
            obtain(&path, &mut allocator).max_vertex_count(FillRule::NonZero),
            0
        );
    }
}

#[cfg(test)]
mod mat2d_caller_tests {
    use super::{FillRule, Mat2D, RawPath, RiveRenderPath};

    // tests/unit_tests/renderer/pls_path_test.cpp at 113d1bce.
    #[test]
    fn calculate_pixel_bounds_matches_mapping_every_point() {
        // libc rand() is platform-dependent and process-global. Keep its
        // seeded sampling/range semantics with a local portable Rust PRNG;
        // this is not a byte-identical libc-generated corpus.
        struct Random(u32);
        impl Random {
            fn next(&mut self) -> u32 {
                self.0 = self.0.wrapping_mul(1_103_515_245).wrapping_add(12_345);
                self.0 & 0x7fff_ffff
            }
            fn range(&mut self, lo: f32, hi: f32) -> f32 {
                lo + (hi - lo) * (self.next() as f32 / 0x7fff_ffffu32 as f32)
            }
        }
        let mut random = Random(0);
        let matrices = [
            Mat2D::IDENTITY,
            Mat2D([1.0, 0.0, 0.0, 1.0, 10.25, -7.5]),
            Mat2D([3.7, 0.0, 0.0, 0.31, 100.1, 20.9]),
            Mat2D([-2.5, 0.0, 0.0, 1.75, 512.3, 3.3]),
            Mat2D([0.4, 0.0, 0.0, -6.1, -40.6, 900.7]),
            Mat2D([-1.0, 0.0, 0.0, -1.0, 0.5, 0.5]),
            Mat2D([0.8, 0.6, -0.6, 0.8, 30.0, 40.0]),
        ];
        for _ in 0..200 {
            let mut raw_path = RawPath::new();
            raw_path.move_to(random.range(-500.0, 500.0), random.range(-500.0, 500.0));
            for _ in 0..=random.next() % 8 {
                raw_path.cubic_to(
                    random.range(-500.0, 500.0),
                    random.range(-500.0, 500.0),
                    random.range(-500.0, 500.0),
                    random.range(-500.0, 500.0),
                    random.range(-500.0, 500.0),
                    random.range(-500.0, 500.0),
                );
            }
            let path = RiveRenderPath::new_with_raw_path(FillRule::NonZero, &mut raw_path);
            for matrix in matrices {
                let expected = matrix
                    .map_bounding_box(path.getRawPath().points())
                    .round_out();
                assert_eq!(
                    path.calculatePixelBounds(matrix, None, 0.0, false),
                    expected
                );
            }
        }
    }

    // tests/unit_tests/renderer/pls_path_test.cpp at 498419c4.
    #[test]
    fn add_untrusted_raw_path_prunes_empty_segments() {
        use nux_render_api::{PathVerb, RenderPath};
        let mut degenerate = RawPath::new();
        degenerate.move_to(304.0, 160.0);
        degenerate.line_to(304.0, 160.0);
        degenerate.line_to(304.0, 160.0);
        degenerate.line_to(304.0, 160.0);
        degenerate.close();

        let mut path = RiveRenderPath::default();
        path.add_untrusted_raw_path(&degenerate);
        assert_eq!(path.m_rawPath.verbs(), &[PathVerb::Move, PathVerb::Close]);
        assert_eq!(path.m_rawPath.points().len(), 1);

        let mut trusted = RiveRenderPath::default();
        trusted.add_raw_path(degenerate.as_ref());
        assert_eq!(trusted.m_rawPath.verbs().len(), 5);
    }

    // tests/unit_tests/renderer/pls_path_test.cpp at e949498e.
    #[test]
    fn add_raw_path_invalidates_derived_state() {
        use nux_render_api::{Aabb, PathDirection, RenderPath};
        let mut path = RiveRenderPath::default();
        let mut first = RawPath::new();
        first.add_rect_with_direction(Aabb::new(0., 0., 10., 10.), PathDirection::Clockwise);
        path.add_raw_path(first.as_ref());
        assert_eq!(path.getBounds().max().x, 10.);
        assert_eq!(path.getCoarseArea(), 100.);
        let first_mutation = path.getRawPathMutationID();
        let mut second = RawPath::new();
        second.add_rect_with_direction(Aabb::new(20., 20., 40., 40.), PathDirection::Clockwise);
        path.add_raw_path(second.as_ref());
        assert_eq!(path.getBounds().max().x, 40.);
        assert_eq!(path.getCoarseArea(), 100. + 400.);
        assert_ne!(path.getRawPathMutationID(), first_mutation);
    }

    #[test]
    fn raw_path_constructor_swaps_geometry_without_contour_bookkeeping() {
        let mut raw_path = RawPath::new();
        raw_path.move_to(1.0, 1.0);
        raw_path.move_to(2.0, 2.0); // source bookkeeping is open at point 1

        let mut path = RiveRenderPath::new_with_raw_path(FillRule::NonZero, &mut raw_path);
        path.line_to(3.0, 3.0);

        assert!(raw_path.verbs().is_empty());
        assert!(raw_path.points().is_empty());
        assert_eq!(
            path.m_rawPath.verbs(),
            &[
                nux_render_api::PathVerb::Move,
                nux_render_api::PathVerb::Move,
                nux_render_api::PathVerb::Move,
                nux_render_api::PathVerb::Line,
            ]
        );
        assert_eq!(
            path.m_rawPath.points()[2],
            nux_render_api::Vec2D::new(1.0, 1.0)
        );
    }

    #[test]
    fn render_path_backwards_keeps_the_source_non_null_identity_mapping() {
        let mut source = RiveRenderPath::default();
        source.move_to(-0.0, -0.0);
        source.line_to(1.0, -0.0);

        let mut forward = RiveRenderPath::default();
        forward.addRenderPathSource(&source, Mat2D::IDENTITY);
        assert_eq!(
            forward.m_rawPath.points()[0].x.to_bits(),
            (-0.0_f32).to_bits()
        );

        let mut backwards = RiveRenderPath::default();
        backwards.addRenderPathBackwardsSource(&source, Mat2D::IDENTITY);
        assert_eq!(
            backwards.m_rawPath.points()[0].y.to_bits(),
            0.0_f32.to_bits()
        );
        assert_eq!(
            backwards.m_rawPath.points()[1].x.to_bits(),
            0.0_f32.to_bits()
        );
        assert_eq!(
            backwards.m_rawPath.points()[1].y.to_bits(),
            0.0_f32.to_bits()
        );
    }

    #[test]
    fn clockwise_dominance_uses_pinned_contracted_view_determinant() {
        let mut raw_path = RawPath::new();
        raw_path.move_to(0.0, 0.0);
        raw_path.line_to(1.0, 0.0);
        raw_path.line_to(1.0, 1.0);
        raw_path.close();
        let path = RiveRenderPath::new_with_raw_path(FillRule::Clockwise, &mut raw_path);
        assert!(path.getCoarseArea() > 0.0);

        let view = Mat2D([
            f32::from_bits(0x26cd_29b3),
            f32::from_bits(0x2533_fdc2),
            f32::from_bits(0xd01a_d4bb),
            f32::from_bits(0xce87_d5a9),
            0.0,
            0.0,
        ]);
        assert_eq!(crate::draw::mat2d_determinant(view).to_bits(), 0xa7ee_c560);
        assert!(!path.isClockwiseDominant(view));
    }
}

/// Product-facing owner for the source `rcp<RenderPath>` returned by Factory.
///
/// The handle is intentionally not `Clone`: the product `RenderPath` API is
/// mutable, so one Rust wrapper retains the one safe mutable-borrow authority.
/// The allocation itself remains the exact intrusive `RiveRenderPath` source
/// owner and is never copied into or replaced by a Rust `Box`.
pub struct RiveRenderPathHandle {
    source: rcp<RiveRenderPath>,
}

impl RiveRenderPathHandle {
    /// # Safety
    /// `source` must be a fresh RiveRenderFactory result whose complete owner
    /// is RiveRenderPath, with no second safe product-wrapper authority.
    pub(crate) unsafe fn from_source(source: rcp<RenderPath>) -> Option<Self> {
        if source.get().is_null() {
            return None;
        }
        // SAFETY: RiveRenderFactory is the only constructor feeding this
        // adapter and always returns an offset-zero RiveRenderPath allocation.
        let source = unsafe { static_rcp_cast(source) };
        Some(Self { source })
    }

    pub fn source(&self) -> &RiveRenderPath {
        // SAFETY: from_source rejects null and this handle owns the retain for
        // the complete allocation throughout the returned borrow.
        unsafe { &*self.source.get() }
    }

    pub fn source_mut(&mut self) -> &mut RiveRenderPath {
        // SAFETY: the handle is non-Clone and does not expose its owning rcp;
        // &mut self therefore carries the wrapper's sole safe mutation right.
        unsafe { &mut *self.source.get() }
    }

    pub fn source_base(&self) -> &RenderPath {
        &self.source().base
    }

    pub fn source_base_mut(&mut self) -> &mut RenderPath {
        &mut self.source_mut().base
    }

    pub fn into_source(self) -> rcp<RenderPath> {
        let mut source = self.source;
        // SAFETY: the offset-zero derived-to-base conversion moves the one
        // logical retain out of the product handle without an extra ref().
        unsafe { rcp::converting_move_ctor(&mut source) }
    }
}

impl ApiRenderPath for RiveRenderPathHandle {
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn rewind(&mut self) {
        self.source_mut().rewind();
    }
    fn fill_rule(&mut self, rule: FillRule) {
        self.source_mut().m_fillRule = rule;
    }
    fn add_render_path(&mut self, path: &dyn ApiRenderPath, matrix: Mat2D) {
        let Some(other) = path.as_any().downcast_ref::<Self>() else {
            return;
        };
        let other = other.source_base().base.renderPath_const();
        unsafe {
            self.source_mut().addRenderPath(other, &matrix);
        }
    }
    fn add_render_path_self(&mut self, matrix: Mat2D) {
        self.source_mut().addRenderPathSelf(&matrix);
    }
    fn add_render_path_backwards(&mut self, path: &dyn ApiRenderPath, matrix: Mat2D) {
        let Some(other) = path.as_any().downcast_ref::<Self>() else {
            return;
        };
        let other = other.source_base().base.renderPath_const();
        unsafe {
            self.source_mut().addRenderPathBackwards(other, &matrix);
        }
    }
    fn add_raw_path(&mut self, path: RawPathRef<'_>) {
        self.source_mut().addRawPath(path);
    }
    fn move_to(&mut self, x: f32, y: f32) {
        self.source_mut().move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.source_mut().line_to(x, y);
    }
    fn cubic_to(&mut self, ox: f32, oy: f32, ix: f32, iy: f32, x: f32, y: f32) {
        self.source_mut().cubic_to(ox, oy, ix, iy, x, y);
    }
    fn close(&mut self) {
        self.source_mut().close();
    }
}
