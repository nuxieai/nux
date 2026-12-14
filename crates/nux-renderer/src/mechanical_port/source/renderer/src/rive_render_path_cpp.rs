/*
 * Live mechanical owner updated through 113d1bcedcc387c92ee000f64a5d7d947b4229dc.
 * The retained declaration/order comments began at
 * 0d8bb5a342f84a53119a6817c46ad1739cb7b696 and have selected delta updates;
 * they are historical reference, not an exact snapshot of the current source.
 */

// /*
//  * Copyright 2022 Rive
//  */
//
// #include "rive_render_path.hpp"
//
// #include "gr_inner_fan_triangulator.hpp"
// #include "rive/math/bezier_utils.hpp"
// #include "rive/math/simd.hpp"
// #include "rive/renderer/gpu.hpp"
// #include "rive/renderer/rive_renderer.hpp"
// #include "rive/profiler/profiler_macros.h"
// #include "shaders/constants.glsl"
//
// namespace rive
// {
// RiveRenderPath::RiveRenderPath(FillRule fillRule, RawPath& rawPath)
// {
//     m_fillRule = fillRule;
//     m_rawPath.swap(rawPath);
//     m_rawPath.pruneEmptySegments();
// }
//
// void RiveRenderPath::rewind()
// {
//     assert(m_rawPathMutationLockCount == 0);
//     m_rawPath.rewind();
//     m_dirt = kAllDirt;
// }
//
// void RiveRenderPath::moveTo(float x, float y)
// {
//     assert(m_rawPathMutationLockCount == 0);
//     m_rawPath.moveTo(x, y);
//     m_dirt = kAllDirt;
// }
//
// void RiveRenderPath::lineTo(float x, float y)
// {
//     assert(m_rawPathMutationLockCount == 0);
//
//     // Make sure to start a new contour, even if this line is empty.
//     m_rawPath.injectImplicitMoveIfNeeded();
//
//     Vec2D p1 = {x, y};
//     if (m_rawPath.points().back() != p1)
//     {
//         m_rawPath.line(p1);
//     }
//
//     m_dirt = kAllDirt;
// }
//
// void RiveRenderPath::cubicTo(float ox,
//                              float oy,
//                              float ix,
//                              float iy,
//                              float x,
//                              float y)
// {
//     assert(m_rawPathMutationLockCount == 0);
//
//     // Make sure to start a new contour, even if this cubic is empty.
//     m_rawPath.injectImplicitMoveIfNeeded();
//
//     Vec2D p1 = {ox, oy};
//     Vec2D p2 = {ix, iy};
//     Vec2D p3 = {x, y};
//     if (m_rawPath.points().back() != p1 || p1 != p2 || p2 != p3)
//     {
//         m_rawPath.cubic(p1, p2, p3);
//     }
//
//     m_dirt = kAllDirt;
// }
//
// void RiveRenderPath::close()
// {
//     assert(m_rawPathMutationLockCount == 0);
//     m_rawPath.close();
//     m_dirt = kAllDirt;
// }
//
// void RiveRenderPath::addRenderPath(const RenderPath* path, const Mat2D& matrix)
// {
//     assert(m_rawPathMutationLockCount == 0);
//     auto riveRenderPath = static_cast<const RiveRenderPath*>(path);
//
//     bool isIdentity = matrix == Mat2D();
//     RawPath::Iter transformedPathIter =
//         m_rawPath.addPath(riveRenderPath->m_rawPath,
//                           isIdentity ? nullptr : &matrix);
//     if (!isIdentity)
//     {
//         // Prune any segments that became empty after the transform.
//         m_rawPath.pruneEmptySegments(transformedPathIter);
//     }
//     m_dirt = kAllDirt;
// }
//
// void RiveRenderPath::addRenderPathBackwards(const RenderPath* path,
//                                             const Mat2D& transform)
// {
//     assert(m_rawPathMutationLockCount == 0);
//     auto riveRenderPath = static_cast<const RiveRenderPath*>(path);
//     RawPath::Iter transformedPathIter =
//         m_rawPath.addPathBackwards(riveRenderPath->m_rawPath, &transform);
//     if (transform != Mat2D())
//     {
//         // Prune any segments that became empty after the transform.
//         m_rawPath.pruneEmptySegments(transformedPathIter);
//     }
//     m_dirt = kAllDirt;
// }
//
// void RiveRenderPath::addRawPath(const RawPath& path)
// {
//     assert(m_rawPathMutationLockCount == 0);
//     m_rawPath.addPath(path, nullptr);
//     m_dirt = kAllDirt;
// }
//
// const AABB& RiveRenderPath::getBounds() const
// {
//     if (m_dirt & kPathBoundsDirt)
//     {
//         m_bounds = m_rawPath.bounds();
//         m_dirt &= ~kPathBoundsDirt;
//     }
//     return m_bounds;
// }
//
// float RiveRenderPath::getCoarseArea() const
// {
//     if (m_dirt & kPathCoarseAreaDirt)
//     {
//         m_coarseArea = m_rawPath.computeCoarseArea();
//         m_dirt &= ~kPathCoarseAreaDirt;
//     }
//     return m_coarseArea;
// }
//
// bool RiveRenderPath::isClockwiseDominant(const Mat2D& viewMatrix) const
// {
//     float matrixDeterminant =
//         viewMatrix[0] * viewMatrix[3] - viewMatrix[2] * viewMatrix[1];
//     return getCoarseArea() * matrixDeterminant >= 0;
// }
//
// uint64_t RiveRenderPath::getRawPathMutationID() const
// {
//     static std::atomic<uint64_t> uniqueIDCounter = 0;
//     if (m_dirt & kRawPathMutationIDDirt)
//     {
//         m_rawPathMutationID = ++uniqueIDCounter;
//         m_dirt &= ~kRawPathMutationIDDirt;
//     }
//     return m_rawPathMutationID;
// }
//
// // Initial block size for a path's cached-triangulation allocator. Kept small
// // since it holds a single path's inner-fan mesh; it grows fibonacci-style if
// // the triangulation needs more.
// constexpr static size_t TriangulatorInitialBlockSize = 512;
//
// GrInnerFanTriangulator* RiveRenderPath::cachedTriangulator() const
// {
//     if (m_cachedTriangulatorMutationID == getRawPathMutationID())
//     {
//         return m_cachedTriangulator;
//     }
//     if (m_cachedTriangulator != nullptr)
//     {
//         // Mutation IDs only ever increase, so this triangulation can never
//         // become current again. Free the memory now.
//         m_cachedTriangulator = nullptr;
//
//         // Make sure no queued draw is holding this mesh before we reset the
//         // allocator. Otherwise, the draw would be left with dangling pointers.
//         // (It shouldn't happen -- the mutation that made this stale would have
//         // had to happen under that same lock.)
//         assert(m_rawPathMutationLockCount == 0);
//         assert(m_triangulatorAllocator != nullptr);
//         m_triangulatorAllocator->reset();
//     }
//     return nullptr;
// }
//
// GrInnerFanTriangulator* RiveRenderPath::createTriangulator(
//     TrivialBlockAllocator& perFrameAllocator) const
// {
//     // Call cachedTriangulator() first and only come here on a miss. It frees
//     // whatever it found stale, which is what leaves the allocator empty for us
//     // here. We only reset the allocator in cachedTriangulator() because it can
//     // guarantee m_rawPathMutationLockCount == 0.
//     assert(m_cachedTriangulator == nullptr);
//     assert(m_triangulatorAllocator == nullptr ||
//            m_triangulatorAllocator->empty());
//
//     const uint64_t mutationID = getRawPathMutationID();
//     if (m_triangulatorFirstSightingMutationID != mutationID)
//     {
//         // First sighting of this geometry. It may never be drawn again -- an
//         // animating path gets a fresh mutation ID every frame -- so build a
//         // throwaway rather than committing storage that outlives the frame.
//         m_triangulatorFirstSightingMutationID = mutationID;
//         return perFrameAllocator.make<GrInnerFanTriangulator>(
//             m_rawPath,
//             getBounds(),
//             &perFrameAllocator);
//     }
//     else
//     {
//         // Second sighting: the same geometry has now been requested twice, so
//         // it's worth triangulating into persistent storage that outlives the
//         // frame.
//         if (m_triangulatorAllocator == nullptr)
//         {
//             m_triangulatorAllocator = std::make_unique<TrivialBlockAllocator>(
//                 TriangulatorInitialBlockSize);
//         }
//         assert(m_triangulatorAllocator->empty());
//
//         m_cachedTriangulator =
//             m_triangulatorAllocator->make<GrInnerFanTriangulator>(
//                 m_rawPath,
//                 getBounds(),
//                 m_triangulatorAllocator.get());
//         m_cachedTriangulatorMutationID = mutationID;
//         return m_cachedTriangulator;
//     }
// }
//
// // Chops the cubic definfed by p[4] at 'numChops' locations, each defined by
// // the next position where the tangent rotates by 'rotationMatrix'. Adds each
// // segment to 'path'.
// static void chop_cubic_at_uniform_rotation(RawPath* path,
//                                            const Vec2D p[4],
//                                            const Vec2D tangents[2],
//                                            int numChops,
//                                            const Mat2D& rotationMatrix)
// {
//     RIVE_PROF_SCOPE_L(3)
//     math::CubicCoeffs coeffs(p);
//     float2 tangent = simd::load2f(&tangents[0]);
//     float4 rotation = simd::load4f(rotationMatrix.values());
//     const Vec2D* remainingCubic = p;
//     float remainingT = 0;
//     Vec2D chops[10];
//     for (int i = 0; i < numChops; i += 4)
//     {
//         // Load up to 4 quadratic equations to solve.
//         int numChopsRemaining = std::min(numChops - i, 4);
//         float4 tangentsX, tangentsY;
//         for (int j = 0; j < numChopsRemaining; ++j)
//         {
//             float4 m = rotation * tangent.xxyy;
//             tangent = m.xy + m.zw;
//             tangentsX[j & 3] = tangent.x;
//             tangentsY[j & 3] = tangent.y;
//         }
//
//         // Solve for the T values where the tangent of the curve is equal to
//         // each tangent.
//         float4 a = coeffs.A.x * tangentsY - coeffs.A.y * tangentsX;
//         float4 b_over_2 = coeffs.B.x * tangentsY - coeffs.B.y * tangentsX;
//         float4 c = coeffs.C.x * tangentsY - coeffs.C.y * tangentsX;
//         float4 discr_over_4 = b_over_2 * b_over_2 - a * c;
//         float4 q = simd::sqrt(discr_over_4);
//         q = -b_over_2 - simd::copysign(q, b_over_2);
//         // Since C == tan0:
//         //  * c/q == 0 when tangent == tan0
//         //  * c/q is the root where tangent == tan0
//         //  * c/q is the root we need at each subsequent step
//         float4 roots = c / q;
//
//         // Filter out any roots that fell out of order due to fp32 precision
//         // issues, or are too close together for fp32 precision.
//         float t[4];
//         int numT = 0;
//         float maxT = remainingT;
//         for (int j = 0; j < numChopsRemaining; ++j)
//         {
//             constexpr float MIN_SPACING = 1e-4f;
//             if (roots[j] > maxT + MIN_SPACING && roots[j] < 1 - MIN_SPACING)
//             {
//                 t[numT++] = maxT = roots[j];
//             }
//         }
//
//         // Chop the curve at the t values we just found. Add all but the final
//         // chop to the path. Update remainingCubic[4] & remainingT to the final
//         // chop.
//         for (int j = 0; j < numT; j += 2)
//         {
//             // Localize the t values from p[4] to remainingCubic[4].
//             float2 localT = simd::clamp((simd::load2f(t + j) - remainingT) /
//                                             (1 - remainingT),
//                                         float2(0),
//                                         float2(1));
//             if (j + 1 < numT)
//             {
//                 // Two chops.
//                 math::chop_cubic_at(remainingCubic,
//                                     chops,
//                                     localT[0],
//                                     localT[1]);
//                 path->cubic(chops[1], chops[2], chops[3]);
//                 path->cubic(chops[4], chops[5], chops[6]);
//                 remainingCubic = chops + 6;
//                 remainingT = t[j + 1];
//             }
//             else
//             {
//                 // Only one chop is left.
//                 math::chop_cubic_at(remainingCubic, chops, localT[0]);
//                 path->cubic(chops[1], chops[2], chops[3]);
//                 remainingCubic = chops + 3;
//                 remainingT = t[j];
//             }
//         }
//     }
//
//     // Finally, add whatever is left over after chopping.
//     path->cubic(remainingCubic[1], remainingCubic[2], remainingCubic[3]);
// }
//
// rcp<RiveRenderPath> RiveRenderPath::makeSoftenedCopyForFeathering(
//     float feather,
//     float matrixMaxScale)
// {
//     RIVE_PROF_SCOPE_L(2)
//     // Since curvature is what breaks 1-dimensional feathering along the normal
//     // vector, chop into segments that rotate no more than a certain threshold.
//     constexpr static int POLAR_JOIN_PRECISION = 2;
//     float r_ = feather * (GAUSSIAN_INTEGRAL_TEXTURE_STDDEVS / 2) *
//                matrixMaxScale * .25f;
//     float polarSegmentsPerRadian =
//         math::calc_polar_segments_per_radian<POLAR_JOIN_PRECISION>(r_);
//     float rotationBetweenJoins = 1 / polarSegmentsPerRadian;
//     if (rotationBetweenJoins < gpu::FEATHER_POLAR_SEGMENT_MIN_ANGLE)
//     {
//         // Once we cross the FEATHER_POLAR_SEGMENT_MIN_ANGLE threshold, we start
//         // needing fewer polar joins again. Mirror at this point and begin
//         // adding back space between the joins.
//         // TODO: This formula is founded entirely in what feels good visually.
//         // It has almost no mathematical method. We can probably improve it.
//         rotationBetweenJoins =
//             gpu::FEATHER_POLAR_SEGMENT_MIN_ANGLE +
//             math::pow3(
//                 (gpu::FEATHER_POLAR_SEGMENT_MIN_ANGLE - rotationBetweenJoins) *
//                 5.f);
//     }
//     // Our math that flattens feathered curves relies on curves not rotating
//     // more than 90 degrees.
//     rotationBetweenJoins = std::min(rotationBetweenJoins, math::PI / 2);
//     Mat2D rotationMatrix = Mat2D::fromRotation(rotationBetweenJoins);
//     Mat2D reverseRotationMatrix = Mat2D::fromRotation(-rotationBetweenJoins);
//
//     RawPath featheredPath;
//     // Reserve a generous amount of space upfront so we hopefully don't have to
//     // reallocate -- enough for each verb to be chopped 4 times.
//     featheredPath.reserve(m_rawPath.verbs().size() * 4,
//                           m_rawPath.points().size() * 4);
//     for (auto [verb, pts] : m_rawPath)
//     {
//         switch (verb)
//         {
//             case PathVerb::move:
//                 featheredPath.move(pts[0]);
//                 break;
//             case PathVerb::line:
//                 featheredPath.line(pts[1]);
//                 break;
//             case PathVerb::cubic:
//             {
//                 // Start by chopping all cubics so they are convex and rotate no
//                 // more than 180 degrees. chop_cubic_at_uniform_rotation()
//                 // requires them to not have inflections or rotate more than 180
//                 // degrees.
//                 float T[4];
//                 Vec2D chops[(std::size(T) + 1) * 3 + 1]; // 4 chops will produce
//                                                          // 16 cubic vertices.
//                 bool areCusps;
//                 int n = math::find_cubic_convex_180_chops(pts, T, &areCusps);
//                 assert(n <= 2);
//                 if (areCusps)
//                 {
//                     // Cross through cusps with short lines to avoid unstable
//                     // math. Large cusp padding empirically gets better results.
//                     constexpr static float CUSP_PADDING = 1e-2f;
//                     for (int i = n - 1; i >= 0; --i)
//                     {
//                         // If the cusps are extremely close together, don't
//                         // allow the straddle points to cross.
//                         float minT = i == 0 ? 0.f : (T[i - 1] + T[i]) * .5f;
//                         float maxT = i + 1 == n ? 1.f : (T[i + 1] + T[i]) * .5f;
//                         T[i * 2 + 1] = fminf(T[i] + CUSP_PADDING, maxT);
//                         T[i * 2 + 0] = fmaxf(T[i] - CUSP_PADDING, minT);
//                     }
//                     n *= 2;
//                 }
//                 math::chop_cubic_at(pts, chops, T, n);
//                 Vec2D* p = chops;
//                 for (int i = 0; i <= n; ++i, p += 3)
//                 {
//                     if (areCusps && (i & 1) == 1)
//                     {
//                         // This cubic contains an actual cusp. Cross through it
//                         // with a line.
//                         featheredPath.line(p[3]);
//                         continue;
//                     }
//                     Vec2D tangents[2];
//                     math::find_cubic_tangents(p, tangents);
//                     float rotation =
//                         math::measure_angle_between_vectors(tangents[0],
//                                                             tangents[1]);
//                     int numChops =
//                         static_cast<int>(rotation / rotationBetweenJoins);
//                     // Determine which the direction the curve turns.
//                     // NOTE: Since the curve does not inflect, we can just
//                     // check F'(.5) x F''(.5).
//                     // NOTE: F'(.5) x F''(.5) has the same sign as
//                     // (p2 - p0) x (p3 - p1).
//                     float turn = Vec2D::cross(p[2] - p[0], p[3] - p[1]);
//                     if (turn == 0)
//                     {
//                         // This is the case for joins and cusps where points
//                         // are co-located.
//                         turn = Vec2D::cross(tangents[0], tangents[1]);
//                     }
//                     chop_cubic_at_uniform_rotation(
//                         &featheredPath,
//                         p,
//                         tangents,
//                         numChops,
//                         turn >= 0 ? rotationMatrix : reverseRotationMatrix);
//                 }
//                 break;
//             }
//             case PathVerb::close:
//                 featheredPath.close();
//                 break;
//             case PathVerb::quad:
//                 RIVE_UNREACHABLE();
//         }
//     }
//     return make_rcp<RiveRenderPath>(m_fillRule, featheredPath);
// }
//
// float RiveRenderPath::calculateBoundsOutset(
//     const std::optional<StrokeParams>& stroke,
//     float feather)
// {
//     float outset = 0.0f;
//     if (stroke.has_value())
//     {
//         outset = stroke->thickness * .5f;
//         if (stroke->join == StrokeJoin::miter)
//         {
//             // Miter joins may be longer than the stroke radius.
//             outset *= RIVE_MITER_LIMIT;
//         }
//         else if (stroke->cap == StrokeCap::square)
//         {
//             // The diagonal of a square cap is longer than the stroke
//             // radius.
//             outset *= math::SQRT2;
//         }
//     }
//     if (feather != 0.0f)
//     {
//         outset += gpu::featherRadiusFromFeather(feather);
//     }
//     return outset;
// }
//
// IAABB RiveRenderPath::calculatePixelBounds(
//     const Mat2D& matrix,
//     const std::optional<StrokeParams>& stroke,
//     float feather) const
// {
//     // If the matrix contains only translate and scale, we can simply map the
//     // cached untransformed AABB. Otherwise, map all points to get tight bounds.
//     AABB mappedBounds = matrix.xy() == 0.0f && matrix.yx() == 0.0f
//                             ? matrix.mapBoundingBox(getBounds())
//                             : matrix.mapBoundingBox(getRawPath().points());
//
//     assert(mappedBounds.width() >= 0);
//     assert(mappedBounds.height() >= 0);
//     if (stroke.has_value() || feather != 0.0f)
//     {
//         // Outset the path's bounding box to account for stroking &
//         // feathering.
//         float outset = calculateBoundsOutset(stroke, feather);
//         AABB strokePixelOutset = matrix.mapBoundingBox({0, 0, outset, outset});
//         // Add an extra pixel to the stroke outset radius to account for:
//         //   * Butt caps and bevel joins bleed out 1/2 AA width.
//         //   * With Manhattan sytle AA, an AA width can be as large as
//         //   sqrt(2).
//         //   * The diagonal of that sqrt(2)/2 bleed is 1px in length.
//         mappedBounds = mappedBounds.outset(strokePixelOutset.width() + 1,
//                                            strokePixelOutset.height() + 1);
//     }
//
//     return mappedBounds.roundOut();
// }
//
// } // namespace rive
#![allow(dead_code)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
use super::rive_render_path_hpp::RiveRenderPath;
use crate::gr_triangulator::InnerFanTriangulator;
use crate::mechanical_port::source::include::rive::refcnt_hpp::rcp;
use crate::mechanical_port::source::include::rive::rive_types_hpp::RIVE_UNREACHABLE;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::TrivialBlockAllocator;
use nux_render_api::{FillRule, Mat2D, PathVerb, RawPath, RenderPath, Vec2D};
use std::rc::Rc;

pub(crate) fn cached_triangulator(path: &RiveRenderPath) -> Option<Rc<InnerFanTriangulator>> {
    if path.m_cachedTriangulatorMutationID.get() == path.getRawPathMutationID() {
        return path.m_cachedTriangulator.borrow().clone();
    }
    if path.m_cachedTriangulator.borrow().is_some() {
        // Mutation IDs only increase, so this triangulation can never become
        // current again.
        path.m_cachedTriangulator.borrow_mut().take();
        #[cfg(debug_assertions)]
        assert_eq!(path.m_rawPathMutationLockCount.get(), 0);
    }
    None
}

pub(crate) fn create_triangulator(
    path: &RiveRenderPath,
    _per_frame_allocator: &mut TrivialBlockAllocator,
) -> Rc<InnerFanTriangulator> {
    // cachedTriangulator() is called first and clears any stale persistent
    // triangulation before this point.
    assert!(path.m_cachedTriangulator.borrow().is_none());
    let mutation_id = path.getRawPathMutationID();
    let triangulator = Rc::new(InnerFanTriangulator::new(
        path.getRawPath(),
        path.getBounds(),
    ));
    if path.m_triangulatorFirstSightingMutationID.get() != mutation_id {
        // First sighting is frame-owned in source and is not retained here.
        path.m_triangulatorFirstSightingMutationID.set(mutation_id);
    } else {
        // The second sighting earns persistent path-owned storage.
        *path.m_cachedTriangulator.borrow_mut() = Some(triangulator.clone());
        path.m_cachedTriangulatorMutationID.set(mutation_id);
    }
    triangulator
}

fn rotate(v: Vec2D, angle: f32) -> Vec2D {
    let (sin, cos) = angle.sin_cos();
    Vec2D::new(cos.mul_add(v.x, -sin * v.y), sin.mul_add(v.x, cos * v.y))
}

fn cross(a: Vec2D, b: Vec2D) -> f32 {
    a.x.mul_add(b.y, -(a.y * b.x))
}
fn lerp(a: Vec2D, b: Vec2D, t: f32) -> Vec2D {
    Vec2D::new((b.x - a.x).mul_add(t, a.x), (b.y - a.y).mul_add(t, a.y))
}

fn cubic_tangent_roots(p: [Vec2D; 4], target: Vec2D) -> Vec<f32> {
    let a = Vec2D::new(
        3.0 * (p[3].x - 3.0 * p[2].x + 3.0 * p[1].x - p[0].x),
        3.0 * (p[3].y - 3.0 * p[2].y + 3.0 * p[1].y - p[0].y),
    );
    let b = Vec2D::new(
        6.0 * (p[2].x - 2.0 * p[1].x + p[0].x),
        6.0 * (p[2].y - 2.0 * p[1].y + p[0].y),
    );
    let c = Vec2D::new(3.0 * (p[1].x - p[0].x), 3.0 * (p[1].y - p[0].y));
    let aa = cross(a, target);
    let bb = cross(b, target);
    let cc = cross(c, target);
    let mut roots = Vec::new();
    if aa.abs() < 1e-7 {
        if bb != 0.0 {
            roots.push(-cc / bb);
        }
    } else {
        let discriminant = bb.mul_add(bb, -4.0 * aa * cc);
        if discriminant >= 0.0 {
            let root = discriminant.sqrt();
            roots.extend([(-bb - root) / (2.0 * aa), (-bb + root) / (2.0 * aa)]);
        }
    }
    roots.sort_by(f32::total_cmp);
    roots.dedup_by(|a, b| (*a - *b).abs() < 1e-4);
    roots
}

fn chop_uniform_rotation(
    path: &mut RawPath,
    p: [Vec2D; 4],
    tangents: [Vec2D; 2],
    count: i32,
    rotation: f32,
) {
    if count <= 0 {
        path.cubic(p[1], p[2], p[3]);
        return;
    }
    let mut roots = Vec::new();
    let mut target = tangents[0];
    let mut minimum = 1e-4;
    for _ in 0..count {
        target = rotate(target, rotation);
        if let Some(root) = cubic_tangent_roots(p, target)
            .into_iter()
            .find(|root| *root > minimum && *root < 1.0 - 1e-4)
        {
            roots.push(root);
            minimum = root;
        }
    }
    for curve in crate::draw::chop_cubic_at_values(p, &roots) {
        path.cubic(curve[1], curve[2], curve[3]);
    }
}

fn assert_no_quadratic_segments(path: &RawPath) {
    if path.verbs().contains(&PathVerb::Quad) {
        RIVE_UNREACHABLE();
    }
}

pub(crate) fn coarse_area(path: &RawPath) -> f32 {
    // RawPath::computeCoarseArea() has the same intentional source
    // precondition as makeSoftenedCopyForFeathering(): quads are not valid
    // renderer geometry and hit RIVE_UNREACHABLE rather than being converted.
    assert_no_quadratic_segments(path);
    crate::draw::path_coarse_area(path)
}

pub(crate) fn softened_copy(
    source: &RiveRenderPath,
    feather: f32,
    matrix_max_scale: f32,
) -> RiveRenderPath {
    assert_no_quadratic_segments(&source.m_rawPath);
    // `draw::softened_path_for_feathering` is the literal source translation
    // of this same C++ routine, including its stable q-form quadratic root,
    // root-order filtering, and cusp straddling. Its radius argument is the
    // source `find_feather_radius(feather)` value.
    let mut result = crate::draw::softened_path_for_feathering(
        &source.m_rawPath,
        feather * 1.5,
        matrix_max_scale,
    );
    RiveRenderPath::new_with_raw_path(source.m_fillRule, &mut result)
}
impl RiveRenderPath {
    pub fn calculateBoundsOutset(
        stroke: Option<&crate::mechanical_port::source::renderer::include::rive::renderer::rive_renderer_hpp::StrokeParams>,
        feather: f32,
    ) -> f32 {
        const _: () = {
            assert!(
                nux_render_api::paint_outset::K_MITER_LIMIT
                    == super::shaders::constants_glsl::RIVE_MITER_LIMIT
            );
            assert!(
                nux_render_api::paint_outset::K_GAUSSIAN_INTEGRAL_STD_DEVS
                    == super::shaders::constants_glsl::GAUSSIAN_INTEGRAL_TEXTURE_STDDEVS
            );
        };
        nux_render_api::paint_outset::paint_bounds_outset(stroke, feather)
    }

    pub fn calculatePixelBounds(
        &self,
        matrix: Mat2D,
        stroke: Option<&crate::mechanical_port::source::renderer::include::rive::renderer::rive_renderer_hpp::StrokeParams>,
        feather: f32,
        inkbleed: bool,
    ) -> nux_render_api::IntegerAabb {
        calculate_pixel_bounds(self, matrix, stroke, feather, inkbleed)
    }

    pub fn implementation_source_identity() -> &'static str {
        "renderer/src/rive_render_path.cpp@113d1bcedcc387c92ee000f64a5d7d947b4229dc"
    }
    pub fn constructor(fill_rule: FillRule, raw_path: &mut RawPath) -> Self {
        Self::new_with_raw_path(fill_rule, raw_path)
    }
    pub fn update_bounds_and_area(&mut self) {
        self.m_bounds.set(
            self.m_rawPath
                .bounds()
                .unwrap_or(nux_render_api::Aabb::new(0.0, 0.0, 0.0, 0.0)),
        );
        self.m_coarseArea.set(coarse_area(&self.m_rawPath));
        self.m_rawPathMutationID.set(self.getRawPathMutationID());
        self.m_dirt.set(0);
    }
    pub fn addRenderPathSource(&mut self, path: &RiveRenderPath, matrix: Mat2D) {
        let verb_start = self.m_rawPath.verbs().len();
        let point_start = self.m_rawPath.points().len();
        self.m_rawPath.add_path(&path.m_rawPath, matrix);
        if matrix != Mat2D::IDENTITY {
            self.m_rawPath
                .prune_empty_segments_from_offsets(verb_start, point_start);
        }
        self.m_dirt.set(u32::MAX);
    }
    pub fn addRenderPathBackwardsSource(&mut self, path: &RiveRenderPath, matrix: Mat2D) {
        self.assertRawPathMutationsUnlocked();
        let verb_start = self.m_rawPath.verbs().len();
        let point_start = self.m_rawPath.points().len();
        self.m_rawPath
            .add_path_backwards_with_transform(&path.m_rawPath, matrix);
        if matrix != Mat2D::IDENTITY {
            self.m_rawPath
                .prune_empty_segments_from_offsets(verb_start, point_start);
        }
        self.m_dirt.set(u32::MAX);
    }
}

pub(crate) fn calculate_pixel_bounds(
    path: &RiveRenderPath,
    matrix: Mat2D,
    stroke: Option<&crate::mechanical_port::source::renderer::include::rive::renderer::rive_renderer_hpp::StrokeParams>,
    feather: f32,
    inkbleed: bool,
) -> nux_render_api::IntegerAabb {
    let mut mapped_bounds = if matrix.0[2] == 0.0 && matrix.0[1] == 0.0 {
        matrix.map_bounds(path.getBounds())
    } else {
        matrix.map_bounding_box(path.getRawPath().points())
    };
    debug_assert!(mapped_bounds.width() >= 0.0);
    debug_assert!(mapped_bounds.height() >= 0.0);
    if stroke.is_some() || feather != 0.0 {
        if let Some(stroke) = stroke {
            debug_assert_eq!(stroke.position, nux_render_api::StrokePosition::Center);
        }
        let outset = RiveRenderPath::calculateBoundsOutset(stroke, feather);
        let stroke_pixel_outset =
            matrix.map_bounds(nux_render_api::Aabb::new(0.0, 0.0, outset, outset));
        // Butt/bevel AA can extend by a full pixel diagonally under Manhattan AA.
        mapped_bounds = mapped_bounds.outset(
            stroke_pixel_outset.width() + 1.0,
            stroke_pixel_outset.height() + 1.0,
        );
    }
    if inkbleed {
        mapped_bounds = mapped_bounds.outset(0.5, 0.5);
    }
    mapped_bounds.round_out()
}
