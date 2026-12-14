//! CPU path preparation translated from `renderer/src/draw.cpp`.

pub(crate) mod cubic_batch;
mod cubic_math;
pub(crate) use cubic_math::process_pieces;
use cubic_math::*;

#[cfg(test)]
use crate::gpu::TriangleVertex;
use crate::gpu::{
    BEVEL_JOIN_CONTOUR_FLAG, CONTOUR_ID_MASK, CULL_EXCESS_TESSELLATION_SEGMENTS_CONTOUR_FLAG,
    CUSP_JOIN_CONTOUR_FLAG, ContourData, CoverageBufferRange, EMULATED_STROKE_CAP_CONTOUR_FLAG,
    FEATHER_JOIN_CONTOUR_FLAG, MAX_PARAMETRIC_SEGMENTS, MIDPOINT_FAN_PATCH_SEGMENT_SPAN,
    MITER_CLIP_JOIN_CONTOUR_FLAG, MITER_REVERT_JOIN_CONTOUR_FLAG, NEGATE_PATH_FILL_COVERAGE_FLAG,
    OUTER_CUBIC_PATCH_SEGMENT_SPAN, OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE,
    PARAMETRIC_PRECISION, POLAR_PRECISION, PathData, RETROFIT_TRI_STRIP_CONTOUR_FLAG,
    ROUND_JOIN_CONTOUR_FLAG, TESS_TEXTURE_WIDTH, TessVertexSpan,
};
use crate::gr_triangulator::{InnerFanTriangulator, WindingFaces};
use bytemuck::Zeroable;
use nux_render_api::{Aabb, FillRule, Mat2D, PathVerb, RawPath, StrokeCap, StrokeJoin, Vec2D};
use smallvec::SmallVec;
use std::rc::Rc;

#[cfg(test)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Contour {
    pub points: Vec<Vec2D>,
    pub closed: bool,
}

pub(crate) struct FillTessellation {
    pub spans: Vec<TessVertexSpan>,
    pub path: PathData,
    pub contours: Vec<ContourData>,
    pub base_instance: u32,
    pub instance_count: u32,
}

impl Clone for FillTessellation {
    fn clone(&self) -> Self {
        #[cfg(test)]
        FILL_TESSELLATION_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            spans: self.spans.clone(),
            path: self.path,
            contours: self.contours.clone(),
            base_instance: self.base_instance,
            instance_count: self.instance_count,
        }
    }
}

pub(crate) struct StrokeTessellation {
    pub tessellation: FillTessellation,
    #[cfg(test)]
    pub local_contour_ids_are_dense: bool,
}

pub(crate) struct InteriorTessellation {
    pub spans: Vec<TessVertexSpan>,
    pub path: PathData,
    pub contours: Vec<ContourData>,
    pub triangulator: Rc<InnerFanTriangulator>,
    pub path_fill_rule: FillRule,
    pub triangulator_reverse_triangles: bool,
    pub triangulator_negate_winding: bool,
    pub max_triangle_vertex_count: usize,
    pub base_instance: u32,
    pub instance_count: u32,
}

impl Clone for InteriorTessellation {
    fn clone(&self) -> Self {
        #[cfg(test)]
        INTERIOR_TESSELLATION_CLONE_COUNT.with(|count| count.set(count.get() + 1));
        Self {
            spans: self.spans.clone(),
            path: self.path,
            contours: self.contours.clone(),
            triangulator: self.triangulator.clone(),
            path_fill_rule: self.path_fill_rule,
            triangulator_reverse_triangles: self.triangulator_reverse_triangles,
            triangulator_negate_winding: self.triangulator_negate_winding,
            max_triangle_vertex_count: self.max_triangle_vertex_count,
            base_instance: self.base_instance,
            instance_count: self.instance_count,
        }
    }
}

impl InteriorTessellation {
    #[cfg(test)]
    pub(crate) fn visit_triangles(
        &self,
        path_id: u16,
        faces: WindingFaces,
        mut visit: impl FnMut(i16, [TriangleVertex; 3]),
    ) {
        #[cfg(test)]
        INTERIOR_TRIANGLE_VISIT_COUNT.with(|count| count.set(count.get() + 1));
        let triangles = self.triangulator.triangles(
            path_id,
            self.path_fill_rule,
            self.triangulator_reverse_triangles,
            self.triangulator_negate_winding,
            faces,
        );
        for triangle in triangles.chunks_exact(3) {
            let weight = i16::try_from(triangle[0].weight_path_id >> 16)
                .expect("interior triangle winding fits i16");
            debug_assert!(
                triangle
                    .iter()
                    .all(|vertex| vertex.weight_path_id >> 16 == i32::from(weight))
            );
            if !faces.includes(weight) {
                continue;
            }
            let mut emitted = [triangle[0], triangle[1], triangle[2]];
            for vertex in &mut emitted {
                vertex.weight_path_id = (vertex.weight_path_id & !0xffff) | i32::from(path_id);
            }
            visit(weight, emitted);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FeatherFillDirection {
    Forward,
    Reverse,
    ReverseThenForward,
    ForwardThenReverse,
}

#[inline]
pub(crate) fn mat2d_determinant(matrix: Mat2D) -> f32 {
    let [xx, yx, xy, yy, _, _] = matrix.0;
    xx.mul_add(yy, -(xy * yx))
}

pub(crate) fn feather_atlas_fill_direction(
    transform: Mat2D,
    fill_rule: FillRule,
    is_stroke: bool,
) -> FeatherFillDirection {
    if !is_stroke && fill_rule == FillRule::Clockwise && mat2d_determinant(transform) < 0.0 {
        FeatherFillDirection::Reverse
    } else {
        FeatherFillDirection::Forward
    }
}

#[derive(Clone)]
struct StrokeCurve {
    cubic: [Vec2D; 4],
    is_line: bool,
}

struct StrokeContour {
    curves: SmallVec<[StrokeCurve; 1]>,
    first: Vec2D,
    current: Vec2D,
    closed: bool,
}

#[derive(Clone, Copy)]
struct PreparedStrokeCurve {
    tangents: [Vec2D; 2],
    original_start_tangent: Vec2D,
    parametric_segments: u32,
    polar_segments: u32,
    ends_original_curve: bool,
    ends_at_cusp: bool,
    join_rotation_slot: usize,
}

#[derive(Clone, Copy, Default)]
struct StrokeChops {
    roots: [f32; 2],
    count: u8,
    are_cusps: bool,
}

impl StrokeChops {
    fn chop(self, cubic: [Vec2D; 4]) -> SmallVec<[[Vec2D; 4]; 3]> {
        if self.count == 0 {
            // Preserve the scalar line fast path: no heap allocation for an
            // unchanged cubic in either pass.
            return smallvec::smallvec![cubic];
        }
        let n = self.count as usize;
        if !self.are_cusps {
            return match n {
                1 => {
                    let (a, b) = split_cubic(cubic, self.roots[0]);
                    smallvec::smallvec![a, b]
                }
                2 => {
                    let [a, b, c] = split_cubic_at_two(cubic, self.roots[0], self.roots[1]);
                    smallvec::smallvec![a, b, c]
                }
                _ => unreachable!("a cubic has at most two convex chops"),
            };
        }
        // Upstream ChopBuffer: at most five temporary pieces around two cusps.
        // Keep the slivers on the stack and collapse them before publication.
        const EPSILON: f32 = 1.0 / 4096.0;
        let mut ts = [0.0; 4];
        for i in 0..n {
            let lo = if i == 0 {
                0.0
            } else {
                (self.roots[i - 1] + self.roots[i]) * 0.5
            };
            let hi = if i + 1 == n {
                1.0
            } else {
                (self.roots[i] + self.roots[i + 1]) * 0.5
            };
            ts[2 * i] = (self.roots[i] - EPSILON).max(lo);
            ts[2 * i + 1] = (self.roots[i] + EPSILON).min(hi);
        }
        let mut pieces = SmallVec::<[[Vec2D; 4]; 5]>::new();
        let mut remaining = cubic;
        let mut last = 0.0;
        for i in 0..n {
            let t0 = ((ts[2 * i] - last) / (1.0 - last)).max(0.0).min(1.0);
            let t1 = ((ts[2 * i + 1] - last) / (1.0 - last)).max(0.0).min(1.0);
            let [a, b, c] = split_cubic_at_two(remaining, t0, t1);
            pieces.extend([a, b]);
            remaining = c;
            last = ts[2 * i + 1];
        }
        pieces.push(remaining);
        for i in 0..n {
            let cusp = eval_cubic(cubic, self.roots[i]);
            pieces[2 * i][3] = cusp;
            pieces[2 * i + 2][0] = cusp;
        }
        pieces.into_iter().step_by(2).collect()
    }
}

type PendingStrokeCurve = ([Vec2D; 4], Vec2D, u32, u32, u32, u32);

#[derive(Default)]
pub(crate) struct StrokePreparationScratch {
    // Keep contour slots alive so both the outer Vec and spilled per-contour
    // SmallVec storage survive until the frame ends.
    contours: Vec<StrokeContour>,
    prepared: Vec<PreparedStrokeCurve>,
    // Store chop parameters, not chopped control points. The push pass repeats
    // the same chop, matching upstream's m_numChops/m_chopVertices queues.
    chops: Vec<StrokeChops>,
    pending: Vec<PendingStrokeCurve>,
    #[cfg(test)]
    stats: StrokePreparationStats,
}

impl StrokePreparationScratch {
    #[cfg(test)]
    pub(crate) fn retained_capacity_bytes(&self) -> usize {
        let contour_bytes = self
            .contours
            .capacity()
            .saturating_mul(std::mem::size_of::<StrokeContour>());
        let spilled_curve_bytes = self
            .contours
            .iter()
            .filter(|contour| contour.curves.spilled())
            .map(|contour| {
                contour
                    .curves
                    .capacity()
                    .saturating_mul(std::mem::size_of::<StrokeCurve>())
            })
            .fold(0usize, usize::saturating_add);
        contour_bytes
            .saturating_add(spilled_curve_bytes)
            .saturating_add(
                self.chops
                    .capacity()
                    .saturating_mul(std::mem::size_of::<StrokeChops>()),
            )
            .saturating_add(
                self.prepared
                    .capacity()
                    .saturating_mul(std::mem::size_of::<PreparedStrokeCurve>()),
            )
            .saturating_add(
                self.pending
                    .capacity()
                    .saturating_mul(std::mem::size_of::<PendingStrokeCurve>()),
            )
    }

    #[cfg(test)]
    pub(crate) fn reset_for_reuse(&mut self) {
        for contour in &mut self.contours {
            contour.curves.clear();
        }
        self.prepared.clear();
        self.chops.clear();
        self.pending.clear();
    }
}

#[cfg(test)]
impl StrokePreparationScratch {
    pub(crate) fn stats(&self) -> StrokePreparationStats {
        self.stats
    }

    pub(crate) fn reserve_retained_bytes_for_test(&mut self, bytes: usize) {
        let entries = (bytes / std::mem::size_of::<PendingStrokeCurve>()).saturating_add(1);
        self.pending.reserve_exact(entries);
    }
}

#[cfg(test)]
pub(crate) fn build_stroke_tessellation(
    path: &RawPath,
    transform: Mat2D,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
) -> Option<FillTessellation> {
    build_stroke_tessellation_with_layout(path, transform, thickness, join, cap)
        .map(|built| built.tessellation)
}

#[allow(dead_code)] // Retain the fresh-scratch entry point for standalone callers.
pub(crate) fn build_stroke_tessellation_with_layout(
    path: &RawPath,
    transform: Mat2D,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
) -> Option<StrokeTessellation> {
    let mut scratch = StrokePreparationScratch::default();
    build_stroke_tessellation_with_layout_using_scratch(
        path,
        transform,
        thickness,
        join,
        cap,
        &mut scratch,
    )
}

pub(crate) fn build_stroke_tessellation_with_layout_forced_closed(
    path: &RawPath,
    transform: Mat2D,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    force_closed: bool,
    depth_stencil: bool,
) -> Option<StrokeTessellation> {
    build_stroke_or_feather_tessellation_using_scratch(
        path,
        transform,
        Some((thickness, join, cap)),
        0.0,
        false,
        force_closed,
        depth_stencil,
        &mut StrokePreparationScratch::default(),
    )
}

pub(crate) fn build_stroke_tessellation_with_layout_using_scratch(
    path: &RawPath,
    transform: Mat2D,
    thickness: f32,
    join: StrokeJoin,
    cap: StrokeCap,
    scratch: &mut StrokePreparationScratch,
) -> Option<StrokeTessellation> {
    build_stroke_or_feather_tessellation_using_scratch(
        path,
        transform,
        Some((thickness, join, cap)),
        0.0,
        false,
        false,
        false,
        scratch,
    )
}

#[cfg(test)]
pub(crate) fn build_feather_tessellation(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
) -> Option<FillTessellation> {
    build_feather_tessellation_with_direction(
        path,
        transform,
        paint_feather,
        stroke,
        FeatherFillDirection::ReverseThenForward,
    )
    .map(|built| built.tessellation)
}

#[cfg(test)]
pub(crate) fn build_feather_atlas_tessellation(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
) -> Option<FillTessellation> {
    build_feather_tessellation_with_direction(
        path,
        transform,
        paint_feather,
        stroke,
        FeatherFillDirection::Forward,
    )
    .map(|built| built.tessellation)
}

pub(crate) fn build_feather_tessellation_with_direction(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
    fill_direction: FeatherFillDirection,
) -> Option<StrokeTessellation> {
    build_feather_tessellation_with_direction_impl(
        path,
        transform,
        paint_feather,
        stroke,
        fill_direction,
        true,
        false,
    )
}

/// Builds source `PathDraw` feather geometry from the path that
/// `RiveRenderer::drawPath` has already softened when required.
///
/// The generic logical renderer enters through
/// `build_feather_tessellation_with_direction` with an original path and owns
/// that source preparation itself. The mechanical renderer enters here after
/// translating the earlier `RiveRenderer::drawPath` preparation step, so
/// repeating it would soften large-feather fills twice.
#[cfg(any(
    test,
    feature = "ore-gl",
    feature = "native-vulkan-experimental",
    feature = "native-webgpu-experimental",
    all(
        feature = "native-metal-experimental",
        any(
            target_os = "ios",
            target_os = "macos",
            target_os = "tvos",
            target_os = "visionos"
        )
    )
))]
pub(crate) fn build_prepared_feather_tessellation_with_direction(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
    fill_direction: FeatherFillDirection,
    force_closed: bool,
) -> Option<StrokeTessellation> {
    build_feather_tessellation_with_direction_impl(
        path,
        transform,
        paint_feather,
        stroke,
        fill_direction,
        false,
        force_closed,
    )
}

pub(crate) fn build_prepared_feather_tessellation_with_batch(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
    fill_direction: FeatherFillDirection,
    force_closed: bool,
    scratch: &mut StrokePreparationScratch,
    batch: &mut cubic_batch::CubicBatch,
) -> Option<StrokeTessellation> {
    #[cfg(test)]
    FEATHER_TESSELLATION_BUILD_COUNT.with(|count| count.set(count.get() + 1));
    let radius = crate::gpu::feather_radius_from_feather(paint_feather);
    if radius <= 0.0 || !radius.is_finite() {
        return None;
    }
    let mut tessellation = build_stroke_or_feather_tessellation_with_batch(
        path,
        transform,
        stroke,
        paint_feather,
        false,
        force_closed,
        false,
        scratch,
        batch,
    )?;
    if stroke.is_none() {
        match fill_direction {
            FeatherFillDirection::Forward => {}
            FeatherFillDirection::Reverse => {
                tessellation.tessellation.make_single_sided_reverse(true)
            }
            FeatherFillDirection::ReverseThenForward => {
                tessellation.tessellation.make_double_sided()
            }
            FeatherFillDirection::ForwardThenReverse => tessellation
                .tessellation
                .make_double_sided_with_direction(true),
        }
    }
    Some(tessellation)
}

fn build_feather_tessellation_with_direction_impl(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
    fill_direction: FeatherFillDirection,
    soften_feather_fill: bool,
    force_closed: bool,
) -> Option<StrokeTessellation> {
    #[cfg(test)]
    FEATHER_TESSELLATION_BUILD_COUNT.with(|count| count.set(count.get() + 1));
    let feather_radius = crate::gpu::feather_radius_from_feather(paint_feather);
    if feather_radius <= 0.0 || !feather_radius.is_finite() {
        return None;
    }
    let mut tessellation = build_stroke_or_feather_tessellation(
        path,
        transform,
        stroke,
        paint_feather,
        soften_feather_fill,
        force_closed,
    )?;
    if stroke.is_none() {
        match fill_direction {
            FeatherFillDirection::Forward => {}
            FeatherFillDirection::Reverse => {
                tessellation.tessellation.make_single_sided_reverse(true)
            }
            FeatherFillDirection::ReverseThenForward => {
                tessellation.tessellation.make_double_sided()
            }
            FeatherFillDirection::ForwardThenReverse => {
                tessellation
                    .tessellation
                    .make_double_sided_with_direction(true);
            }
        }
    }
    Some(tessellation)
}

pub(crate) fn feather_requires_atlas(
    paint_feather: f32,
    transform: Mat2D,
    force_atlas: bool,
) -> bool {
    force_atlas || feather_atlas_scale(paint_feather, transform) <= 0.5
}

pub(crate) fn feather_atlas_scale(paint_feather: f32, transform: Mat2D) -> f32 {
    let device_radius =
        crate::gpu::feather_radius_from_feather(paint_feather) * max_matrix_scale(transform);
    16.0 / device_radius.max(16.0)
}

pub(crate) fn feather_pixel_bounds(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
) -> Option<[i32; 4]> {
    feather_pixel_bounds_impl(path, transform, paint_feather, stroke, true)
}

/// Source `PathDraw::Make` bounds for a path already prepared by
/// `RiveRenderer::drawPath`.
#[cfg(any(
    test,
    feature = "ore-gl",
    feature = "native-vulkan-experimental",
    feature = "native-webgpu-experimental",
    all(
        feature = "native-metal-experimental",
        any(
            target_os = "ios",
            target_os = "macos",
            target_os = "tvos",
            target_os = "visionos"
        )
    )
))]
pub(crate) fn prepared_feather_pixel_bounds(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
) -> Option<[i32; 4]> {
    feather_pixel_bounds_impl(path, transform, paint_feather, stroke, false)
}

fn feather_pixel_bounds_impl(
    path: &RawPath,
    transform: Mat2D,
    paint_feather: f32,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
    soften_feather_fill: bool,
) -> Option<[i32; 4]> {
    let matrix_scale = max_matrix_scale(transform);
    let softened_path = (soften_feather_fill
        && stroke.is_none()
        && feather_fill_requires_softening(paint_feather, matrix_scale))
    .then(|| {
        softened_path_for_feathering(
            path,
            crate::gpu::feather_radius_from_feather(paint_feather),
            matrix_scale,
        )
    });
    let path = softened_path.as_ref().unwrap_or(path);
    let mut mapped_bounds = transform.map_bounding_box(path.points());
    debug_assert!(mapped_bounds.width() >= 0.0);
    debug_assert!(mapped_bounds.height() >= 0.0);
    let mut radius = stroke.map_or(0.0, |(thickness, join, cap)| {
        let stroke_radius = thickness * 0.5;
        if join == StrokeJoin::Miter {
            stroke_radius * 4.0
        } else if cap == StrokeCap::Square {
            stroke_radius * std::f32::consts::SQRT_2
        } else {
            stroke_radius
        }
    });
    radius += crate::gpu::feather_radius_from_feather(paint_feather);
    let stroke_pixel_outset = transform.map_bounds(Aabb::new(0.0, 0.0, radius, radius));
    mapped_bounds = mapped_bounds.outset(
        stroke_pixel_outset.width() + 1.0,
        stroke_pixel_outset.height() + 1.0,
    );
    let bounds = mapped_bounds.round_out();
    Some([bounds.left, bounds.top, bounds.right, bounds.bottom])
}

pub(crate) fn path_pixel_bounds(path: &RawPath, transform: Mat2D) -> Option<[i32; 4]> {
    let mapped_bounds = transform.map_bounding_box(path.points());
    debug_assert!(mapped_bounds.width() >= 0.0);
    debug_assert!(mapped_bounds.height() >= 0.0);
    let bounds = mapped_bounds.round_out();
    Some([bounds.left, bounds.top, bounds.right, bounds.bottom])
}

#[cfg(test)]
pub(crate) fn clockwise_atomic_coverage_range(
    path: &RawPath,
    transform: Mat2D,
    viewport_width: u32,
    viewport_height: u32,
    offset: usize,
) -> Option<(CoverageBufferRange, usize)> {
    let bounds = path_pixel_bounds(path, transform)?;
    clockwise_atomic_coverage_range_from_bounds(bounds, viewport_width, viewport_height, offset)
}

#[cfg(test)]
pub(crate) fn clockwise_atomic_coverage_range_from_bounds(
    [left, top, right, bottom]: [i32; 4],
    viewport_width: u32,
    viewport_height: u32,
    offset: usize,
) -> Option<(CoverageBufferRange, usize)> {
    const PADDING: i32 = 2;
    const TILE_SIZE: u32 = 32;

    let left = left.clamp(0, viewport_width as i32);
    let top = top.clamp(0, viewport_height as i32);
    let right = right.clamp(0, viewport_width as i32);
    let bottom = bottom.clamp(0, viewport_height as i32);
    if right <= left || bottom <= top {
        return None;
    }
    let padded_width = u32::try_from(right - left + PADDING * 2).ok()?;
    let padded_height = u32::try_from(bottom - top + PADDING * 2).ok()?;
    let coverage_width = padded_width.checked_next_multiple_of(TILE_SIZE)?;
    let coverage_height = padded_height.checked_next_multiple_of(TILE_SIZE)?;
    let word_count = (coverage_width as usize).checked_mul(coverage_height as usize)?;
    Some((
        CoverageBufferRange {
            offset: u32::try_from(offset).ok()?,
            pitch: coverage_width,
            offset_x: (-left + PADDING) as f32,
            offset_y: (-top + PADDING) as f32,
        },
        word_count,
    ))
}

fn fixed_join_segment_count(depth_stencil: bool, join: StrokeJoin) -> u32 {
    debug_assert_ne!(join, StrokeJoin::Round);
    if depth_stencil {
        match join {
            StrokeJoin::Bevel => 3,
            StrokeJoin::Miter => 4,
            StrokeJoin::Round => unreachable!(),
        }
    } else {
        5
    }
}

fn build_stroke_or_feather_tessellation(
    path: &RawPath,
    transform: Mat2D,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
    paint_feather: f32,
    soften_feather_fill: bool,
    force_closed: bool,
) -> Option<StrokeTessellation> {
    let mut scratch = StrokePreparationScratch::default();
    build_stroke_or_feather_tessellation_using_scratch(
        path,
        transform,
        stroke,
        paint_feather,
        soften_feather_fill,
        force_closed,
        false,
        &mut scratch,
    )
}

fn build_stroke_or_feather_tessellation_using_scratch(
    path: &RawPath,
    transform: Mat2D,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
    paint_feather: f32,
    soften_feather_fill: bool,
    force_closed: bool,
    depth_stencil: bool,
    scratch: &mut StrokePreparationScratch,
) -> Option<StrokeTessellation> {
    build_stroke_or_feather_tessellation_with_batch(
        path,
        transform,
        stroke,
        paint_feather,
        soften_feather_fill,
        force_closed,
        depth_stencil,
        scratch,
        &mut cubic_batch::CubicBatch::default(),
    )
}

pub(crate) fn build_stroke_or_feather_tessellation_with_batch(
    path: &RawPath,
    transform: Mat2D,
    stroke: Option<(f32, StrokeJoin, StrokeCap)>,
    paint_feather: f32,
    soften_feather_fill: bool,
    force_closed: bool,
    depth_stencil: bool,
    scratch: &mut StrokePreparationScratch,
    batch: &mut cubic_batch::CubicBatch,
) -> Option<StrokeTessellation> {
    let matrix_scale = max_matrix_scale(transform);
    let feather_radius = crate::gpu::feather_radius_from_feather(paint_feather);
    let softened_path = (soften_feather_fill
        && stroke.is_none()
        && feather_fill_requires_softening(paint_feather, matrix_scale))
    .then(|| softened_path_for_feathering(path, feather_radius, matrix_scale));
    let path = softened_path.as_ref().unwrap_or(path);
    #[cfg(test)]
    let StrokePreparationScratch {
        contours,
        prepared,
        chops,
        pending,
        stats,
    } = scratch;
    #[cfg(not(test))]
    let StrokePreparationScratch {
        contours,
        prepared,
        chops,
        pending,
    } = scratch;
    prepared.clear();
    chops.clear();
    pending.clear();
    #[cfg(test)]
    let contour_capacity_before = contours.capacity();
    let contour_count = stroke_contours(path, contours)?;
    #[cfg(test)]
    let contour_capacity_grew = contours.capacity() != contour_capacity_before;
    let contours = &mut contours[..contour_count];
    let is_stroke = stroke.is_some();
    if !is_stroke || force_closed {
        for contour in &mut *contours {
            contour.closed = true;
        }
    }
    let (thickness, join, cap) = stroke.unwrap_or((0.0, StrokeJoin::Bevel, StrokeCap::Butt));
    let stroke_radius = thickness * 0.5;
    if (is_stroke && stroke_radius <= 0.0) || contours.is_empty() {
        return None;
    }
    for contour in &mut *contours {
        normalize_stroke_contour_curves(contour);
    }
    let feather_screen_radius = (feather_radius * matrix_scale).min(feather_max_screen_radius());
    let parametric_precision = if feather_radius > 1.0 {
        (PARAMETRIC_PRECISION as f32 * 100.0 / (feather_radius * matrix_scale))
            .min(PARAMETRIC_PRECISION as f32)
    } else {
        PARAMETRIC_PRECISION as f32
    };
    let polar_segments_per_radian =
        polar_segments_per_radian(feather_screen_radius + stroke_radius * matrix_scale);
    let cap_segments = match cap {
        StrokeCap::Round => (polar_segments_per_radian * std::f32::consts::PI)
            .ceil()
            .min(crate::gpu::MAX_POLAR_SEGMENTS as f32) as u32,
        StrokeCap::Butt => fixed_join_segment_count(depth_stencil, StrokeJoin::Bevel),
        StrokeCap::Square => 5,
    };
    let cap_segments = (cap_segments + 2).min(crate::gpu::MAX_POLAR_SEGMENTS);
    let cap_flags = match cap {
        StrokeCap::Butt => BEVEL_JOIN_CONTOUR_FLAG,
        StrokeCap::Round => ROUND_JOIN_CONTOUR_FLAG,
        StrokeCap::Square => MITER_CLIP_JOIN_CONTOUR_FLAG,
    } | EMULATED_STROKE_CAP_CONTOUR_FLAG;
    let join_flags = if is_stroke {
        match join {
            StrokeJoin::Miter => MITER_REVERT_JOIN_CONTOUR_FLAG,
            StrokeJoin::Round => ROUND_JOIN_CONTOUR_FLAG,
            StrokeJoin::Bevel => BEVEL_JOIN_CONTOUR_FLAG,
        }
    } else {
        FEATHER_JOIN_CONTOUR_FLAG
    };
    let feather_join_segments = ((polar_segments_per_radian * std::f32::consts::PI).ceil() + 4.0)
        .clamp(6.0, crate::gpu::MAX_POLAR_SEGMENTS as f32) as u32;
    // Source sizes storage from cached verb counts. Our combined records also
    // hold lines and their rotations (C++ keeps those outside its curve slots).
    // Include a possible implicit closing line for every contour, not merely
    // explicit close verbs. This boundary also accepts quads, converted to
    // cubics by stroke_contours instead of by the upstream path factory.
    let cubic_count = path
        .verb_count(PathVerb::Cubic)
        .checked_add(path.verb_count(PathVerb::Quad))
        .expect("stroke cubic capacity overflow");
    let line_capacity = path
        .verb_count(PathVerb::Line)
        .checked_add(contour_count)
        .expect("stroke line capacity overflow");
    // Each cubic needs at most three pieces. Cusp and authored join rotations
    // live in those same records, so they need no additional record slots.
    let prepared_capacity = cubic_count
        .checked_mul(3)
        .and_then(|count| count.checked_add(line_capacity))
        .expect("stroke preparation capacity overflow");
    let pending_capacity = prepared_capacity
        .checked_add(1)
        .expect("stroke pending capacity overflow")
        .max(2);
    #[cfg(test)]
    let prepared_capacity_before = prepared.capacity();
    #[cfg(test)]
    let pending_capacity_before = pending.capacity();
    prepared.reserve(prepared_capacity);
    // The Rust re-chop zip retains a zero-chop record for each line too.
    chops.reserve(
        cubic_count
            .checked_add(line_capacity)
            .expect("stroke chop capacity overflow"),
    );
    pending.reserve(pending_capacity);
    #[cfg(test)]
    {
        stats.builds += 1;
        stats.contours += contours.len();
        stats.inline_one_curve_contours += contours
            .iter()
            .filter(|contour| contour.curves.len() == 1 && !contour.curves.spilled())
            .count();
        stats.spilled_curve_contours += contours
            .iter()
            .filter(|contour| contour.curves.spilled())
            .count();
        stats.contour_capacity_growths += usize::from(contour_capacity_grew);
        stats.prepared_capacity_growths +=
            usize::from(prepared.capacity() != prepared_capacity_before);
        stats.pending_capacity_growths +=
            usize::from(pending.capacity() != pending_capacity_before);
    }
    let cubic_count = contours
        .iter()
        .flat_map(|c| c.curves.iter())
        .filter(|c| !c.is_line)
        .count();
    batch.resize(cubic_count, cubic_count * 3, is_stroke);
    batch.raw_path_cubic_points.clear();
    batch.tangent_pairs.clear();
    batch.authored_join_slots.clear();
    let mut cubic_index = 0;
    for contour in contours.iter() {
        for (index, curve) in contour.curves.iter().enumerate() {
            if !curve.is_line {
                batch.raw_path_cubic_points.push(curve.cubic);
                batch.set_cubic(cubic_index, curve.cubic);
                if is_stroke {
                    batch.rotation_slots[cubic_index] = batch.tangent_pairs.len() as u32;
                    batch.tangent_pairs.push([Vec2D::new(0.0, 1.0); 2]);
                }
                cubic_index += 1;
            }
            let slot = if is_stroke
                && join == StrokeJoin::Round
                && (index + 1 < contour.curves.len() || contour.closed)
            {
                let next = &contour.curves[(index + 1) % contour.curves.len()];
                let end = if curve.is_line {
                    subtract(curve.cubic[3], curve.cubic[0])
                } else {
                    cubic_tangents(curve.cubic)[1]
                };
                let start = if next.is_line {
                    subtract(next.cubic[3], next.cubic[0])
                } else {
                    cubic_tangents(next.cubic)[0]
                };
                let slot = batch.tangent_pairs.len();
                batch.tangent_pairs.push([end, start]);
                slot
            } else {
                usize::MAX
            };
            batch.authored_join_slots.push(slot);
        }
    }
    if cubic_count > 0 {
        let last = batch.raw_path_cubic_points[cubic_count - 1];
        for i in cubic_count..cubic_count.next_multiple_of(4) {
            batch.set_cubic(i, last);
        }
    }
    batch.chop_keys.clear();
    batch.chop_keys.resize(cubic_count.next_multiple_of(4), 0);
    batch.chop_candidates.clear();
    if is_stroke {
        for first in (0..cubic_count).step_by(4) {
            let lanes = std::array::from_fn(|lane| batch.cubic(first + lane));
            let no_chops = cubics_need_no_chops(lanes);
            for lane in 0..4 {
                if first + lane < cubic_count && !no_chops[lane] {
                    batch.chop_candidates.push((first + lane) as u32);
                }
            }
        }
    }
    let candidates = batch.chop_candidates.len();
    batch.chop_t0.resize(candidates.next_multiple_of(4), 0.0);
    batch.chop_t1.resize(candidates.next_multiple_of(4), 0.0);
    for first in (0..candidates).step_by(4) {
        let lanes = std::array::from_fn(|lane| {
            batch.cubic(batch.chop_candidates[(first + lane).min(candidates - 1)] as usize)
        });
        let found = find_cubic_convex_180_chops4(lanes);
        for lane in 0..4 {
            batch.chop_t0[first + lane] = found.t0[lane];
            batch.chop_t1[first + lane] = found.t1[lane];
            if first + lane >= candidates {
                continue;
            }
            let i = batch.chop_candidates[first + lane] as usize;
            if found.possible_cusps[lane] {
                let (roots, cusps) = find_cubic_convex_180_chops(lanes[lane]);
                batch.chop_keys[i] = ((roots.len() as u8) << 1) | u8::from(cusps);
                batch.chop_t0[first + lane] = roots.first().copied().unwrap_or(0.0);
                batch.chop_t1[first + lane] = roots.get(1).copied().unwrap_or(0.0);
            } else {
                batch.chop_keys[i] = found.num_chops[lane] << 1;
            }
        }
    }
    batch.candidate_slots.clear();
    batch.candidate_slots.resize(cubic_count, usize::MAX);
    batch.extra_curve_indices.clear();
    batch.extra_curve_indices.resize(cubic_count, 0);
    batch.cusp_join_slots.clear();
    batch.cusp_join_slots.resize(cubic_count * 3, usize::MAX);
    batch.cusp_joins.clear();
    let mut piece_count = cubic_count;
    for candidate in 0..candidates {
        let i = batch.chop_candidates[candidate] as usize;
        batch.candidate_slots[i] = candidate;
        let key = batch.chop_keys[i];
        let count = key >> 1;
        if count == 0 {
            continue;
        }
        let chop = StrokeChops {
            roots: [batch.chop_t0[candidate], batch.chop_t1[candidate]],
            count,
            are_cusps: key & 1 != 0,
        };
        let pieces = chop.chop(batch.raw_path_cubic_points[i]);
        batch.set_cubic(i, pieces[0]);
        batch.extra_curve_indices[i] = piece_count;
        let mut before_piece = i;
        for piece in pieces.into_iter().skip(1) {
            let before = batch.rotation_slots[before_piece];
            let cusp_slot = if chop.are_cusps {
                let slot = batch.tangent_pairs.len();
                batch.tangent_pairs.push([Vec2D::new(0.0, 1.0); 2]);
                Some(slot)
            } else {
                None
            };
            let after = batch.tangent_pairs.len() as u32;
            batch.rotation_slots[piece_count] = after;
            batch.tangent_pairs.push([Vec2D::new(0.0, 1.0); 2]);
            if let Some(slot) = cusp_slot {
                batch.cusp_joins.push([slot as u32, before, after]);
                batch.cusp_join_slots[before_piece] = slot;
            }
            batch.set_cubic(piece_count, piece);
            before_piece = piece_count;
            piece_count += 1;
        }
    }
    if piece_count > 0 {
        let last = batch.cubic(piece_count - 1);
        for i in piece_count..piece_count.next_multiple_of(4) {
            batch.set_cubic(i, last);
        }
    }
    let mut counts = std::mem::take(&mut batch.parametric_counts);
    counts.resize(piece_count.next_multiple_of(4), 0);
    process_pieces(
        batch,
        piece_count,
        parametric_precision,
        transform,
        &mut counts,
    );
    batch.parametric_counts = counts;
    if is_stroke {
        for first in (0..piece_count).step_by(4) {
            let lanes = std::array::from_fn(|lane| batch.cubic(first + lane));
            let tangents = find_cubic_tangents4(lanes);
            for lane in 0..4 {
                if first + lane < piece_count {
                    batch.tangent_pairs[batch.rotation_slots[first + lane] as usize] =
                        tangents[lane];
                }
            }
        }
        for &[join, before, after] in &batch.cusp_joins {
            batch.tangent_pairs[join as usize] = [
                batch.tangent_pairs[before as usize][1],
                batch.tangent_pairs[after as usize][0],
            ];
        }
        batch.polar_counts.resize(batch.tangent_pairs.len(), 0);
        count_polar_segments(
            &batch.tangent_pairs,
            polar_segments_per_radian,
            &mut batch.polar_counts,
        );
    }
    let mut original_curve_idx = 0;
    let mut original_cubic_idx = 0;
    let mut spans = Vec::new();
    let mut contour_data = Vec::with_capacity(contours.len());
    #[cfg(test)]
    let mut local_contour_ids_are_dense = true;
    let mut location = MIDPOINT_FAN_PATCH_SEGMENT_SPAN as i32;
    push_padding_span(&mut spans, 0, location);
    let path_start = location;
    for (contour_index, contour) in contours.iter_mut().enumerate() {
        let curves = &contour.curves;
        let contour_start = location as u32;
        let contour_id = (contour_index as u32 + 1) & CONTOUR_ID_MASK;
        prepared.clear();
        chops.clear();
        pending.clear();
        if curves.is_empty() && !is_stroke {
            // There is a contour record but no span carrying this local ID.
            // Preserve the generic validation/fallback for this sparse layout.
            #[cfg(test)]
            {
                local_contour_ids_are_dense = false;
            }
            contour_data.push(ContourData::new([f32::NAN, f32::NAN], 0, contour_start));
            continue;
        }
        if curves.is_empty() {
            let empty_cap = if contour.closed {
                match join {
                    StrokeJoin::Round => StrokeCap::Round,
                    StrokeJoin::Miter => StrokeCap::Square,
                    StrokeJoin::Bevel => StrokeCap::Butt,
                }
            } else {
                cap
            };
            if empty_cap == StrokeCap::Butt {
                // Source still publishes a contour record for an empty stroke
                // when another contour makes the draw nonempty. Keep local IDs
                // dense even though this contour contributes no tessellation.
                contour_data.push(ContourData::new(
                    [if contour.closed { 1.0 } else { 0.0 }, 0.0],
                    0,
                    contour_start,
                ));
                continue;
            }
            let empty_cap_segments = match empty_cap {
                StrokeCap::Round => (polar_segments_per_radian * std::f32::consts::PI)
                    .ceil()
                    .min(crate::gpu::MAX_POLAR_SEGMENTS as f32)
                    as u32,
                StrokeCap::Square => 5,
                StrokeCap::Butt => unreachable!(),
            };
            let empty_cap_segments = (empty_cap_segments + 2).min(crate::gpu::MAX_POLAR_SEGMENTS);
            let empty_cap_flags = (match empty_cap {
                StrokeCap::Round => ROUND_JOIN_CONTOUR_FLAG,
                StrokeCap::Square => MITER_CLIP_JOIN_CONTOUR_FLAG,
                StrokeCap::Butt => unreachable!(),
            }) | EMULATED_STROKE_CAP_CONTOUR_FLAG;
            for direction in [1.0, -1.0] {
                let pivot = Vec2D::new(contour.first.x + direction, contour.first.y);
                pending.push((
                    [pivot, pivot, pivot, contour.first],
                    Vec2D::new(direction, 0.0),
                    0,
                    0,
                    empty_cap_segments,
                    contour_id | empty_cap_flags,
                ));
            }
        } else {
            for curve in curves {
                let authored_join = batch.authored_join_slots[original_curve_idx];
                original_curve_idx += 1;
                if curve.is_line {
                    chops.push(StrokeChops::default());
                    let mut line = prepare_line_curve(curve);
                    line.join_rotation_slot = authored_join;
                    prepared.push(line);
                    continue;
                }
                let original_tangents = cubic_tangents(curve.cubic);
                // PathDraw only convex/180-degree chops strokes here. Source
                // feather curves were already chopped by softenedCopy and are
                // published directly (`isStroke() ? find... : 0`).
                let cubic_idx = original_cubic_idx;
                original_cubic_idx += 1;
                let candidate = batch.candidate_slots[cubic_idx];
                let key = batch.chop_keys[cubic_idx];
                let curve_chops = if key >> 1 == 0 {
                    StrokeChops::default()
                } else {
                    StrokeChops {
                        roots: [batch.chop_t0[candidate], batch.chop_t1[candidate]],
                        count: key >> 1,
                        are_cusps: key & 1 != 0,
                    }
                };
                chops.push(curve_chops);
                let chopped_count = curve_chops.count as usize + 1;
                for index in 0..chopped_count {
                    let piece_idx = if index == 0 {
                        cubic_idx
                    } else {
                        batch.extra_curve_indices[cubic_idx] + index - 1
                    };
                    let tangents = if is_stroke {
                        batch.tangent_pairs[batch.rotation_slots[piece_idx] as usize]
                    } else {
                        cubic_tangents(batch.cubic(piece_idx))
                    };
                    let parametric_segments = batch.parametric_counts[piece_idx];
                    let polar_segments = if is_stroke {
                        batch.polar_counts[batch.rotation_slots[piece_idx] as usize]
                    } else {
                        1
                    };
                    prepared.push(PreparedStrokeCurve {
                        tangents,
                        original_start_tangent: original_tangents[0],
                        parametric_segments,
                        polar_segments,
                        ends_original_curve: index + 1 == chopped_count,
                        ends_at_cusp: curve_chops.are_cusps && index + 1 < chopped_count,
                        join_rotation_slot: if curve_chops.are_cusps && index + 1 < chopped_count {
                            batch.cusp_join_slots[piece_idx]
                        } else {
                            authored_join
                        },
                    });
                }
            }
            let original_end_tangent = if let Some(curve) = curves.last() {
                if curve.is_line {
                    subtract(curve.cubic[3], curve.cubic[0])
                } else {
                    cubic_tangents(curve.cubic)[1]
                }
            } else {
                Vec2D::new(-1.0, 0.0)
            };
            let mut carried_join_tangent = Vec2D::new(0.0, 1.0);
            let rechopped = curves
                .iter()
                .zip(chops.iter())
                .flat_map(|(curve, chops)| chops.chop(curve.cubic));
            for (index, (curve, cubic)) in prepared.iter().copied().zip(rechopped).enumerate() {
                if index == 0 && !contour.closed {
                    pending.push((
                        [cubic[3], cubic[2], cubic[1], cubic[0]],
                        // Source derives the cap from the emitted cubic,
                        // including rounded controls when it came from a line.
                        cubic_tangents(cubic)[0],
                        0,
                        0,
                        cap_segments,
                        contour_id | cap_flags,
                    ));
                }
                let final_open = !contour.closed && index + 1 == prepared.len();
                let (join_tangent, join_segments, flags) = if final_open {
                    carried_join_tangent = negate(original_end_tangent);
                    (carried_join_tangent, cap_segments, contour_id | cap_flags)
                } else if curve.ends_at_cusp {
                    let next_tangent = prepared[index + 1].tangents[0];
                    (
                        next_tangent,
                        batch.polar_counts[curve.join_rotation_slot],
                        contour_id | CUSP_JOIN_CONTOUR_FLAG,
                    )
                } else if !curve.ends_original_curve {
                    (carried_join_tangent, 1, contour_id | join_flags)
                } else {
                    let next_tangent =
                        prepared[(index + 1) % prepared.len()].original_start_tangent;
                    carried_join_tangent = next_tangent;
                    let segment_count = if !is_stroke {
                        feather_join_segments
                    } else if join == StrokeJoin::Round {
                        batch.polar_counts[curve.join_rotation_slot]
                    } else {
                        fixed_join_segment_count(depth_stencil, join)
                    };
                    (carried_join_tangent, segment_count, contour_id | join_flags)
                };
                pending.push((
                    cubic,
                    join_tangent,
                    curve.parametric_segments,
                    curve.polar_segments,
                    join_segments,
                    flags,
                ));
            }
        }
        // Every cusp's polar rotation is its join segment count here. The -1
        // shares both endpoint spokes, just like upstream's cuspJoinCount
        // subtraction; it does not contribute to the authored stroke joins.
        let vertex_count = pending
            .iter()
            .map(|(_, _, parametric, polar, join, _)| parametric + polar + join - 1)
            .sum::<u32>() as i32;
        let padding = align_up(vertex_count, MIDPOINT_FAN_PATCH_SEGMENT_SPAN as i32) - vertex_count;
        let midpoint = if is_stroke {
            Vec2D::new(if contour.closed { 1.0 } else { 0.0 }, 0.0)
        } else {
            contour_midpoint(curves)
        };
        #[cfg(test)]
        {
            local_contour_ids_are_dense &=
                u32::try_from(contour_data.len() + 1).ok() == Some(contour_id);
        }
        contour_data.push(ContourData::new([midpoint.x, midpoint.y], 0, contour_start));
        for (index, (curve, tangent, parametric, polar, join, flags)) in
            pending.drain(..).enumerate()
        {
            let x0 = location;
            location += parametric as i32 + polar as i32 + join as i32 - 1
                + i32::from(index == 0) * padding;
            push_forward_tessellation_spans(
                &mut spans,
                curve.map(|point| [point.x, point.y]),
                [tangent.x, tangent.y],
                x0,
                location,
                parametric,
                polar,
                join,
                flags,
            );
        }
    }
    if contour_data.is_empty() {
        return None;
    }
    // C++ LogicalFlush writes every padding span before PathDraw geometry.
    let geometry_spans = spans.split_off(1);
    push_midpoint_tail_padding(&mut spans, location);
    spans.extend(geometry_spans);
    Some(StrokeTessellation {
        tessellation: FillTessellation {
            spans,
            path: PathData::new(transform, stroke_radius, feather_radius),
            contours: contour_data,
            base_instance: 1,
            instance_count: (location - path_start) as u32 / MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32,
        },
        #[cfg(test)]
        local_contour_ids_are_dense,
    })
}

fn normalize_stroke_contour_curves(contour: &mut StrokeContour) {
    // PathDraw::initForMidpointFan retains every authored line and cubic,
    // including zero-length verbs. They participate in endpoint averaging,
    // contour vertex counts, and tessellation span publication.
    if contour.closed && !same_point(contour.first, contour.current) {
        contour.curves.push(StrokeCurve {
            cubic: line_cubic(contour.current, contour.first),
            is_line: true,
        });
    }
}

#[inline]
fn prepare_line_curve(curve: &StrokeCurve) -> PreparedStrokeCurve {
    debug_assert!(curve.is_line);
    let tangent = subtract(curve.cubic[3], curve.cubic[0]);
    PreparedStrokeCurve {
        tangents: [tangent, tangent],
        original_start_tangent: tangent,
        parametric_segments: 1,
        polar_segments: 1,
        ends_original_curve: true,
        ends_at_cusp: false,
        join_rotation_slot: usize::MAX,
    }
}

fn feather_fill_requires_softening(paint_feather: f32, matrix_scale: f32) -> bool {
    paint_feather * matrix_scale > 1.0
}

pub(crate) fn softened_path_for_feathering(
    path: &RawPath,
    feather_radius: f32,
    matrix_scale: f32,
) -> RawPath {
    const POLAR_JOIN_PRECISION: f32 = 2.0;
    const MIN_POLAR_ANGLE: f32 = std::f32::consts::PI / 16.0;
    let radius = feather_radius * matrix_scale * 0.25;
    let cos_theta = 1.0 - (1.0 / POLAR_JOIN_PRECISION) / radius;
    let polar_segments_per_radian = 0.5 / cos_theta.max(-1.0).acos();
    let mut rotation_between_joins = 1.0 / polar_segments_per_radian;
    if rotation_between_joins < MIN_POLAR_ANGLE {
        let delta = (MIN_POLAR_ANGLE - rotation_between_joins) * 5.0;
        rotation_between_joins = MIN_POLAR_ANGLE + delta * (delta * delta);
    }
    rotation_between_joins = rotation_between_joins.min(std::f32::consts::FRAC_PI_2);

    let mut softened = RawPath::new();
    let mut point_index = 0;
    let mut current = Vec2D::new(0.0, 0.0);
    for verb in path.verbs() {
        match verb {
            PathVerb::Move => {
                current = path.points()[point_index];
                softened.move_to(current.x, current.y);
                point_index += 1;
            }
            PathVerb::Line => {
                current = path.points()[point_index];
                softened.line_to(current.x, current.y);
                point_index += 1;
            }
            PathVerb::Quad => {
                let control = path.points()[point_index];
                let end = path.points()[point_index + 1];
                append_softened_cubic(
                    &mut softened,
                    [
                        current,
                        lerp(current, control, 2.0 / 3.0),
                        lerp(end, control, 2.0 / 3.0),
                        end,
                    ],
                    rotation_between_joins,
                );
                current = end;
                point_index += 2;
            }
            PathVerb::Cubic => {
                let cubic = [
                    current,
                    path.points()[point_index],
                    path.points()[point_index + 1],
                    path.points()[point_index + 2],
                ];
                append_softened_cubic(&mut softened, cubic, rotation_between_joins);
                current = cubic[3];
                point_index += 3;
            }
            PathVerb::Close => softened.close(),
        }
    }
    softened
}

fn append_softened_cubic(path: &mut RawPath, cubic: [Vec2D; 4], rotation_between_joins: f32) {
    const CUSP_PADDING: f32 = 1e-2;
    let (roots, are_cusps) = find_cubic_convex_180_chops(cubic);
    let roots = if are_cusps {
        let mut straddles = Vec::with_capacity(roots.len() * 2);
        for (index, root) in roots.iter().copied().enumerate() {
            let min_t = if index == 0 {
                0.0
            } else {
                (roots[index - 1] + root) * 0.5
            };
            let max_t = if index + 1 == roots.len() {
                1.0
            } else {
                (roots[index + 1] + root) * 0.5
            };
            straddles.extend([
                (root - CUSP_PADDING).max(min_t),
                (root + CUSP_PADDING).min(max_t),
            ]);
        }
        straddles
    } else {
        roots
    };
    for (index, segment) in chop_cubic_at_values(cubic, &roots).into_iter().enumerate() {
        if are_cusps && index & 1 == 1 {
            path.line_to(segment[3].x, segment[3].y);
            continue;
        }
        append_cubic_at_uniform_rotation(path, segment, rotation_between_joins);
    }
}

fn append_cubic_at_uniform_rotation(
    path: &mut RawPath,
    cubic: [Vec2D; 4],
    rotation_between_joins: f32,
) {
    let tangents = cubic_tangents(cubic);
    let rotation = angle_between(tangents[0], tangents[1]);
    let chop_count = (rotation / rotation_between_joins) as usize;
    if chop_count == 0 {
        path.cubic_to(
            cubic[1].x, cubic[1].y, cubic[2].x, cubic[2].y, cubic[3].x, cubic[3].y,
        );
        return;
    }

    let mut turn = vector_cross(subtract(cubic[2], cubic[0]), subtract(cubic[3], cubic[1]));
    if turn == 0.0 {
        turn = vector_cross(tangents[0], tangents[1]);
    }
    let signed_rotation = if turn >= 0.0 {
        rotation_between_joins
    } else {
        -rotation_between_joins
    };
    let sin_rotation = signed_rotation.sin();
    let cos_rotation = signed_rotation.cos();
    let c = subtract(cubic[1], cubic[0]);
    let d = subtract(cubic[2], cubic[1]);
    let b = subtract(d, c);
    let e = subtract(cubic[3], cubic[0]);
    // Emscripten lowers this SIMD source expression to a multiply followed by
    // an add. Other source targets contract it according to their platform.
    let a = Vec2D::new(
        source_multiply_add(-3.0, d.x, e.x),
        source_multiply_add(-3.0, d.y, e.y),
    );
    let mut tangent = tangents[0];
    let mut max_t: f32 = 0.0;
    let mut roots = Vec::with_capacity(chop_count);
    for _ in 0..chop_count {
        tangent = Vec2D::new(
            cos_rotation * tangent.x - sin_rotation * tangent.y,
            sin_rotation * tangent.x + cos_rotation * tangent.y,
        );
        let qa = source_multiply_add(a.x, tangent.y, -a.y * tangent.x);
        let qb = source_multiply_add(b.x, tangent.y, -b.y * tangent.x);
        let qc = source_multiply_add(c.x, tangent.y, -c.y * tangent.x);
        let discriminant = source_multiply_add(qb, qb, -qa * qc);
        let q = -qb - discriminant.sqrt().copysign(qb);
        let root = qc / q;
        if root > max_t + 1e-4 && root < 1.0 - 1e-4 {
            max_t = root;
            roots.push(root);
        }
    }
    for segment in chop_cubic_at_values(cubic, &roots) {
        path.cubic_to(
            segment[1].x,
            segment[1].y,
            segment[2].x,
            segment[2].y,
            segment[3].x,
            segment[3].y,
        );
    }
}

fn angle_between(a: Vec2D, b: Vec2D) -> f32 {
    let denominator = (dot(a, a) * dot(b, b)).sqrt();
    let cosine = (dot(a, b) / denominator).clamp(-1.0, 1.0);
    if cosine.is_nan() { 0.0 } else { cosine.acos() }
}

fn feather_max_screen_radius() -> f32 {
    1.0 / (POLAR_PRECISION as f32 * (1.0 - (std::f32::consts::PI / 32.0).cos()))
}

fn stroke_contours(path: &RawPath, contours: &mut Vec<StrokeContour>) -> Option<usize> {
    let contour_count = path.verb_count(PathVerb::Move);
    if contours.capacity() < contour_count {
        contours.reserve(contour_count - contours.len());
    }
    let mut contour_count = 0;
    let mut point_index = 0;
    for verb in path.verbs() {
        match verb {
            PathVerb::Move => {
                let point = path.points()[point_index];
                if contour_count == contours.len() {
                    contours.push(StrokeContour {
                        curves: SmallVec::new(),
                        first: point,
                        current: point,
                        closed: false,
                    });
                } else {
                    let contour = &mut contours[contour_count];
                    contour.curves.clear();
                    contour.first = point;
                    contour.current = point;
                    contour.closed = false;
                }
                contour_count += 1;
                point_index += 1;
            }
            PathVerb::Line => {
                let end = path.points()[point_index];
                let contour = contours.get_mut(contour_count.checked_sub(1)?)?;
                contour.curves.push(StrokeCurve {
                    cubic: line_cubic(contour.current, end),
                    is_line: true,
                });
                contour.current = end;
                point_index += 1;
            }
            PathVerb::Quad => {
                let control = path.points()[point_index];
                let end = path.points()[point_index + 1];
                let contour = contours.get_mut(contour_count.checked_sub(1)?)?;
                contour.curves.push(StrokeCurve {
                    cubic: [
                        contour.current,
                        lerp(contour.current, control, 2.0 / 3.0),
                        lerp(end, control, 2.0 / 3.0),
                        end,
                    ],
                    is_line: false,
                });
                contour.current = end;
                point_index += 2;
            }
            PathVerb::Cubic => {
                let control0 = path.points()[point_index];
                let control1 = path.points()[point_index + 1];
                let end = path.points()[point_index + 2];
                let contour = contours.get_mut(contour_count.checked_sub(1)?)?;
                contour.curves.push(StrokeCurve {
                    cubic: [contour.current, control0, control1, end],
                    is_line: false,
                });
                contour.current = end;
                point_index += 3;
            }
            PathVerb::Close => {
                contours.get_mut(contour_count.checked_sub(1)?)?.closed = true;
            }
        }
    }
    Some(contour_count)
}

pub(crate) fn cubic_tangents(curve: [Vec2D; 4]) -> [Vec2D; 2] {
    let start_control = if !same_point(curve[0], curve[1]) {
        curve[1]
    } else if !same_point(curve[1], curve[2]) {
        curve[2]
    } else {
        curve[3]
    };
    let end_control = if !same_point(curve[3], curve[2]) {
        curve[2]
    } else if !same_point(curve[2], curve[1]) {
        curve[1]
    } else {
        curve[0]
    };
    [
        subtract(start_control, curve[0]),
        subtract(curve[3], end_control),
    ]
}

pub(crate) fn find_cubic_convex_180_chops(points: [Vec2D; 4]) -> (Vec<f32>, bool) {
    const TESS_EPSILON: f32 = 1.0 / 1024.0;
    const MATH_EPSILON: f32 = 1.0 / 4096.0;
    let e01 = subtract(points[1], points[0]);
    let e12 = subtract(points[2], points[1]);
    let e23 = subtract(points[3], points[2]);
    // SIMD computes both product lanes before reducing; do not fuse them.
    let simd_cross = |a: Vec2D, b: Vec2D| a.x * b.y - a.y * b.x;
    let simd_length_squared = |edge: Vec2D| edge.x * edge.x + edge.y * edge.y;
    let mut c01x12 = simd_cross(e01, e12);
    let mut c12x23 = simd_cross(e12, e23);
    let mut c01x23 = simd_cross(e01, e23);
    let e01_is_zero = e01.x == 0.0 && e01.y == 0.0;
    let e23_is_zero = e23.x == 0.0 && e23.y == 0.0;

    // A zero first or last edge leaves only one relevant triangle turn.
    if e01_is_zero {
        c01x12 = c12x23;
        c01x23 = c12x23;
    }
    if e23_is_zero {
        c12x23 = c01x12;
        c01x23 = c01x12;
    }

    // std::min/max keep the first operand on unordered comparisons and ties.
    let cpp_min = |a: f32, b: f32| if b < a { b } else { a };
    let cpp_max = |a: f32, b: f32| if a < b { b } else { a };
    let turn_min = cpp_min(cpp_min(c01x12, c12x23), c01x23);
    let turn_max = cpp_max(cpp_max(c01x12, c12x23), c01x23);
    let max_edge_length_squared = cpp_max(
        cpp_max(simd_length_squared(e01), simd_length_squared(e12)),
        simd_length_squared(e23),
    );
    let turn_threshold = MATH_EPSILON * max_edge_length_squared;

    // Same winding for all edge pairs means convex and less than 180 degrees.
    let is_convex = turn_min > turn_threshold || turn_max < -turn_threshold;
    let is_line = e01_is_zero && e23_is_zero && (e12.x != 0.0 || e12.y != 0.0);
    if is_convex || is_line {
        return (Vec::new(), false);
    }

    let c_vector = subtract(points[1], points[0]);
    let d = subtract(points[2], points[1]);
    let e = subtract(points[3], points[0]);
    let b_vector = subtract(d, c_vector);
    let a_vector = Vec2D::new(-3.0 * d.x + e.x, -3.0 * d.y + e.y);
    let mut a = simd_cross(a_vector, b_vector);
    let b = simd_cross(a_vector, c_vector);
    let mut c = simd_cross(b_vector, c_vector);
    let mut b_over_minus_2 = -0.5 * b;
    let mut discriminant_over_4 = (b_over_minus_2 * b_over_minus_2 - a * c);
    let cusp_threshold = (a * (TESS_EPSILON * 0.5)).powi(2);
    // The source's first two range checks use the unsigned IEEE-bit test
    // `(uint32_t)(root - epsilon) < one_minus_2_epsilon`, which includes the
    // lower endpoint. The final quadratic-root check below is deliberately
    // strict at both endpoints.
    let inside_bit_range =
        |root: f32| (root - TESS_EPSILON).to_bits() < (1.0 - 2.0 * TESS_EPSILON).to_bits();
    if discriminant_over_4 < -cusp_threshold {
        let root = c / b_over_minus_2;
        return (
            inside_bit_range(root).then_some(root).into_iter().collect(),
            false,
        );
    }
    let are_cusps = discriminant_over_4 <= cusp_threshold;
    if are_cusps {
        if a != 0.0 || b_over_minus_2 != 0.0 || c != 0.0 {
            let root = b_over_minus_2 / a;
            if inside_bit_range(root) {
                return (vec![root], true);
            }
            return (Vec::new(), false);
        }
        let base = subtract(points[3], points[0]);
        let ordered = points
            .windows(2)
            .all(|points| dot(points[1], base) > dot(points[0], base));
        if ordered {
            return (Vec::new(), false);
        }
        let tangent0 = if c_vector.x != 0.0 || c_vector.y != 0.0 {
            c_vector
        } else {
            subtract(points[2], points[0])
        };
        a = dot(tangent0, a_vector);
        b_over_minus_2 = -dot(tangent0, b_vector);
        c = dot(tangent0, c_vector);
        discriminant_over_4 = (b_over_minus_2 * b_over_minus_2 - a * c).max(0.0);
    }
    let q = discriminant_over_4.sqrt().copysign(b_over_minus_2) + b_over_minus_2;
    let inside = |root: f32| root > TESS_EPSILON && root < 1.0 - TESS_EPSILON;
    let mut roots = [q / a, c / q]
        .into_iter()
        .filter(|root| inside(*root))
        .collect::<Vec<_>>();
    roots.sort_by(f32::total_cmp);
    roots.dedup_by(|a, b| a.to_bits() == b.to_bits());
    (roots, are_cusps)
}

pub(crate) fn chop_cubic_at_values(curve: [Vec2D; 4], roots: &[f32]) -> Vec<[Vec2D; 4]> {
    let mut result = Vec::with_capacity(roots.len() + 1);
    let mut remaining = curve;
    let mut last_t = 0.0;
    let mut roots = roots.chunks_exact(2);
    for pair in &mut roots {
        let denominator = 1.0 - last_t;
        let t0 = ((pair[0] - last_t) / denominator).clamp(0.0, 1.0);
        let t1 = ((pair[1] - last_t) / denominator).clamp(0.0, 1.0);
        let [first, middle, last] = split_cubic_at_two(remaining, t0, t1);
        result.extend([first, middle]);
        remaining = last;
        last_t = pair[1];
    }
    if let Some(&root) = roots.remainder().first() {
        let local_t = ((root - last_t) / (1.0 - last_t)).clamp(0.0, 1.0);
        let (left, right) = split_cubic(remaining, local_t);
        result.push(left);
        remaining = right;
    }
    result.push(remaining);
    result
}

fn split_cubic_at_two(curve: [Vec2D; 4], t0: f32, t1: f32) -> [[Vec2D; 4]; 3] {
    debug_assert!((0.0..=t1).contains(&t0));
    debug_assert!(t1 <= 1.0);
    if t1 == 1.0 {
        let (first, remaining) = split_cubic(curve, t0);
        return [first, remaining, [curve[3]; 4]];
    }

    let ab0 = lerp(curve[0], curve[1], t0);
    let bc0 = lerp(curve[1], curve[2], t0);
    let cd0 = lerp(curve[2], curve[3], t0);
    let abc0 = lerp(ab0, bc0, t0);
    let bcd0 = lerp(bc0, cd0, t0);
    let split0 = lerp(abc0, bcd0, t0);

    let ab1 = lerp(curve[0], curve[1], t1);
    let bc1 = lerp(curve[1], curve[2], t1);
    let cd1 = lerp(curve[2], curve[3], t1);
    let abc1 = lerp(ab1, bc1, t1);
    let bcd1 = lerp(bc1, cd1, t1);
    let split1 = lerp(abc1, bcd1, t1);

    [
        [curve[0], ab0, abc0, split0],
        [split0, lerp(abc0, bcd0, t1), lerp(abc1, bcd1, t0), split1],
        [split1, bcd1, cd1, curve[3]],
    ]
}

fn chop_cubic_at_cusps(curve: [Vec2D; 4], cusp_roots: &[f32]) -> Vec<[Vec2D; 4]> {
    const EPSILON: f32 = 1.0 / 4096.0;
    let mut straddles = Vec::with_capacity(cusp_roots.len() * 2);
    for (index, &root) in cusp_roots.iter().enumerate() {
        let min_t = if index == 0 {
            0.0
        } else {
            (cusp_roots[index - 1] + root) * 0.5
        };
        let max_t = if index + 1 == cusp_roots.len() {
            1.0
        } else {
            (cusp_roots[index + 1] + root) * 0.5
        };
        straddles.extend([(root - EPSILON).max(min_t), (root + EPSILON).min(max_t)]);
    }
    let mut chopped = chop_cubic_at_values(curve, &straddles);
    for (index, &root) in cusp_roots.iter().enumerate() {
        let cusp = eval_cubic(curve, root);
        let offset = index * 2;
        chopped[offset][3] = cusp;
        chopped[offset + 2][0] = cusp;
    }
    // The odd pieces are only intermediate slivers. Discard them after
    // snapping the surrounding endpoints to the actual cusp positions.
    chopped.into_iter().step_by(2).collect()
}

fn split_cubic(curve: [Vec2D; 4], t: f32) -> ([Vec2D; 4], [Vec2D; 4]) {
    let ab = lerp(curve[0], curve[1], t);
    let bc = lerp(curve[1], curve[2], t);
    let cd = lerp(curve[2], curve[3], t);
    let abc = lerp(ab, bc, t);
    let bcd = lerp(bc, cd, t);
    let split = lerp(abc, bcd, t);
    ([curve[0], ab, abc, split], [split, bcd, cd, curve[3]])
}

pub(crate) fn max_matrix_scale(transform: Mat2D) -> f32 {
    const MATH_EPSILON: f32 = 1.0 / 4096.0;
    let [xx, yx, xy, yy, _, _] = transform.0;
    if xy == 0.0 && yx == 0.0 {
        let x = xx.abs();
        let y = yy.abs();
        return if x < y { y } else { x };
    }
    let a = xx.mul_add(xx, xy * xy);
    let b = xx.mul_add(yx, yy * xy);
    let c = yx.mul_add(yx, yy * yy);
    let b_squared = b * b;
    let result = if b_squared <= MATH_EPSILON * MATH_EPSILON {
        a.max(c)
    } else {
        let a_minus_c = a - c;
        (a + c) * 0.5 + a_minus_c.mul_add(a_minus_c, 4.0 * b_squared).sqrt() * 0.5
    };
    if result.is_finite() {
        result.max(0.0).sqrt()
    } else {
        0.0
    }
}

fn polar_segments_per_radian(radius: f32) -> f32 {
    let cos_theta = 1.0 - (1.0 / POLAR_PRECISION as f32) / radius;
    0.5 / cos_theta.max(-1.0).acos()
}

fn fast_acos(x: f32) -> f32 {
    const A: f32 = -0.939115566365855;
    const B: f32 = 0.9217841528914573;
    const C: f32 = -1.2845906244690837;
    const D: f32 = 0.295624144969963174;
    const PI_OVER_2: f32 = std::f32::consts::FRAC_PI_2;

    let xx = x * x;
    let numer = B * xx + A;
    let denom = xx * (D * xx + C) + 1.0;
    x * (numer / denom) + PI_OVER_2
}

fn round_join_segment_count(incoming: Vec2D, outgoing: Vec2D, per_radian: f32) -> u32 {
    let mut counts = [0];
    count_polar_segments(&[[incoming, outgoing]], per_radian, &mut counts);
    counts[0]
}

#[cfg(test)]
mod fast_acos_tests {
    use super::*;

    #[test]
    fn round_join_segments_follow_cpp_fast_acos_at_threshold_edges() {
        let per_radian = 5.5;
        let cases = [
            (Vec2D::new(0.934_609_65, 0.355_672_72), 2),
            (Vec2D::new(0.614_463_2, 0.788_945_5), 6),
            (Vec2D::new(-0.827_510_06, 0.561_448_9), 15),
        ];

        for (outgoing, expected) in cases {
            assert_eq!(
                round_join_segment_count(Vec2D::new(1.0, 0.0), outgoing, per_radian),
                expected
            );
        }
    }

    #[test]
    fn wave_c4_simd_016_fast_acos() {
        const MAX_ERROR: f32 = 0.016_755_2;
        const MATH_EPSILON: f32 = 1.0 / 4096.0;

        let boundaries = [
            fast_acos(-1.0),
            fast_acos(0.0),
            fast_acos(1.0),
            fast_acos(0.0),
        ];
        assert!(((-1.0_f32).acos() - boundaries[0]).abs() <= MAX_ERROR);
        assert!((0.0_f32.acos() - boundaries[1]).abs() <= MAX_ERROR);
        assert!((1.0_f32.acos() - boundaries[2]).abs() <= MAX_ERROR);

        let mut x = [-0.99_f32, -0.8, -0.4, -0.2, 0.2, 0.4, 0.8, 0.99];
        let mut derivative = [0.0_f32; 8];
        for _ in 0..10 {
            let fast_acos_x = x.map(fast_acos);
            let mut second_derivative = [0.0_f32; 8];
            for lane in 0..8 {
                let xx = x[lane] * x[lane];
                let a = -0.939115566365855_f32;
                let b = 0.9217841528914573_f32;
                let c = -1.2845906244690837_f32;
                let d = 0.295624144969963174_f32;
                let f = (b * xx + a) * x[lane];
                let f_prime = 3.0 * b * xx + a;
                let g = (d * xx + c) * xx + 1.0;
                let g_prime = (4.0 * d * xx + 2.0 * c) * x[lane];
                let gg = g * g;
                let q = (1.0 - xx).sqrt();
                derivative[lane] = (f_prime * g - f * g_prime) / gg + 1.0 / q;
                let f_second = 6.0 * b * x[lane];
                let g_second = 12.0 * d * xx + 2.0 * c;
                second_derivative[lane] = ((f_second * g - f * g_second) * g
                    - (f_prime * g - f * g_prime) * 2.0 * g_prime)
                    / (gg * g)
                    + x[lane] / ((1.0 - xx) * q);

                assert!((x[lane].acos() - fast_acos_x[lane]).abs() <= MAX_ERROR);
            }
            for lane in 0..8 {
                x[lane] = (x[lane] - derivative[lane] / second_derivative[lane]).clamp(-0.99, 0.99);
            }
        }

        for lane in 0..8 {
            assert!(derivative[lane].abs() <= MATH_EPSILON);
        }

        for known_root in [
            -0.983_536_f32,
            -0.867_381,
            -0.410_923,
            0.410_923,
            0.867_381,
            0.983_536,
        ] {
            assert!(
                x.into_iter()
                    .any(|value| (value - known_root).abs() < MATH_EPSILON)
            );
        }
    }
}

fn subtract(a: Vec2D, b: Vec2D) -> Vec2D {
    Vec2D::new(a.x - b.x, a.y - b.y)
}

#[inline]
fn source_multiply_add(a: f32, b: f32, c: f32) -> f32 {
    #[cfg(all(target_arch = "wasm32", feature = "native-webgl2-experimental"))]
    {
        a * b + c
    }
    #[cfg(not(all(target_arch = "wasm32", feature = "native-webgl2-experimental")))]
    {
        a.mul_add(b, c)
    }
}

fn negate(vector: Vec2D) -> Vec2D {
    Vec2D::new(-vector.x, -vector.y)
}

fn scale(vector: Vec2D, amount: f32) -> Vec2D {
    Vec2D::new(vector.x * amount, vector.y * amount)
}

fn dot(a: Vec2D, b: Vec2D) -> f32 {
    a.x.mul_add(b.x, a.y * b.y)
}

fn vector_cross(a: Vec2D, b: Vec2D) -> f32 {
    a.x.mul_add(b.y, -(a.y * b.x))
}

pub(crate) fn path_coarse_area(path: &RawPath) -> f32 {
    let mut area = 0.0;
    let mut contour_start = Vec2D::new(0.0, 0.0);
    let mut last = Vec2D::new(0.0, 0.0);
    let mut point_index = 0;
    for verb in path.verbs() {
        match verb {
            PathVerb::Move => {
                area += coarse_area_cross(last, contour_start);
                contour_start = path.points()[point_index];
                last = contour_start;
                point_index += 1;
            }
            PathVerb::Line => {
                let end = path.points()[point_index];
                area += coarse_area_cross(last, end);
                last = end;
                point_index += 1;
            }
            PathVerb::Quad => {
                let control = path.points()[point_index];
                let end = path.points()[point_index + 1];
                let cubic = [
                    last,
                    lerp(last, control, 2.0 / 3.0),
                    lerp(end, control, 2.0 / 3.0),
                    end,
                ];
                accumulate_coarse_cubic_area(&mut area, &mut last, cubic);
                point_index += 2;
            }
            PathVerb::Cubic => {
                let cubic = [
                    last,
                    path.points()[point_index],
                    path.points()[point_index + 1],
                    path.points()[point_index + 2],
                ];
                accumulate_coarse_cubic_area(&mut area, &mut last, cubic);
                point_index += 3;
            }
            PathVerb::Close => {}
        }
    }
    area += coarse_area_cross(last, contour_start);
    area * 0.5
}

fn accumulate_coarse_cubic_area(area: &mut f32, last: &mut Vec2D, cubic: [Vec2D; 4]) {
    let segment_count = coarse_cubic_segment_count(cubic);
    if segment_count > 1 {
        let reciprocal_segment_count = 1.0 / segment_count as f32;
        let mut low_t = reciprocal_segment_count;
        let mut high_t = 2.0 * reciprocal_segment_count;
        let dt = 2.0 * reciprocal_segment_count;
        let evaluator = CoarseEvalCubic::new(cubic);
        while low_t < 1.0 {
            let low = evaluator.at(low_t);
            *area += coarse_area_cross(*last, low);
            *last = low;

            // C++ evaluates two SIMD lanes at a time. Its second sample is
            // present whenever the first is, including t=1 for even counts.
            let high = evaluator.at(high_t);
            *area += coarse_area_cross(*last, high);
            *last = high;
            low_t += dt;
            high_t += dt;
        }
    }
    *area += coarse_area_cross(*last, cubic[3]);
    *last = cubic[3];
}

struct CoarseEvalCubic {
    a: Vec2D,
    b: Vec2D,
    c: Vec2D,
    d: Vec2D,
}

impl CoarseEvalCubic {
    fn new(points: [Vec2D; 4]) -> Self {
        let c = subtract(points[1], points[0]);
        let delta = subtract(points[2], points[1]);
        let endpoint_delta = subtract(points[3], points[0]);
        let b = scale(subtract(delta, c), 3.0);
        let a = Vec2D::new(
            (-3.0f32).mul_add(delta.x, endpoint_delta.x),
            (-3.0f32).mul_add(delta.y, endpoint_delta.y),
        );
        Self {
            a,
            b,
            c: scale(c, 3.0),
            d: points[0],
        }
    }

    fn at(&self, t: f32) -> Vec2D {
        let x = self.a.x.mul_add(t, self.b.x);
        let x = x.mul_add(t, self.c.x);
        let x = x.mul_add(t, self.d.x);
        let y = self.a.y.mul_add(t, self.b.y);
        let y = y.mul_add(t, self.c.y);
        let y = y.mul_add(t, self.d.y);
        Vec2D::new(x, y)
    }
}

fn coarse_area_cross(a: Vec2D, b: Vec2D) -> f32 {
    a.x.mul_add(b.y, -(a.y * b.x))
}

fn retrofit_cubic_tri_strip(points: &[Vec2D], point_count: usize) -> ([Vec2D; 4], Vec2D) {
    assert!((3..=5).contains(&point_count));
    assert!(points.len() >= point_count);
    (
        [
            points[0],
            points[1],
            points[3.min(point_count - 1)],
            points[2],
        ],
        points[4.min(point_count - 1)],
    )
}

fn coarse_cubic_segment_count(points: [Vec2D; 4]) -> u32 {
    let second_difference = |a: Vec2D, b: Vec2D, c: Vec2D| {
        let x = (-2.0f32).mul_add(b.x, a.x) + c.x;
        let y = (-2.0f32).mul_add(b.y, a.y) + c.y;
        x * x + y * y
    };
    let first_length_squared = second_difference(points[0], points[1], points[2]);
    let second_length_squared = second_difference(points[1], points[2], points[3]);
    let max_length_squared = if first_length_squared < second_length_squared {
        second_length_squared
    } else {
        first_length_squared
    };
    let length_term_squared = (9.0 / 16.0) * (1.0 / 8.0f32).powi(2);
    (max_length_squared * length_term_squared)
        .sqrt()
        .sqrt()
        .ceil()
        .clamp(1.0, 64.0) as u32
}

pub(crate) fn build_interior_tessellation(
    path: &RawPath,
    transform: Mat2D,
    fill_rule: FillRule,
    clockwise_override: bool,
    triangulator: Rc<InnerFanTriangulator>,
    msaa: bool,
) -> Option<InteriorTessellation> {
    #[cfg(test)]
    INTERIOR_TESSELLATION_BUILD_COUNT.with(|count| count.set(count.get() + 1));
    #[derive(Clone, Copy)]
    enum OuterPatch {
        Cubic([Vec2D; 4]),
        TriStrip {
            points: [Vec2D; 5],
            point_count: usize,
        },
    }

    fn subdivision_endpoint(subdivisions: &[[Vec2D; 4]], index: usize) -> Vec2D {
        if index == subdivisions.len() {
            subdivisions.last().unwrap()[3]
        } else {
            subdivisions[index][0]
        }
    }

    fn append_glue_triangle_strips(subdivisions: &[[Vec2D; 4]], patches: &mut Vec<OuterPatch>) {
        let num_subdivisions = subdivisions.len();
        for a in (1..num_subdivisions).step_by(3) {
            let segments_remaining = num_subdivisions - a;
            let b = if segments_remaining == 1 { a } else { a + 1 };
            let mut points = [Vec2D::new(0.0, 0.0); 5];
            let mut point_count = 0;
            for endpoint_index in [
                Some(b),
                Some(b + 1),
                (segments_remaining > 1).then_some(b - 1),
                (segments_remaining > 2).then_some(b + 2),
                Some(0),
            ]
            .into_iter()
            .flatten()
            {
                points[point_count] = subdivision_endpoint(subdivisions, endpoint_index);
                point_count += 1;
            }
            patches.push(OuterPatch::TriStrip {
                points,
                point_count,
            });
        }
    }

    let cubic_contours = interior_cubic_contours(path, msaa);
    if cubic_contours.is_empty() || (!msaa && cubic_contours.iter().all(Vec::is_empty)) {
        return None;
    }
    let mut outer_patch_contours = Vec::with_capacity(cubic_contours.len());
    for curves in &cubic_contours {
        let mut patches = Vec::new();
        for &curve in curves {
            let subdivision_count = outer_cubic_subdivision_count(curve, transform);
            let subdivisions = subdivide_cubic(curve, subdivision_count);
            patches.extend(subdivisions.iter().copied().map(OuterPatch::Cubic));
            append_glue_triangle_strips(&subdivisions, &mut patches);
        }
        outer_patch_contours.push(patches);
    }
    let determinant = mat2d_determinant(transform);
    let coarse_area = path_coarse_area(path);
    let negate_coverage = clockwise_atomic_negate_coverage_from_area(
        coarse_area,
        determinant,
        fill_rule,
        clockwise_override,
    );
    let effective_fill_rule = if clockwise_override {
        FillRule::Clockwise
    } else {
        fill_rule
    };
    let path_fill_rule = effective_fill_rule;
    let triangulator_reverse_triangles = determinant < 0.0;
    let triangulator_negate_winding = triangulator_reverse_triangles != negate_coverage;
    let max_triangle_vertex_count = if msaa {
        0
    } else {
        triangulator.max_vertex_count(path_fill_rule)
    };
    let grout = triangulator.grout_triangles().to_vec();
    let mut interior_strips = Vec::new();
    if msaa {
        triangulator.polys_to_retrofit_cubic_patches(
            path_fill_rule,
            WindingFaces::All,
            &mut |strip: &[Vec2D]| interior_strips.push(strip.to_vec()),
        );
        debug_assert_eq!(
            interior_strips.len(),
            triangulator.retrofit_cubic_patch_count(path_fill_rule)
        );
    }
    let base = OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as i32;
    let outer_patch_count = outer_patch_contours.iter().map(Vec::len).sum::<usize>();
    let patch_count = outer_patch_count + grout.len() + interior_strips.len();
    let half_vertex_count = (patch_count * OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE) as i32;
    // Analytic coverage needs both windings; MSAA stencil coverage must see
    // only one, otherwise mirrored interiors cancel their forward copies.
    let msaa_reverse = msaa
        && msaa_fill_requires_reverse_from_area(
            coarse_area,
            transform,
            if clockwise_override && fill_rule != FillRule::Clockwise {
                FillRule::NonZero
            } else {
                fill_rule
            },
        );
    let direction_count = if msaa { 1 } else { 2 };
    let push_patch = |spans: &mut Vec<TessVertexSpan>, span: TessVertexSpan, offset: i32| {
        let x0 = base + offset;
        let x1 = x0 + OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as i32;
        if !msaa {
            push_double_sided_tessellation_spans(
                spans,
                span,
                x0,
                x1,
                base,
                half_vertex_count,
                negate_coverage,
            );
        } else if msaa_reverse {
            push_reverse_tessellation_spans(spans, span, x0, x1, base, base + half_vertex_count);
        } else {
            push_forward_tessellation_spans(
                spans,
                span.points,
                span.join_tangent,
                x0,
                x1,
                OUTER_CUBIC_PATCH_SEGMENT_SPAN as u32,
                1,
                1, /* bowtieSegmentCount */
                span.contour_id_with_flags,
            );
        }
    };
    let mut spans = Vec::with_capacity(patch_count + 1);
    push_padding_span(&mut spans, 0, base);
    let mut contours = Vec::with_capacity(cubic_contours.len());
    let mut curve_offset = 0i32;
    for (contour_index, patches) in outer_patch_contours.iter().enumerate() {
        let forward_base = if msaa || negate_coverage {
            base
        } else {
            base + half_vertex_count
        };
        contours.push(ContourData::new(
            [0.0, 0.0],
            1,
            if msaa_reverse {
                (base + half_vertex_count - curve_offset - 1) as u32
            } else {
                (forward_base + curve_offset) as u32
            },
        ));
        for patch in patches {
            let (points, join_tangent, flags) = match patch {
                OuterPatch::Cubic(curve) => (
                    *curve,
                    Vec2D::new(0.0, 0.0),
                    CULL_EXCESS_TESSELLATION_SEGMENTS_CONTOUR_FLAG,
                ),
                OuterPatch::TriStrip {
                    points,
                    point_count,
                } => {
                    let (cubic, join_tangent) = retrofit_cubic_tri_strip(points, *point_count);
                    (cubic, join_tangent, RETROFIT_TRI_STRIP_CONTOUR_FLAG)
                }
            };
            let span = TessVertexSpan::without_reflection(
                points.map(|point| [point.x, point.y]),
                [join_tangent.x, join_tangent.y],
                0.0,
                0,
                OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as i32,
                OUTER_CUBIC_PATCH_SEGMENT_SPAN as u32,
                1,
                1, /* bowtieSegmentCount */
                ((contour_index as u32 + 1) & CONTOUR_ID_MASK)
                    | flags
                    | u32::from(negate_coverage) * NEGATE_PATH_FILL_COVERAGE_FLAG,
            );
            push_patch(&mut spans, span, curve_offset);
            curve_offset += OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as i32;
        }
    }
    let grout_contour_id = (cubic_contours.len() as u32) & CONTOUR_ID_MASK;
    for strip in grout
        .iter()
        .map(|triangle| triangle.as_slice())
        .chain(interior_strips.iter().map(Vec::as_slice))
    {
        let (cubic, join_tangent) = retrofit_cubic_tri_strip(strip, strip.len());
        let span = TessVertexSpan::without_reflection(
            cubic.map(|point| [point.x, point.y]),
            [join_tangent.x, join_tangent.y],
            0.0,
            0,
            OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as i32,
            OUTER_CUBIC_PATCH_SEGMENT_SPAN as u32,
            1,
            1, /* bowtieSegmentCount */
            grout_contour_id
                | RETROFIT_TRI_STRIP_CONTOUR_FLAG
                | u32::from(negate_coverage) * NEGATE_PATH_FILL_COVERAGE_FLAG,
        );
        push_patch(&mut spans, span, curve_offset);
        curve_offset += OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as i32;
    }
    push_final_padding(&mut spans, base + half_vertex_count * direction_count);
    Some(InteriorTessellation {
        spans,
        path: PathData::new(transform, 0.0, 0.0),
        contours,
        triangulator,
        path_fill_rule,
        triangulator_reverse_triangles,
        triangulator_negate_winding,
        max_triangle_vertex_count,
        base_instance: 1,
        instance_count: (patch_count * direction_count as usize) as u32,
    })
}

fn outer_cubic_subdivision_count(points: [Vec2D; 4], transform: Mat2D) -> u32 {
    let max_length_squared = max_transformed_cubic_second_difference(points, transform);
    let length_term_squared = (9.0 / 16.0) * (PARAMETRIC_PRECISION as f32).powi(2);
    let wang_segments = (max_length_squared * length_term_squared).sqrt().sqrt();
    (wang_segments / 16.0)
        .ceil()
        .clamp(1.0, MAX_PARAMETRIC_SEGMENTS.div_ceil(16) as f32) as u32
}

fn subdivide_cubic(mut curve: [Vec2D; 4], subdivision_count: u32) -> Vec<[Vec2D; 4]> {
    let mut result = Vec::with_capacity(subdivision_count as usize);
    let mut remaining = subdivision_count;
    while remaining >= 3 {
        let t0 = 1.0 / remaining as f32;
        let t1 = 2.0 / remaining as f32;
        let ab0 = lerp(curve[0], curve[1], t0);
        let bc0 = lerp(curve[1], curve[2], t0);
        let cd0 = lerp(curve[2], curve[3], t0);
        let abc0 = lerp(ab0, bc0, t0);
        let bcd0 = lerp(bc0, cd0, t0);
        let split0 = lerp(abc0, bcd0, t0);
        let ab1 = lerp(curve[0], curve[1], t1);
        let bc1 = lerp(curve[1], curve[2], t1);
        let cd1 = lerp(curve[2], curve[3], t1);
        let abc1 = lerp(ab1, bc1, t1);
        let bcd1 = lerp(bc1, cd1, t1);
        let split1 = lerp(abc1, bcd1, t1);
        result.push([curve[0], ab0, abc0, split0]);
        result.push([split0, lerp(abc0, bcd0, t1), lerp(abc1, bcd1, t0), split1]);
        curve = [split1, bcd1, cd1, curve[3]];
        remaining -= 2;
    }
    if remaining == 2 {
        let ab = lerp(curve[0], curve[1], 0.5);
        let bc = lerp(curve[1], curve[2], 0.5);
        let cd = lerp(curve[2], curve[3], 0.5);
        let abc = lerp(ab, bc, 0.5);
        let bcd = lerp(bc, cd, 0.5);
        let split = lerp(abc, bcd, 0.5);
        result.push([curve[0], ab, abc, split]);
        curve = [split, bcd, cd, curve[3]];
    }
    result.push(curve);
    result
}

impl FillTessellation {
    pub(crate) fn make_double_sided(&mut self) {
        self.make_double_sided_with_direction(false);
    }

    pub(crate) fn make_double_sided_with_direction(&mut self, forward_then_reverse: bool) {
        let base = self.base_instance * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        let half_vertex_count = self.instance_count * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        let mut geometry_spans = Vec::with_capacity(self.spans.len());
        let mut previous_logical_x0 = None;
        for mut span in self
            .spans
            .iter()
            .copied()
            .filter(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
        {
            let (x0, x1) = span.x_range();
            let logical_x0 = span.y as i32 * TESS_TEXTURE_WIDTH + x0;
            if previous_logical_x0 == Some(logical_x0) {
                continue;
            }
            previous_logical_x0 = Some(logical_x0);
            if forward_then_reverse {
                span.contour_id_with_flags |= NEGATE_PATH_FILL_COVERAGE_FLAG;
            }
            push_double_sided_tessellation_spans(
                &mut geometry_spans,
                span,
                logical_x0,
                logical_x0 + x1 - x0,
                base as i32,
                half_vertex_count as i32,
                forward_then_reverse,
            );
        }
        if !forward_then_reverse {
            for contour in &mut self.contours {
                contour.vertex_index0 += half_vertex_count;
            }
        }
        self.instance_count *= 2;
        let location =
            (self.base_instance + self.instance_count) * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        let mut ordered_spans = Vec::with_capacity(geometry_spans.len() + 3);
        push_padding_span(&mut ordered_spans, 0, base as i32);
        push_midpoint_tail_padding(&mut ordered_spans, location as i32);
        ordered_spans.extend(geometry_spans);
        self.spans = ordered_spans;
    }

    fn make_single_sided_reverse(&mut self, negate_coverage: bool) {
        let base = self.base_instance * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        let vertex_count = self.instance_count * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        let end = base + vertex_count;
        let mut geometry_spans = Vec::with_capacity(self.spans.len());
        let mut previous_logical_x0 = None;
        for mut span in self
            .spans
            .iter()
            .copied()
            .filter(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
        {
            let (x0, x1) = span.x_range();
            let logical_x0 = span.y as i32 * TESS_TEXTURE_WIDTH + x0;
            if previous_logical_x0 == Some(logical_x0) {
                continue;
            }
            previous_logical_x0 = Some(logical_x0);
            if negate_coverage {
                span.contour_id_with_flags |= NEGATE_PATH_FILL_COVERAGE_FLAG;
            }
            push_reverse_tessellation_spans(
                &mut geometry_spans,
                span,
                logical_x0,
                logical_x0 + x1 - x0,
                base as i32,
                end as i32,
            );
        }
        for contour in &mut self.contours {
            contour.vertex_index0 = base + end - contour.vertex_index0 - 1;
        }
        let mut ordered_spans = Vec::with_capacity(geometry_spans.len() + 3);
        push_padding_span(&mut ordered_spans, 0, base as i32);
        push_midpoint_tail_padding(&mut ordered_spans, end as i32);
        ordered_spans.extend(geometry_spans);
        self.spans = ordered_spans;
    }
}

pub(crate) fn clockwise_atomic_negate_coverage(
    path: &RawPath,
    transform: Mat2D,
    fill_rule: FillRule,
    clockwise_override: bool,
) -> bool {
    let determinant = mat2d_determinant(transform);
    let coarse_area = path_coarse_area(path);
    clockwise_atomic_negate_coverage_from_area(
        coarse_area,
        determinant,
        fill_rule,
        clockwise_override,
    )
}

#[cfg(test)]
pub(crate) fn msaa_fill_requires_reverse(
    path: &RawPath,
    transform: Mat2D,
    fill_rule: FillRule,
) -> bool {
    msaa_fill_requires_reverse_from_area(path_coarse_area(path), transform, fill_rule)
}

pub(crate) fn msaa_fill_requires_reverse_from_area(
    coarse_area: f32,
    transform: Mat2D,
    fill_rule: FillRule,
) -> bool {
    let determinant = mat2d_determinant(transform);
    match fill_rule {
        FillRule::EvenOdd => false,
        FillRule::Clockwise => determinant < 0.0,
        FillRule::NonZero => coarse_area * determinant < 0.0,
    }
}

pub(crate) fn clockwise_atomic_negate_coverage_from_area(
    coarse_area: f32,
    determinant: f32,
    fill_rule: FillRule,
    clockwise_override: bool,
) -> bool {
    if fill_rule == FillRule::Clockwise {
        determinant < 0.0
    } else {
        clockwise_override && coarse_area * determinant < 0.0
    }
}

fn push_double_sided_tessellation_spans(
    spans: &mut Vec<TessVertexSpan>,
    mut span: TessVertexSpan,
    logical_x0: i32,
    logical_x1: i32,
    base: i32,
    half_vertex_count: i32,
    forward_then_reverse: bool,
) {
    let offset = logical_x0 - base;
    let vertex_count = logical_x1 - logical_x0;
    let (forward_location, reflection_location) = if forward_then_reverse {
        (base + offset, base + half_vertex_count * 2 - offset)
    } else {
        (
            base + half_vertex_count + offset,
            base + half_vertex_count - offset,
        )
    };
    let mut y = forward_location / TESS_TEXTURE_WIDTH;
    let mut x0 = forward_location % TESS_TEXTURE_WIDTH;
    let mut x1 = x0 + vertex_count;
    let mut reflection_y = ((reflection_location - 1) / TESS_TEXTURE_WIDTH) as u32;
    let mut reflection_x0 = (reflection_location - 1) % TESS_TEXTURE_WIDTH + 1;
    let mut reflection_x1 = reflection_x0 - vertex_count;

    loop {
        span.y = y as f32;
        span.set_ranges(x0, x1, reflection_x0, reflection_x1, reflection_y as f32);
        spans.push(span);
        if x1 <= TESS_TEXTURE_WIDTH && reflection_x1 >= 0 {
            break;
        }
        y += 1;
        x0 -= TESS_TEXTURE_WIDTH;
        x1 -= TESS_TEXTURE_WIDTH;
        reflection_y = reflection_y.wrapping_sub(1);
        reflection_x0 += TESS_TEXTURE_WIDTH;
        reflection_x1 += TESS_TEXTURE_WIDTH;
    }
}

fn push_reverse_tessellation_spans(
    spans: &mut Vec<TessVertexSpan>,
    mut span: TessVertexSpan,
    logical_x0: i32,
    logical_x1: i32,
    base: i32,
    end: i32,
) {
    let vertex_count = logical_x1 - logical_x0;
    let reverse_location = end - (logical_x0 - base);
    let mut y = ((reverse_location - 1) / TESS_TEXTURE_WIDTH) as u32;
    let mut x0 = (reverse_location - 1) % TESS_TEXTURE_WIDTH + 1;
    let mut x1 = x0 - vertex_count;
    loop {
        span.y = y as f32;
        span.set_ranges(x0, x1, -1, -1, f32::NAN);
        spans.push(span);
        if x1 >= 0 {
            break;
        }
        y = y.wrapping_sub(1);
        x0 += TESS_TEXTURE_WIDTH;
        x1 += TESS_TEXTURE_WIDTH;
    }
}

pub(crate) fn build_fill_tessellation(
    path: &RawPath,
    transform: Mat2D,
) -> Option<FillTessellation> {
    #[cfg(test)]
    FILL_TESSELLATION_BUILD_COUNT.with(|count| count.set(count.get() + 1));
    let contours = fill_cubic_contours(path);
    if contours.is_empty() {
        return None;
    }
    let cubics: Vec<_> = contours
        .iter()
        .flat_map(|c| c.iter())
        .filter(|c| !c.is_line)
        .map(|c| c.cubic)
        .collect();
    let mut batch = cubic_batch::CubicBatch::default();
    batch.resize(cubics.len(), cubics.len(), false);
    for (i, c) in cubics.iter().copied().enumerate() {
        batch.set_cubic(i, c);
    }
    if let Some(last) = cubics.last() {
        for i in cubics.len()..cubics.len().next_multiple_of(4) {
            batch.set_cubic(i, *last);
        }
    }
    let mut counts = vec![0; cubics.len().next_multiple_of(4)];
    process_pieces(
        &batch,
        cubics.len(),
        PARAMETRIC_PRECISION as f32,
        transform,
        &mut counts,
    );
    let mut cubic_index = 0;
    let mut spans = Vec::new();
    let mut location = MIDPOINT_FAN_PATCH_SEGMENT_SPAN as i32;
    push_padding_span(&mut spans, 0, location);
    let base_instance = location as u32 / MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
    let mut contour_data = Vec::with_capacity(contours.len());
    let path_start = location;
    for (index, curves) in contours.iter().enumerate() {
        let vertex_index0 = location as u32;
        let midpoint = contour_midpoint(curves);
        contour_data.push(ContourData::new([midpoint.x, midpoint.y], 0, vertex_index0));
        let segment_counts = curves
            .iter()
            .map(|curve| {
                // C++ PathDraw counts every line as exactly two tessellation vertices.
                if curve.is_line {
                    1
                } else {
                    let count = counts[cubic_index];
                    cubic_index += 1;
                    count
                }
            })
            .collect::<Vec<_>>();
        let raw_vertex_count = segment_counts.iter().sum::<u32>() + curves.len() as u32;
        let padding = align_up(
            raw_vertex_count as i32,
            MIDPOINT_FAN_PATCH_SEGMENT_SPAN as i32,
        ) - raw_vertex_count as i32;
        for (curve_index, (curve, segments)) in
            curves.iter().zip(segment_counts.into_iter()).enumerate()
        {
            let x0 = location;
            location += segments as i32 + 1 + i32::from(curve_index == 0) * padding;
            push_forward_tessellation_spans(
                &mut spans,
                curve.cubic.map(|point| [point.x, point.y]),
                if curve.is_line {
                    [0.0, 1.0]
                } else {
                    [0.0, 0.0]
                },
                x0,
                location,
                segments,
                1,
                1,
                (index as u32 + 1) & CONTOUR_ID_MASK,
            );
        }
    }
    // C++ LogicalFlush writes every padding span before PathDraw geometry.
    let geometry_spans = spans.split_off(1);
    push_midpoint_tail_padding(&mut spans, location);
    spans.extend(geometry_spans);
    Some(FillTessellation {
        spans,
        path: PathData::new(transform, 0.0, 0.0),
        contours: contour_data,
        base_instance,
        instance_count: (location - path_start) as u32 / MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32,
    })
}

#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct StrokePreparationStats {
    pub builds: usize,
    pub contours: usize,
    pub inline_one_curve_contours: usize,
    pub spilled_curve_contours: usize,
    pub contour_capacity_growths: usize,
    pub prepared_capacity_growths: usize,
    pub pending_capacity_growths: usize,
}

#[cfg(test)]
thread_local! {
    static FILL_TESSELLATION_BUILD_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FILL_TESSELLATION_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static INTERIOR_TESSELLATION_BUILD_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static INTERIOR_TESSELLATION_CLONE_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static FEATHER_TESSELLATION_BUILD_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static INTERIOR_TRIANGLE_VISIT_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_feather_tessellation_build_count() {
    FEATHER_TESSELLATION_BUILD_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn feather_tessellation_build_count() -> usize {
    FEATHER_TESSELLATION_BUILD_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_fill_tessellation_build_count() {
    FILL_TESSELLATION_BUILD_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn fill_tessellation_build_count() -> usize {
    FILL_TESSELLATION_BUILD_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_fill_tessellation_clone_count() {
    FILL_TESSELLATION_CLONE_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn fill_tessellation_clone_count() -> usize {
    FILL_TESSELLATION_CLONE_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_interior_tessellation_build_count() {
    INTERIOR_TESSELLATION_BUILD_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn interior_tessellation_build_count() -> usize {
    INTERIOR_TESSELLATION_BUILD_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_interior_tessellation_clone_count() {
    INTERIOR_TESSELLATION_CLONE_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn interior_tessellation_clone_count() -> usize {
    INTERIOR_TESSELLATION_CLONE_COUNT.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(crate) fn reset_interior_triangle_visit_count() {
    INTERIOR_TRIANGLE_VISIT_COUNT.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn interior_triangle_visit_count() -> usize {
    INTERIOR_TRIANGLE_VISIT_COUNT.with(std::cell::Cell::get)
}

fn fill_cubic_contours(path: &RawPath) -> Vec<Vec<StrokeCurve>> {
    let mut result = Vec::new();
    let mut curves = Vec::new();
    let mut first = None;
    let mut current = None;
    let mut point_index = 0;
    let finish = |result: &mut Vec<Vec<StrokeCurve>>,
                  curves: &mut Vec<StrokeCurve>,
                  first: &mut Option<Vec2D>,
                  current: &mut Option<Vec2D>| {
        if let (Some(start), Some(end)) = (*first, *current) {
            if !points_equal(start, end) {
                curves.push(StrokeCurve {
                    cubic: line_cubic(end, start),
                    is_line: true,
                });
            }
        }
        if !curves.is_empty() {
            result.push(std::mem::take(curves));
        }
        *first = None;
        *current = None;
    };
    for verb in path.verbs() {
        match verb {
            PathVerb::Move => {
                finish(&mut result, &mut curves, &mut first, &mut current);
                let point = path.points()[point_index];
                point_index += 1;
                first = Some(point);
                current = Some(point);
            }
            PathVerb::Line => {
                let end = path.points()[point_index];
                point_index += 1;
                if let Some(start) = current {
                    if !points_equal(start, end) {
                        curves.push(StrokeCurve {
                            cubic: line_cubic(start, end),
                            is_line: true,
                        });
                    }
                }
                current = Some(end);
            }
            PathVerb::Quad => {
                let control = path.points()[point_index];
                let end = path.points()[point_index + 1];
                point_index += 2;
                if let Some(start) = current {
                    curves.push(StrokeCurve {
                        cubic: [
                            start,
                            lerp(start, control, 2.0 / 3.0),
                            lerp(end, control, 2.0 / 3.0),
                            end,
                        ],
                        is_line: false,
                    });
                }
                current = Some(end);
            }
            PathVerb::Cubic => {
                let control0 = path.points()[point_index];
                let control1 = path.points()[point_index + 1];
                let end = path.points()[point_index + 2];
                point_index += 3;
                if let Some(start) = current {
                    curves.push(StrokeCurve {
                        cubic: [start, control0, control1, end],
                        is_line: false,
                    });
                }
                current = Some(end);
            }
            PathVerb::Close => {
                if let (Some(start), Some(end)) = (first, current) {
                    if !points_equal(start, end) {
                        curves.push(StrokeCurve {
                            cubic: line_cubic(end, start),
                            is_line: true,
                        });
                    }
                    current = Some(start);
                }
            }
        }
    }
    finish(&mut result, &mut curves, &mut first, &mut current);
    result
}

fn interior_cubic_contours(path: &RawPath, skip_flat_outer_cubics: bool) -> Vec<Vec<[Vec2D; 4]>> {
    let mut contours = Vec::new();
    let mut curves = Vec::new();
    let mut first: Option<Vec2D> = None;
    let mut current: Option<Vec2D> = None;
    let mut point_index = 0;
    for verb in path.verbs() {
        match verb {
            PathVerb::Move => {
                // iterateInteriorTriangulation closes the previous contour at
                // the next move using the source's numeric `!=` comparison.
                // This is deliberately not same_point(): -0 compares equal
                // to 0 and NaN compares unequal, as in C++.
                if let (Some(start), Some(end)) = (first, current) {
                    if !skip_flat_outer_cubics && (end.x != start.x || end.y != start.y) {
                        curves.push(line_cubic(end, start));
                    }
                }
                if first.is_some() {
                    contours.push(std::mem::take(&mut curves));
                }
                let point = path.points()[point_index];
                point_index += 1;
                first = Some(point);
                current = Some(point);
            }
            PathVerb::Line => {
                let end = path.points()[point_index];
                point_index += 1;
                if let Some(start) = current.filter(|_| !skip_flat_outer_cubics) {
                    curves.push(line_cubic(start, end));
                }
                current = Some(end);
            }
            PathVerb::Quad => {
                let control = path.points()[point_index];
                let end = path.points()[point_index + 1];
                point_index += 2;
                if let Some(start) = current {
                    curves.push([
                        start,
                        lerp(start, control, 2.0 / 3.0),
                        lerp(end, control, 2.0 / 3.0),
                        end,
                    ]);
                }
                current = Some(end);
            }
            PathVerb::Cubic => {
                let control0 = path.points()[point_index];
                let control1 = path.points()[point_index + 1];
                let end = path.points()[point_index + 2];
                point_index += 3;
                if let Some(start) = current {
                    curves.push([start, control0, control1, end]);
                }
                current = Some(end);
            }
            PathVerb::Close => {
                // The source iterator handles closure at the next move or
                // after the loop; `close` itself does not emit a segment.
            }
        }
    }
    if let (Some(start), Some(end)) = (first, current) {
        if !skip_flat_outer_cubics && (end.x != start.x || end.y != start.y) {
            curves.push(line_cubic(end, start));
        }
    }
    if first.is_some() {
        contours.push(curves);
    }
    contours
}

fn line_cubic(start: Vec2D, end: Vec2D) -> [Vec2D; 4] {
    let mix_one_third = |a: Vec2D, b: Vec2D| {
        let t = 1.0 / 3.0;
        Vec2D::new(
            source_multiply_add(b.x - a.x, t, a.x),
            source_multiply_add(b.y - a.y, t, a.y),
        )
    };
    [
        start,
        mix_one_third(start, end),
        mix_one_third(end, start),
        end,
    ]
}

fn contour_midpoint(curves: &[StrokeCurve]) -> Vec2D {
    let mut sum = Vec2D::new(0.0, 0.0);
    for curve in curves {
        sum.x += curve.cubic[3].x;
        sum.y += curve.cubic[3].y;
    }
    let scale = 1.0 / curves.len() as f32;
    Vec2D::new(sum.x * scale, sum.y * scale)
}

fn push_padding_span(spans: &mut Vec<TessVertexSpan>, x0: i32, x1: i32) {
    spans.push(TessVertexSpan::without_reflection(
        [[0.0; 2]; 4],
        [0.0; 2],
        0.0,
        x0,
        x1,
        0,
        0,
        1,
        0,
    ));
}

fn push_final_padding(spans: &mut Vec<TessVertexSpan>, location: i32) {
    push_forward_tessellation_spans(
        spans,
        [[0.0; 2]; 4],
        [0.0; 2],
        location,
        location + 1,
        0,
        0,
        1,
        0,
    );
}

fn push_midpoint_tail_padding(spans: &mut Vec<TessVertexSpan>, location: i32) {
    let outer_curve_start = align_up(location, OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as i32);
    if outer_curve_start != location {
        push_forward_tessellation_spans(
            spans,
            [[0.0; 2]; 4],
            [0.0; 2],
            location,
            outer_curve_start,
            0,
            0,
            1,
            0,
        );
    }
    push_final_padding(spans, outer_curve_start);
}

#[allow(clippy::too_many_arguments)]
fn push_forward_tessellation_spans(
    spans: &mut Vec<TessVertexSpan>,
    points: [[f32; 2]; 4],
    join_tangent: [f32; 2],
    logical_x0: i32,
    logical_x1: i32,
    parametric_segments: u32,
    polar_segments: u32,
    join_segments: u32,
    contour_id_with_flags: u32,
) {
    let mut y = logical_x0 / TESS_TEXTURE_WIDTH;
    let mut x0 = logical_x0 % TESS_TEXTURE_WIDTH;
    let mut x1 = x0 + logical_x1 - logical_x0;
    loop {
        spans.push(TessVertexSpan::without_reflection(
            points,
            join_tangent,
            y as f32,
            x0,
            x1,
            parametric_segments,
            polar_segments,
            join_segments,
            contour_id_with_flags,
        ));
        if x1 <= TESS_TEXTURE_WIDTH {
            break;
        }
        y += 1;
        x0 -= TESS_TEXTURE_WIDTH;
        x1 -= TESS_TEXTURE_WIDTH;
    }
}

#[cfg(test)]
pub(crate) fn tessellation_texture_height(spans: &[TessVertexSpan]) -> u32 {
    spans.iter().map(|span| span.y as u32).max().unwrap_or(0) + 1
}

fn align_up(value: i32, alignment: i32) -> i32 {
    ((value + alignment - 1) / alignment) * alignment
}

#[cfg(test)]
pub(crate) fn flatten_path(path: &RawPath, transform: Mat2D) -> Vec<Contour> {
    let mut contours = Vec::new();
    let mut contour = None::<Contour>;
    let mut point_index = 0;

    for verb in path.verbs() {
        match verb {
            PathVerb::Move => {
                finish_contour(&mut contours, contour.take());
                let point = path.points()[point_index];
                point_index += 1;
                contour = Some(Contour {
                    points: vec![transform.transform_point(point)],
                    closed: false,
                });
            }
            PathVerb::Line => {
                let point = path.points()[point_index];
                point_index += 1;
                ensure_contour(&mut contour)
                    .points
                    .push(transform.transform_point(point));
            }
            PathVerb::Quad => {
                let control = path.points()[point_index];
                let end = path.points()[point_index + 1];
                point_index += 2;
                let contour = ensure_contour(&mut contour);
                let start = contour
                    .points
                    .last()
                    .copied()
                    .unwrap_or(Vec2D::new(0.0, 0.0));
                let control = transform.transform_point(control);
                let end = transform.transform_point(end);
                let cubic = [
                    start,
                    lerp(start, control, 2.0 / 3.0),
                    lerp(end, control, 2.0 / 3.0),
                    end,
                ];
                append_cubic(contour, cubic);
            }
            PathVerb::Cubic => {
                let control0 = path.points()[point_index];
                let control1 = path.points()[point_index + 1];
                let end = path.points()[point_index + 2];
                point_index += 3;
                let contour = ensure_contour(&mut contour);
                let start = contour
                    .points
                    .last()
                    .copied()
                    .unwrap_or(Vec2D::new(0.0, 0.0));
                append_cubic(
                    contour,
                    [
                        start,
                        transform.transform_point(control0),
                        transform.transform_point(control1),
                        transform.transform_point(end),
                    ],
                );
            }
            PathVerb::Close => {
                if let Some(contour) = contour.as_mut() {
                    contour.closed = true;
                }
            }
        }
    }
    finish_contour(&mut contours, contour);
    contours
}

#[cfg(test)]
fn ensure_contour(contour: &mut Option<Contour>) -> &mut Contour {
    contour.get_or_insert_with(|| Contour {
        points: vec![Vec2D::new(0.0, 0.0)],
        closed: false,
    })
}

#[cfg(test)]
fn finish_contour(contours: &mut Vec<Contour>, contour: Option<Contour>) {
    if let Some(mut contour) = contour {
        contour.points.dedup_by(|a, b| same_point(*a, *b));
        if contour.closed
            && contour.points.len() > 1
            && same_point(contour.points[0], *contour.points.last().unwrap())
        {
            contour.points.pop();
        }
        if contour.points.len() >= 2 {
            contours.push(contour);
        }
    }
}

fn same_point(a: Vec2D, b: Vec2D) -> bool {
    a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits()
}

fn points_equal(a: Vec2D, b: Vec2D) -> bool {
    a.x == b.x && a.y == b.y
}

#[cfg(test)]
fn append_cubic(contour: &mut Contour, cubic: [Vec2D; 4]) {
    let segment_count = cubic_segment_count(cubic);
    for segment in 1..=segment_count {
        contour
            .points
            .push(eval_cubic(cubic, segment as f32 / segment_count as f32));
    }
}

#[cfg(test)]
pub(crate) fn cubic_segment_count(points: [Vec2D; 4]) -> u32 {
    cubic_segment_count_with_precision(points, PARAMETRIC_PRECISION as f32)
}

#[cfg(test)]
fn cubic_segment_count_with_precision(points: [Vec2D; 4], precision: f32) -> u32 {
    cubic_segment_count_with_precision_and_transform(points, precision, Mat2D::IDENTITY)
}

fn cubic_segment_count_with_precision_and_transform(
    points: [Vec2D; 4],
    precision: f32,
    transform: Mat2D,
) -> u32 {
    cubic_segment_counts4([points; 4], precision, transform)[0]
}

fn max_transformed_cubic_second_difference(points: [Vec2D; 4], transform: Mat2D) -> f32 {
    let [xx, yx, xy, yy, _, _] = transform.0;
    let transformed_second_difference = |a: Vec2D, b: Vec2D, c: Vec2D| {
        let x = (-2.0f32).mul_add(b.x, a.x) + c.x;
        let y = (-2.0f32).mul_add(b.y, a.y) + c.y;
        let transformed_x = xx.mul_add(x, xy * y);
        let transformed_y = yy.mul_add(y, yx * x);
        let squared_x = transformed_x * transformed_x;
        let squared_y = transformed_y * transformed_y;
        squared_x + squared_y
    };
    let first = transformed_second_difference(points[0], points[1], points[2]);
    let second = transformed_second_difference(points[1], points[2], points[3]);
    if first < second { second } else { first }
}

#[cfg(test)]
pub(crate) fn triangulate_contour(points: &[Vec2D]) -> Option<Vec<u32>> {
    if points.len() < 3 {
        return None;
    }
    let mut remaining = (0..points.len()).collect::<Vec<_>>();
    let winding = signed_area(points).signum();
    if winding == 0.0 {
        return None;
    }
    let mut indices = Vec::with_capacity((points.len() - 2) * 3);
    while remaining.len() > 3 {
        let mut ear = None;
        for current in 0..remaining.len() {
            let previous = remaining[(current + remaining.len() - 1) % remaining.len()];
            let vertex = remaining[current];
            let next = remaining[(current + 1) % remaining.len()];
            if cross(points[previous], points[vertex], points[next]) * winding <= 0.0 {
                continue;
            }
            if remaining.iter().copied().any(|candidate| {
                candidate != previous
                    && candidate != vertex
                    && candidate != next
                    && point_in_triangle(
                        points[candidate],
                        points[previous],
                        points[vertex],
                        points[next],
                        winding,
                    )
            }) {
                continue;
            }
            ear = Some((current, previous, vertex, next));
            break;
        }
        let (current, previous, vertex, next) = ear?;
        indices.extend([previous as u32, vertex as u32, next as u32]);
        remaining.remove(current);
    }
    indices.extend([
        remaining[0] as u32,
        remaining[1] as u32,
        remaining[2] as u32,
    ]);
    Some(indices)
}

#[cfg(test)]
fn signed_area(points: &[Vec2D]) -> f32 {
    points
        .iter()
        .zip(points.iter().cycle().skip(1))
        .map(|(a, b)| a.x * b.y - b.x * a.y)
        .sum::<f32>()
        * 0.5
}

#[cfg(test)]
fn cross(a: Vec2D, b: Vec2D, c: Vec2D) -> f32 {
    (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x)
}

#[cfg(test)]
fn point_in_triangle(point: Vec2D, a: Vec2D, b: Vec2D, c: Vec2D, winding: f32) -> bool {
    cross(a, b, point) * winding >= 0.0
        && cross(b, c, point) * winding >= 0.0
        && cross(c, a, point) * winding >= 0.0
}

#[cfg(test)]
#[path = "draw/upstream_bezier_utils_tests.rs"]
mod upstream_bezier_utils_tests;

fn eval_cubic(points: [Vec2D; 4], t: f32) -> Vec2D {
    let ab = lerp(points[0], points[1], t);
    let bc = lerp(points[1], points[2], t);
    let cd = lerp(points[2], points[3], t);
    let abc = lerp(ab, bc, t);
    let bcd = lerp(bc, cd, t);
    lerp(abc, bcd, t)
}

fn lerp(a: Vec2D, b: Vec2D, t: f32) -> Vec2D {
    Vec2D::new(
        source_multiply_add(b.x - a.x, t, a.x),
        source_multiply_add(b.y - a.y, t, a.y),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_test_interior(
        path: &RawPath,
        transform: Mat2D,
        fill_rule: FillRule,
        clockwise_override: bool,
    ) -> Option<InteriorTessellation> {
        let triangulator = Rc::new(InnerFanTriangulator::new(path, path.bounds()?));
        build_interior_tessellation(
            path,
            transform,
            fill_rule,
            clockwise_override,
            triangulator,
            false,
        )
    }

    fn determinant_cancellation_matrix() -> Mat2D {
        Mat2D([
            f32::from_bits(0x26cd_29b3),
            f32::from_bits(0x2533_fdc2),
            f32::from_bits(0xd01a_d4bb),
            f32::from_bits(0xce87_d5a9),
            0.0,
            0.0,
        ])
    }

    #[test]
    fn msaa_interior_uses_retrofit_patches_without_straight_edge_or_triangle_buffer_draws() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(400.0, 0.0);
        path.line_to(400.0, 400.0);
        path.line_to(0.0, 400.0);
        path.close();
        let triangulator = Rc::new(InnerFanTriangulator::new(&path, path.bounds().unwrap()));
        let patch_count = triangulator.retrofit_cubic_patch_count(FillRule::NonZero);
        let tessellation = build_interior_tessellation(
            &path,
            Mat2D::IDENTITY,
            FillRule::NonZero,
            false,
            triangulator,
            true,
        )
        .unwrap();
        assert!(patch_count > 0);
        assert_eq!(tessellation.max_triangle_vertex_count, 0);
        // MSAA stencil winding must see each interior once, not a forward
        // triangle and its mirrored copy cancelling each other.
        assert_eq!(tessellation.instance_count as usize, patch_count);
        assert_eq!(tessellation.contours.len(), 1);
        assert!(interior_cubic_contours(&path, true)[0].is_empty());
    }

    #[test]
    fn msaa_interior_emits_one_winding_for_reflected_and_reversed_paths() {
        for reversed in [false, true] {
            let mut path = RawPath::new();
            path.move_to(0.0, 0.0);
            for (x, y) in if reversed {
                [(0.0, 400.0), (400.0, 400.0), (400.0, 0.0)]
            } else {
                [(400.0, 0.0), (400.0, 400.0), (0.0, 400.0)]
            } {
                path.line_to(x, y);
            }
            path.close();
            for reflected in [false, true] {
                let transform =
                    Mat2D([if reflected { -1.0 } else { 1.0 }, 0.0, 0.0, 1.0, 0.0, 0.0]);
                for fill_rule in [FillRule::NonZero, FillRule::EvenOdd] {
                    let triangulator =
                        Rc::new(InnerFanTriangulator::new(&path, path.bounds().unwrap()));
                    let tessellation = build_interior_tessellation(
                        &path,
                        transform,
                        fill_rule,
                        false,
                        triangulator,
                        true,
                    )
                    .unwrap();
                    let geometry: Vec<_> = tessellation
                        .spans
                        .iter()
                        .filter(|span| {
                            span.contour_id_with_flags & RETROFIT_TRI_STRIP_CONTOUR_FLAG != 0
                        })
                        .collect();
                    assert!(!geometry.is_empty());
                    let reverse = fill_rule == FillRule::NonZero && (reversed != reflected);
                    for span in geometry {
                        assert!(
                            span.reflection_y.is_nan(),
                            "MSAA must not emit mirrored coverage"
                        );
                        let (start, end) = span.x_range();
                        assert_eq!(start > end, reverse);
                    }
                }
            }
        }
    }

    #[test]
    fn winding_consumers_preserve_pinned_contracted_determinant_control() {
        let transform = determinant_cancellation_matrix();
        assert_eq!(mat2d_determinant(transform).to_bits(), 0xa7ee_c560);
        assert_eq!(
            feather_atlas_fill_direction(transform, FillRule::Clockwise, false),
            FeatherFillDirection::Reverse,
        );

        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(1.0, 0.0);
        path.line_to(1.0, 1.0);
        path.close();
        assert!(clockwise_atomic_negate_coverage(
            &path,
            transform,
            FillRule::Clockwise,
            false,
        ));
    }

    #[test]
    fn feather_consumers_use_pinned_find_max_scale_bits() {
        let transform = Mat2D([
            f32::from_bits(0xc32d_8148),
            f32::from_bits(0xc2d1_a0c5),
            f32::from_bits(0x42d9_3be7),
            f32::from_bits(0x4345_c7ae),
            0.0,
            0.0,
        ]);
        assert_eq!(max_matrix_scale(transform).to_bits(), 0x4392_8724);
        assert_eq!(
            feather_atlas_scale(100.0, transform),
            16.0 / (100.0 * 1.5 * f32::from_bits(0x4392_8724)),
        );
    }

    #[test]
    fn feather_consumers_preserve_pinned_find_max_scale_left_nan_control() {
        let payload = f32::from_bits(0x7fc0_1234);
        let transform = Mat2D([payload, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(max_matrix_scale(transform).to_bits(), payload.to_bits());
        assert!(!feather_requires_atlas(100.0, transform, false));
    }

    fn assert_stroke_tessellation_bytes_eq(
        actual: &StrokeTessellation,
        expected: &StrokeTessellation,
    ) {
        assert_eq!(
            actual.local_contour_ids_are_dense,
            expected.local_contour_ids_are_dense
        );
        let actual = &actual.tessellation;
        let expected = &expected.tessellation;
        assert_eq!(actual.base_instance, expected.base_instance);
        assert_eq!(actual.instance_count, expected.instance_count);
        assert_eq!(
            bytemuck::bytes_of(&actual.path),
            bytemuck::bytes_of(&expected.path)
        );
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&actual.spans),
            bytemuck::cast_slice::<_, u8>(&expected.spans)
        );
        assert_eq!(
            bytemuck::cast_slice::<_, u8>(&actual.contours),
            bytemuck::cast_slice::<_, u8>(&expected.contours)
        );
    }

    #[test]
    fn shared_stroke_preparation_scratch_is_byte_identical_to_fresh_scratch() {
        let mut path = RawPath::new();
        path.move_to(2.0, 3.0);
        path.cubic_to(20.0, -7.0, -4.0, 31.0, 38.0, 17.0);
        path.line_to(9.0, 41.0);
        path.close();
        path.move_to(50.0, 11.0);
        path.cubic_to(75.0, 44.0, 23.0, -19.0, 91.0, 37.0);

        let expected = build_stroke_tessellation_with_layout(
            &path,
            Mat2D([1.25, 0.125, -0.25, 0.75, 4.0, -3.0]),
            5.5,
            StrokeJoin::Round,
            StrokeCap::Square,
        )
        .unwrap();
        let mut scratch = StrokePreparationScratch::default();
        let mut previous_path = RawPath::new();
        previous_path.move_to(-100.0, -90.0);
        previous_path.line_to(-80.0, -70.0);
        previous_path.cubic_to(-60.0, -50.0, -40.0, -30.0, -20.0, -10.0);
        previous_path.move_to(110.0, 120.0);
        previous_path.line_to(130.0, 140.0);
        previous_path.move_to(210.0, 220.0);
        previous_path.cubic_to(230.0, 240.0, 250.0, 260.0, 270.0, 280.0);
        build_stroke_tessellation_with_layout_using_scratch(
            &previous_path,
            Mat2D::IDENTITY,
            13.0,
            StrokeJoin::Miter,
            StrokeCap::Round,
            &mut scratch,
        )
        .unwrap();
        let actual = build_stroke_tessellation_with_layout_using_scratch(
            &path,
            Mat2D([1.25, 0.125, -0.25, 0.75, 4.0, -3.0]),
            5.5,
            StrokeJoin::Round,
            StrokeCap::Square,
            &mut scratch,
        )
        .unwrap();

        assert_stroke_tessellation_bytes_eq(&actual, &expected);
    }

    fn assert_stroke_curve_bits_eq(actual: &StrokeCurve, expected: &StrokeCurve) {
        assert_eq!(actual.is_line, expected.is_line);
        for (actual, expected) in actual.cubic.iter().zip(expected.cubic.iter()) {
            assert_eq!(actual.x.to_bits(), expected.x.to_bits());
            assert_eq!(actual.y.to_bits(), expected.y.to_bits());
        }
    }

    fn assert_prepared_stroke_curve_bits_eq(
        actual: &PreparedStrokeCurve,
        expected: &PreparedStrokeCurve,
    ) {
        for (actual, expected) in actual.tangents.iter().zip(expected.tangents.iter()) {
            assert_eq!(actual.x.to_bits(), expected.x.to_bits());
            assert_eq!(actual.y.to_bits(), expected.y.to_bits());
        }
        assert_eq!(
            actual.original_start_tangent.x.to_bits(),
            expected.original_start_tangent.x.to_bits()
        );
        assert_eq!(
            actual.original_start_tangent.y.to_bits(),
            expected.original_start_tangent.y.to_bits()
        );
        assert_eq!(actual.parametric_segments, expected.parametric_segments);
        assert_eq!(actual.polar_segments, expected.polar_segments);
        assert_eq!(actual.ends_original_curve, expected.ends_original_curve);
        assert_eq!(actual.ends_at_cusp, expected.ends_at_cusp);
    }

    #[test]
    fn stroke_contour_normalization_retains_source_verbs_and_closes_bit_for_bit() {
        let nan = f32::from_bits(0x7fc0_0042);
        let first = Vec2D::new(-0.0, 11.0);
        let current = Vec2D::new(0.0, 11.0);
        let mut contour = StrokeContour {
            curves: vec![
                StrokeCurve {
                    cubic: line_cubic(Vec2D::new(2.0, 3.0), Vec2D::new(5.0, 7.0)),
                    is_line: true,
                },
                StrokeCurve {
                    cubic: [Vec2D::new(9.0, -0.0); 4],
                    is_line: false,
                },
                StrokeCurve {
                    cubic: [Vec2D::new(nan, 13.0); 4],
                    is_line: false,
                },
            ]
            .into(),
            first,
            current,
            closed: true,
        };

        // renderer/src/draw.cpp counts every authored verb. Normalization only
        // appends the source's implicit closing line.
        let mut expected = contour.curves.clone();
        if contour.closed && !same_point(contour.first, contour.current) {
            expected.push(StrokeCurve {
                cubic: line_cubic(contour.current, contour.first),
                is_line: true,
            });
        }

        normalize_stroke_contour_curves(&mut contour);

        assert_eq!(contour.curves.len(), expected.len());
        for (actual, expected) in contour.curves.iter().zip(expected.iter()) {
            assert_stroke_curve_bits_eq(actual, expected);
        }
    }

    #[test]
    fn scalar_line_preparation_matches_single_element_chop_bit_for_bit() {
        let curve = StrokeCurve {
            cubic: line_cubic(Vec2D::new(-0.0, 1.0e20), Vec2D::new(0.0, -1.0e20)),
            is_line: true,
        };

        // Mirror the old vec![curve.cubic] path, including its two independent
        // tangent calculations.
        let original_tangent = subtract(curve.cubic[3], curve.cubic[0]);
        let chopped = vec![curve.cubic];
        let cubic = chopped.into_iter().next().unwrap();
        let tangent = subtract(cubic[3], cubic[0]);
        let expected = PreparedStrokeCurve {
            tangents: [tangent, tangent],
            original_start_tangent: original_tangent,
            parametric_segments: 1,
            polar_segments: 1,
            ends_original_curve: true,
            ends_at_cusp: false,
            join_rotation_slot: usize::MAX,
        };

        let actual = prepare_line_curve(&curve);
        assert_prepared_stroke_curve_bits_eq(&actual, &expected);
    }

    #[test]
    fn contour_midpoint_matches_projected_cubic_endpoints_bit_for_bit() {
        let curves = [
            StrokeCurve {
                cubic: [
                    Vec2D::new(-2.0, 4.0),
                    Vec2D::new(8.0, -16.0),
                    Vec2D::new(32.0, 64.0),
                    Vec2D::new(1.0e20, -1.0e20),
                ],
                is_line: false,
            },
            StrokeCurve {
                cubic: [
                    Vec2D::new(3.0, 5.0),
                    Vec2D::new(7.0, 11.0),
                    Vec2D::new(13.0, 17.0),
                    Vec2D::new(-1.0e20, 1.0e20),
                ],
                is_line: false,
            },
            StrokeCurve {
                cubic: [
                    Vec2D::new(19.0, 23.0),
                    Vec2D::new(29.0, 31.0),
                    Vec2D::new(37.0, 41.0),
                    Vec2D::new(3.25, -7.5),
                ],
                is_line: true,
            },
        ];
        let projected = curves.iter().map(|curve| curve.cubic).collect::<Vec<_>>();
        let mut old_sum = Vec2D::new(0.0, 0.0);
        for cubic in &projected {
            old_sum.x += cubic[3].x;
            old_sum.y += cubic[3].y;
        }
        let old_scale = 1.0 / projected.len() as f32;
        let expected = Vec2D::new(old_sum.x * old_scale, old_sum.y * old_scale);

        let actual = contour_midpoint(&curves);
        assert_eq!(actual.x.to_bits(), expected.x.to_bits());
        assert_eq!(actual.y.to_bits(), expected.y.to_bits());
    }

    #[test]
    fn wang_segment_count_matches_cpp_formula() {
        let line = [
            Vec2D::new(0.0, 0.0),
            Vec2D::new(1.0, 0.0),
            Vec2D::new(2.0, 0.0),
            Vec2D::new(3.0, 0.0),
        ];
        assert_eq!(cubic_segment_count(line), 1);

        let curve = [
            Vec2D::new(0.0, 0.0),
            Vec2D::new(0.0, 100.0),
            Vec2D::new(100.0, 100.0),
            Vec2D::new(100.0, 0.0),
        ];
        assert_eq!(cubic_segment_count(curve), 21);
        assert_eq!(coarse_cubic_segment_count(curve), 4);
    }

    #[test]
    fn wang_segment_count_applies_only_the_linear_transform() {
        let overstroke_quad = [
            Vec2D::new(100.0, 0.0),
            Vec2D::new(66.666_664, -26.666_668),
            Vec2D::new(33.333_336, -26.666_668),
            Vec2D::new(0.0, 0.0),
        ];
        let scaled = Mat2D([0.2, 0.0, 0.0, 0.2, 0.0, 0.0]);
        let translated = Mat2D([0.2, 0.0, 0.0, 0.2, 290.0, 80.0]);
        let skewed = Mat2D([0.0, 0.1, 0.2, 0.0, 0.0, 0.0]);
        let translated_skew = Mat2D([0.0, 0.1, 0.2, 0.0, -410.0, 730.0]);

        // Upstream 86594b71 cubicSegmentCounts uses the platform inverse-sqrt
        // estimate. Byte-exact C++ pool evaluation gives 5 on SSE and NEON;
        // the source's non-hardware sqrt(sqrt(x)) branch retains 4.
        let expected = if cfg!(any(
            all(
                any(target_arch = "x86", target_arch = "x86_64"),
                target_feature = "sse"
            ),
            all(
                any(target_arch = "arm", target_arch = "aarch64"),
                target_feature = "neon"
            ),
        )) {
            5
        } else {
            4
        };

        for transform in [scaled, translated, skewed, translated_skew] {
            assert_eq!(
                cubic_segment_count_with_precision_and_transform(
                    overstroke_quad,
                    PARAMETRIC_PRECISION as f32,
                    transform,
                ),
                expected
            );
        }
    }

    #[test]
    fn wang_vector_xform_preserves_pinned_finite_segment_boundary() {
        let points = [
            Vec2D::new(f32::from_bits(0xbe60_4e00), f32::from_bits(0xbdaf_2ef0)),
            Vec2D::new(f32::from_bits(0x401d_9080), f32::from_bits(0x40b1_82c0)),
            Vec2D::new(f32::from_bits(0x4155_e0d0), f32::from_bits(0xba6d_d000)),
            Vec2D::new(f32::from_bits(0x3e16_a200), f32::from_bits(0x4004_56c0)),
        ];
        let transform = Mat2D([
            f32::from_bits(0xbe05_c750),
            f32::from_bits(0x3d57_05f0),
            f32::from_bits(0xbec1_8200),
            f32::from_bits(0x401b_f700),
            0.0,
            0.0,
        ]);

        let max_length_squared = max_transformed_cubic_second_difference(points, transform);
        let length_term_squared = (9.0 / 16.0) * (PARAMETRIC_PRECISION as f32).powi(2);
        let wang = (max_length_squared * length_term_squared).sqrt().sqrt();
        assert_eq!(wang.to_bits(), 0x4110_0000);
        // The exact fourth root is 9. Upstream 86594b71 cubicSegmentCounts
        // takes it with the platform inverse-sqrt estimate: the pinned C++
        // built from the pinned headers gives 9.00001335 (count 10) with
        // NEON's estimate and one Newton step, and exactly 9 (count 9) with
        // SSE's. The source's non-hardware sqrt(sqrt(x)) branch gives 9.
        let expected = if cfg!(all(
            any(target_arch = "arm", target_arch = "aarch64"),
            target_feature = "neon"
        )) {
            10
        } else {
            9
        };
        assert_eq!(
            cubic_segment_count_with_precision_and_transform(
                points,
                PARAMETRIC_PRECISION as f32,
                transform,
            ),
            expected
        );
    }

    #[test]
    fn wang_segment_count_matches_upstream_platform_boundary() {
        let points = [
            Vec2D::new(f32::from_bits(0x412b_7e28), f32::from_bits(0x4086_c8b4)),
            Vec2D::new(f32::from_bits(0xc1e7_82aa), f32::from_bits(0x4138_be77)),
            Vec2D::new(f32::from_bits(0x4215_f15b), f32::from_bits(0xc1c1_edc6)),
            Vec2D::new(f32::from_bits(0xc1c1_a33a), f32::from_bits(0xc0e8_d4fe)),
        ];
        let transform = Mat2D([
            f32::from_bits(0x3fce_0aa6),
            f32::from_bits(0xbcef_34d7),
            f32::from_bits(0xc03d_4af5),
            f32::from_bits(0xbf03_18fc),
            0.0,
            0.0,
        ]);

        let max_length_squared = max_transformed_cubic_second_difference(points, transform);
        let length_term_squared = (9.0 / 16.0) * 4.0f32.powi(2);
        let wang = (max_length_squared * length_term_squared).sqrt().sqrt();
        assert_eq!(wang.to_bits(), 0x4204_0001);
        // Exact upstream 86594b71 C++ pool results: SSE 33, NEON 34.
        // Without hardware inverse-sqrt, the source retains the exact-root 34.
        let expected = if cfg!(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse"
        )) {
            33
        } else {
            34
        };
        assert_eq!(
            cubic_segment_count_with_precision_and_transform(points, 4.0, transform),
            expected
        );
    }

    #[test]
    fn live_vec2d_dot_and_cross_preserve_pinned_cancellation_sign() {
        let a = Vec2D::new(f32::from_bits(0x26cd_29b3), f32::from_bits(0xd01a_d4bb));
        let b = Vec2D::new(f32::from_bits(0x2533_fdc2), f32::from_bits(0xce87_d5a9));
        assert_eq!(vector_cross(a, b).to_bits(), 0xa7ee_c560);

        let dot_a = Vec2D::new(a.x, -a.y);
        let dot_b = Vec2D::new(b.y, b.x);
        assert_eq!(dot(dot_a, dot_b).to_bits(), 0xa7ee_c560);

        let cubic = [Vec2D::new(0.0, 0.0), Vec2D::new(0.0, 0.0), a, b];
        let turn = vector_cross(subtract(cubic[2], cubic[0]), subtract(cubic[3], cubic[1]));
        assert!(
            turn < 0.0,
            "the live cubic turn must not take the zero fallback"
        );
    }

    #[test]
    fn coarse_area_preserves_cpp_stream_order_for_cancelling_contours() {
        let mut path = RawPath::new();
        path.move_to(1.0, 0.0);
        path.line_to(-0.500_000_06, -0.866_025_4);
        path.line_to(-0.499_999_9, 0.866_025_45);
        path.move_to(-1.0, -8.742_278e-8);
        path.line_to(0.499_999_9, -0.866_025_45);
        path.line_to(0.500_000_06, 0.866_025_4);

        assert!(path_coarse_area(&path) < 0.0);
        assert!(clockwise_atomic_negate_coverage(
            &path,
            Mat2D::IDENTITY,
            FillRule::EvenOdd,
            true,
        ));
    }

    #[test]
    fn clippedcubic2_path_2_coarse_area_matches_cpp() {
        // Exact path id=2 from fixtures/renderer/streams/gm/clippedcubic2.rive-stream.
        let mut path = RawPath::new();
        path.move_to(0.0, 69.703_048_7);
        path.cubic_to(
            21.831_150_1,
            69.703_048_7,
            43.664_482_1,
            58.083_694_5,
            65.5,
            34.844_982_1,
        );
        path.cubic_to(
            87.331_146_2,
            11.608_592,
            109.164_482,
            -0.010_765_133_4,
            131.0,
            -0.013_089_004_9,
        );
        path.close();

        // Pinned C++ RawPath::computeCoarseArea cancels to positive zero.
        assert_eq!(path_coarse_area(&path).to_bits(), 0x0000_0000);
    }

    #[test]
    fn msaa_fill_orientation_matches_cpp_fill_rule_contract() {
        let mut clockwise = RawPath::new();
        clockwise.move_to(0.0, 0.0);
        clockwise.line_to(10.0, 0.0);
        clockwise.line_to(10.0, 10.0);
        clockwise.line_to(0.0, 10.0);
        clockwise.close();
        let mirrored = Mat2D([-1.0, 0.0, 0.0, 1.0, 10.0, 0.0]);
        let mut counterclockwise = RawPath::new();
        counterclockwise.add_path_backwards(&clockwise, Mat2D::IDENTITY);

        assert!(!msaa_fill_requires_reverse(
            &clockwise,
            Mat2D::IDENTITY,
            FillRule::NonZero,
        ));
        assert!(msaa_fill_requires_reverse(
            &counterclockwise,
            Mat2D::IDENTITY,
            FillRule::NonZero,
        ));
        assert!(msaa_fill_requires_reverse(
            &clockwise,
            mirrored,
            FillRule::NonZero,
        ));
        assert!(!msaa_fill_requires_reverse(
            &clockwise,
            Mat2D::IDENTITY,
            FillRule::Clockwise,
        ));
        assert!(msaa_fill_requires_reverse(
            &clockwise,
            mirrored,
            FillRule::Clockwise,
        ));
        assert!(!msaa_fill_requires_reverse(
            &counterclockwise,
            mirrored,
            FillRule::EvenOdd,
        ));
    }

    #[test]
    fn flatten_path_preserves_contours_closure_and_transform() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(2.0, 0.0);
        path.close();
        path.move_to(3.0, 4.0);
        path.cubic_to(3.0, 4.0, 5.0, 6.0, 7.0, 8.0);

        let contours = flatten_path(&path, Mat2D([2.0, 0.0, 0.0, 2.0, 10.0, 20.0]));
        assert_eq!(contours.len(), 2);
        assert!(contours[0].closed);
        assert!(!contours[1].closed);
        assert_eq!(contours[0].points[0], Vec2D::new(10.0, 20.0));
        assert_eq!(contours[0].points[1], Vec2D::new(14.0, 20.0));
        assert_eq!(contours[1].points.last(), Some(&Vec2D::new(24.0, 36.0)));
    }

    #[test]
    fn triangulates_concave_contours_in_either_winding() {
        let points = [
            Vec2D::new(0.0, 0.0),
            Vec2D::new(4.0, 0.0),
            Vec2D::new(4.0, 4.0),
            Vec2D::new(2.0, 2.0),
            Vec2D::new(0.0, 4.0),
        ];
        let indices = triangulate_contour(&points).unwrap();
        assert_eq!(indices.len(), 9);
        assert!(indices.iter().all(|index| *index < points.len() as u32));

        let reversed = points.iter().copied().rev().collect::<Vec<_>>();
        assert_eq!(triangulate_contour(&reversed).unwrap().len(), 9);
    }

    #[test]
    fn fill_preparation_prunes_numeric_zero_length_lines() {
        let mut path = RawPath::new();
        path.move_to(0.0, -0.0);
        path.line_to(-0.0, 0.0);
        path.line_to(1.0, 0.0);
        path.line_to(1.0, 0.0);
        path.close();

        let contours = fill_cubic_contours(&path);
        assert_eq!(contours.len(), 1);
        assert_eq!(contours[0].len(), 2);
    }

    #[test]
    fn removes_repeated_endpoint_from_closed_cubic_contour() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.cubic_to(10.0, 0.0, 10.0, 10.0, 0.0, 0.0);
        path.close();
        let contour = flatten_path(&path, Mat2D::IDENTITY).remove(0);
        assert_ne!(contour.points.first(), contour.points.last());
        assert!(triangulate_contour(&contour.points).is_some());
    }

    fn geometry_spans(tessellation: &FillTessellation) -> impl Iterator<Item = &TessVertexSpan> {
        tessellation
            .spans
            .iter()
            .filter(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
    }

    fn assert_post_contour_padding(tessellation: &FillTessellation) {
        let logical_end = (tessellation.base_instance + tessellation.instance_count)
            * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        let location = align_up(
            logical_end as i32,
            OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as i32,
        ) as u32;
        let expected_range = (
            location as i32 % TESS_TEXTURE_WIDTH,
            location as i32 % TESS_TEXTURE_WIDTH + 1,
        );
        let padding = tessellation
            .spans
            .iter()
            .find(|span| {
                span.contour_id_with_flags == 0
                    && span.segment_counts == 0x0010_0000
                    && span.x_range() == expected_range
            })
            .expect("final C++-ordered padding span");
        assert_eq!(padding.points, [[0.0; 2]; 4]);
        assert_eq!(padding.join_tangent, [0.0; 2]);
        assert_eq!(padding.y, (location as i32 / TESS_TEXTURE_WIDTH) as f32);
        assert_eq!(padding.x_range(), expected_range);
        assert_eq!(padding.segment_counts, 0x0010_0000);
        assert_eq!(padding.contour_id_with_flags, 0);
        assert!(
            tessellation
                .spans
                .iter()
                .filter(|span| {
                    span.segment_counts == 0x0010_0000 && span.contour_id_with_flags == 0
                })
                .count()
                >= 1
        );
    }

    #[test]
    fn fill_tessellation_obeys_eight_vertex_patch_layout() {
        let mut path = RawPath::new();
        path.move_to(4.0, 4.0);
        path.line_to(60.0, 4.0);
        path.line_to(32.0, 60.0);
        path.close();
        let tessellation = build_fill_tessellation(&path, Mat2D::IDENTITY).unwrap();
        assert_eq!(tessellation.base_instance, 1);
        assert_eq!(tessellation.instance_count, 1);
        assert_eq!(tessellation.contours.len(), 1);
        assert_eq!(tessellation.contours[0].vertex_index0, 8);
        assert_eq!(tessellation.spans.len(), 6);
        assert_eq!(tessellation.spans[0].x0_x1 as u32, 0x0008_0000);
        let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
        assert_eq!(geometry[0].x0_x1 as u32, 0x000c_0008);
        assert_eq!(geometry[2].x0_x1 as u32, 0x0010_000e);
        assert_post_contour_padding(&tessellation);
    }

    #[test]
    fn fill_tessellation_does_not_subdivide_large_lines() {
        let mut path = RawPath::new();
        path.move_to(-1.0e9, -1.0e9);
        path.line_to(1.0e9, -1.0e9);
        path.line_to(1.0e9, 1.0e9);
        path.line_to(-1.0e9, 1.0e9);
        path.close();

        let tessellation =
            build_fill_tessellation(&path, Mat2D([1.0, 0.0, 0.0, 1.0, 258.0, 10_365_663.0]))
                .unwrap();

        assert_eq!(tessellation.instance_count, 1);
    }

    #[test]
    fn fill_tessellation_wraps_locations_before_i16_packing() {
        let mut path = RawPath::new();
        for x in 0..4_100 {
            let x = x as f32;
            path.move_to(x, 0.0);
            path.line_to(x + 0.5, 1.0);
            path.line_to(x + 1.0, 0.0);
            path.close();
        }
        let tessellation = build_fill_tessellation(&path, Mat2D::IDENTITY).unwrap();

        assert!(tessellation.spans.iter().any(|span| span.y >= 16.0));
        assert!(
            tessellation
                .spans
                .iter()
                .all(|span| span.x_range().0 >= -TESS_TEXTURE_WIDTH)
        );
    }

    #[test]
    fn atomic_fill_layout_packs_reverse_then_forward_halves() {
        let mut path = RawPath::new();
        path.move_to(4.0, 4.0);
        path.line_to(60.0, 4.0);
        path.line_to(32.0, 60.0);
        path.close();
        let mut tessellation = build_fill_tessellation(&path, Mat2D::IDENTITY).unwrap();
        tessellation.make_double_sided();
        assert_eq!(tessellation.base_instance, 1);
        assert_eq!(tessellation.instance_count, 2);
        assert_eq!(tessellation.contours[0].vertex_index0, 16);
        let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
        assert_eq!(geometry[0].x_range(), (16, 20));
        assert_eq!(geometry[0].reflection_x0_x1 as u32, 0x000c_0010);
        assert_post_contour_padding(&tessellation);
    }

    #[test]
    fn mirrored_clockwise_fill_packs_forward_then_reverse_halves() {
        let mut path = RawPath::new();
        path.move_to(4.0, 4.0);
        path.line_to(60.0, 4.0);
        path.line_to(32.0, 60.0);
        path.close();
        let mut tessellation =
            build_fill_tessellation(&path, Mat2D([-1.0, 0.0, 0.0, 1.0, 64.0, 0.0])).unwrap();
        tessellation.make_double_sided_with_direction(true);

        assert_eq!(tessellation.instance_count, 2);
        assert_eq!(tessellation.contours[0].vertex_index0, 8);
        let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
        assert_eq!(geometry[0].x_range(), (8, 12));
        assert_eq!(geometry[0].reflection_x0_x1 as u32, 0x0014_0018);
        assert_ne!(
            geometry[0].contour_id_with_flags & NEGATE_PATH_FILL_COVERAGE_FLAG,
            0
        );
        assert_post_contour_padding(&tessellation);
    }

    #[test]
    fn clockwise_atomic_coverage_range_matches_cpp_visible_bounds_tiling() {
        let mut path = RawPath::new();
        path.move_to(10.25, 20.75);
        path.cubic_to(12.0, -8.5, 80.25, 75.5, 50.1, 70.2);
        path.close();
        let (range, word_count) =
            clockwise_atomic_coverage_range(&path, Mat2D::IDENTITY, 64, 64, 1024).unwrap();
        assert_eq!(range.offset, 1024);
        assert_eq!(range.pitch, 64);
        assert_eq!(range.offset_x, -8.0);
        assert_eq!(range.offset_y, 2.0);
        assert_eq!(word_count, 64 * 96);
    }

    #[test]
    fn clockwise_atomic_coverage_range_rejects_offscreen_paths() {
        let mut path = RawPath::new();
        path.move_to(-20.0, -20.0);
        path.line_to(-10.0, -20.0);
        path.line_to(-10.0, -10.0);
        path.close();
        assert!(clockwise_atomic_coverage_range(&path, Mat2D::IDENTITY, 64, 64, 0).is_none());
    }

    #[test]
    fn retrofit_cubic_tri_strip_matches_source_point_order() {
        let points = [
            Vec2D::new(0.0, 10.0),
            Vec2D::new(1.0, 11.0),
            Vec2D::new(2.0, 12.0),
            Vec2D::new(3.0, 13.0),
            Vec2D::new(4.0, 14.0),
        ];

        let (triangle, triangle_tangent) = retrofit_cubic_tri_strip(&points, 3);
        assert_eq!(triangle, [points[0], points[1], points[2], points[2]]);
        assert_eq!(triangle_tangent, points[2]);

        let (quad, quad_tangent) = retrofit_cubic_tri_strip(&points, 4);
        assert_eq!(quad, [points[0], points[1], points[3], points[2]]);
        assert_eq!(quad_tangent, points[3]);

        let (pentagon, pentagon_tangent) = retrofit_cubic_tri_strip(&points, 5);
        assert_eq!(pentagon, [points[0], points[1], points[3], points[2]]);
        assert_eq!(pentagon_tangent, points[4]);
    }

    #[test]
    fn interior_layout_emits_outer_patches_and_weighted_triangles() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(100.0, 0.0);
        path.line_to(100.0, 100.0);
        path.line_to(0.0, 100.0);
        path.close();
        let tessellation =
            build_test_interior(&path, Mat2D::IDENTITY, FillRule::NonZero, false).unwrap();
        assert_eq!(tessellation.spans.len(), 6);
        assert_eq!(tessellation.base_instance, 1);
        assert_eq!(tessellation.instance_count, 8);
        let triangles = tessellation.triangulator.triangles(
            1,
            tessellation.path_fill_rule,
            tessellation.triangulator_reverse_triangles,
            tessellation.triangulator_negate_winding,
            WindingFaces::All,
        );
        assert_eq!(triangles.len(), 6);
        assert_eq!(triangles[0].weight_path_id >> 16, 1);
        assert_eq!(triangles[0].weight_path_id as u16, 1);
        assert_eq!(tessellation.contours[0].vertex_index0, 85);
        assert_eq!(
            tessellation.spans[1].contour_id_with_flags,
            CULL_EXCESS_TESSELLATION_SEGMENTS_CONTOUR_FLAG | 1
        );
    }

    #[test]
    fn interior_open_contours_get_source_implicit_close() {
        let mut open = RawPath::new();
        open.move_to(0.0, 0.0);
        open.line_to(100.0, 0.0);
        open.line_to(100.0, 100.0);

        let mut explicitly_closed = open.clone();
        explicitly_closed.close();

        assert_eq!(
            interior_cubic_contours(&open, false),
            interior_cubic_contours(&explicitly_closed, false)
        );
        assert_eq!(interior_cubic_contours(&open, false)[0].len(), 3);
    }

    #[test]
    fn mirrored_clockwise_interior_uses_forward_then_reverse_layout() {
        let mut path = RawPath::new();
        path.move_to(1600.0, 0.0);
        path.line_to(0.0, 0.0);
        path.line_to(0.0, 1600.0);
        path.line_to(1600.0, 1600.0);
        path.close();
        for x in [800.0, 0.0, 800.0] {
            path.move_to(x + 50.0, 640.0);
            path.cubic_to(x + 50.0, 0.0, x + 750.0, 0.0, x + 750.0, 640.0);
            path.cubic_to(x + 750.0, 1600.0, x + 50.0, 1600.0, x + 50.0, 640.0);
        }

        let positive = build_test_interior(
            &path,
            Mat2D([1.0, 0.0, 0.0, 1.0, 29.0, -100.0]),
            FillRule::Clockwise,
            false,
        )
        .unwrap();
        let mirrored = build_test_interior(
            &path,
            Mat2D([-1.0, 0.0, 0.0, 1.0, 1593.0, 207.0]),
            FillRule::Clockwise,
            false,
        )
        .unwrap();

        // The source retrofit triangle-strip glue patches are part of the forward half of
        // the double-sided allocation, so the positive contour begins after
        // the complete reflected half rather than after only authored cubics.
        let half_vertex_count =
            positive.instance_count / 2 * OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as u32;
        assert_eq!(positive.instance_count, mirrored.instance_count);
        assert_eq!(
            positive.contours[0].vertex_index0,
            mirrored.contours[0].vertex_index0 + half_vertex_count
        );
        assert_eq!(mirrored.contours[0].vertex_index0, 17);
        assert_ne!(
            positive.spans[1].reflection_x0_x1,
            mirrored.spans[1].reflection_x0_x1
        );
    }

    #[test]
    fn interior_triangle_visitor_assigns_path_ids_and_preserves_face_order() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(20.0, 0.0);
        path.line_to(20.0, 20.0);
        path.line_to(0.0, 20.0);
        path.close();
        let tessellation =
            build_test_interior(&path, Mat2D::IDENTITY, FillRule::NonZero, false).unwrap();

        for faces in [
            WindingFaces::Negative,
            WindingFaces::Positive,
            WindingFaces::All,
        ] {
            let mut actual = Vec::new();
            tessellation
                .visit_triangles(23, faces, |_, triangle| actual.extend_from_slice(&triangle));
            let expected = tessellation.triangulator.triangles(
                23,
                tessellation.path_fill_rule,
                tessellation.triangulator_reverse_triangles,
                tessellation.triangulator_negate_winding,
                faces,
            );
            assert_eq!(
                bytemuck::cast_slice::<_, u8>(&actual),
                bytemuck::cast_slice::<_, u8>(&expected),
                "{faces:?}"
            );
        }
    }

    #[test]
    fn interior_layout_chops_large_cubics_into_outer_patches() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.cubic_to(0.0, 100.0, 100.0, 100.0, 100.0, 0.0);
        path.close();
        let tessellation = build_test_interior(
            &path,
            Mat2D([100.0, 0.0, 0.0, 100.0, 0.0, 0.0]),
            FillRule::NonZero,
            false,
        )
        .unwrap();
        assert!(tessellation.spans.len() > 3);
        assert_eq!(
            tessellation.instance_count as usize,
            (tessellation.spans.len() - 2) * 2
        );
    }

    #[test]
    fn open_butt_line_stroke_packs_caps_into_two_midpoint_patches() {
        let mut path = RawPath::new();
        path.move_to(10.0, 20.0);
        path.line_to(50.0, 20.0);
        let tessellation = build_stroke_tessellation(
            &path,
            Mat2D::IDENTITY,
            20.0,
            StrokeJoin::Miter,
            StrokeCap::Butt,
        )
        .unwrap();
        assert_eq!(tessellation.path.stroke_radius, 10.0);
        assert_eq!(tessellation.instance_count, 2);
        assert_eq!(tessellation.contours[0].midpoint, [0.0, 0.0]);
        assert_eq!(tessellation.contours[0].vertex_index0, 8);
        assert_eq!(tessellation.spans.len(), 5);
        let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
        assert_eq!(geometry.len(), 2);
        assert_eq!(geometry[0].x_range(), (8, 16));
        assert_eq!(geometry[1].x_range(), (16, 24));
        assert_eq!(
            geometry[0].contour_id_with_flags,
            1 | BEVEL_JOIN_CONTOUR_FLAG | EMULATED_STROKE_CAP_CONTOUR_FLAG
        );
        assert_post_contour_padding(&tessellation);
    }

    #[test]
    fn simple_cubic_stroke_uses_analytic_curve_budgets() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.cubic_to(0.0, 10.0, 10.0, 10.0, 10.0, 0.0);
        let tessellation = build_stroke_tessellation(
            &path,
            Mat2D::IDENTITY,
            2.0,
            StrokeJoin::Round,
            StrokeCap::Round,
        )
        .unwrap();
        let cubic = geometry_spans(&tessellation)
            .find(|span| span.segment_counts & 1023 > 1)
            .expect("analytic cubic span");
        assert!(cubic.segment_counts >> 10 & 1023 > 1);
    }

    #[test]
    fn feather_fill_uses_closed_double_sided_join_geometry() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(12.0, 0.0);
        path.line_to(12.0, 6.0);
        let tessellation = build_feather_tessellation(&path, Mat2D::IDENTITY, 10.0, None).unwrap();

        assert_eq!(tessellation.path.stroke_radius, 0.0);
        assert_eq!(tessellation.path.feather_radius, 15.0);
        assert_eq!(tessellation.contours[0].midpoint, [8.0, 2.0]);
        assert_eq!(tessellation.contours[0].vertex_index0, 64);
        assert_eq!(tessellation.instance_count % 2, 0);
        assert!(
            geometry_spans(&tessellation)
                .all(|span| span.contour_id_with_flags & FEATHER_JOIN_CONTOUR_FLAG != 0)
        );
    }

    #[test]
    fn feather_fill_preserves_empty_move_contours_for_gpu_ids() {
        let mut path = RawPath::new();
        path.move_to(0.0, 100.0);
        path.move_to(0.0, 100.0);
        path.cubic_to(133.635864, 0.0, -33.6358566, 0.0, 100.0, 100.0);

        let tessellation = build_feather_tessellation(
            &path,
            Mat2D([1.46300006, 0.0, 0.0, 1.46300006, 0.0, 0.0]),
            1.0,
            None,
        )
        .unwrap();

        assert_eq!(tessellation.contours.len(), 2);
        assert!(tessellation.contours[0].midpoint[0].is_nan());
        assert!(tessellation.contours[0].midpoint[1].is_nan());
        assert_eq!(tessellation.contours[0].vertex_index0, 88);
        assert!(
            tessellation
                .spans
                .iter()
                .any(|span| { span.contour_id_with_flags & CONTOUR_ID_MASK == 2 })
        );
    }

    #[test]
    fn double_sided_feather_wraps_forward_and_mirrored_rows_together() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        for index in 1..=320 {
            path.line_to(index as f32, (index & 1) as f32);
        }
        path.close();

        let tessellation = build_feather_tessellation(&path, Mat2D::IDENTITY, 1.0, None).unwrap();
        let base = tessellation.base_instance * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        let half_vertex_count =
            tessellation.instance_count / 2 * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        assert!(half_vertex_count > TESS_TEXTURE_WIDTH as u32);

        let center = (base + half_vertex_count) as i32;
        let mut saw_wrapped_record = false;
        let mut saw_wrapped_reflection_row = false;
        for span in tessellation
            .spans
            .iter()
            .filter(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
        {
            let (x0, x1) = span.x_range();
            let reflection_x0 = span.reflection_x0_x1 as i16 as i32;
            let reflection_x1 = (span.reflection_x0_x1 >> 16) as i16 as i32;
            let forward_location = span.y as i32 * TESS_TEXTURE_WIDTH + x0;
            let reflection_y = if span.reflection_y == u32::MAX as f32 {
                saw_wrapped_reflection_row = true;
                -1
            } else {
                span.reflection_y as i32
            };
            let reflection_location = reflection_y * TESS_TEXTURE_WIDTH + reflection_x0;
            assert_eq!(forward_location + reflection_location, center * 2);
            assert_eq!(x1 - x0, reflection_x0 - reflection_x1);
            saw_wrapped_record |= x0 < 0
                || x1 > TESS_TEXTURE_WIDTH
                || reflection_x0 > TESS_TEXTURE_WIDTH
                || reflection_x1 < 0;
        }
        assert!(saw_wrapped_record);
        assert!(saw_wrapped_reflection_row);
    }

    #[test]
    fn feather_atlas_fill_keeps_forward_contour_only() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(12.0, 0.0);
        path.line_to(12.0, 6.0);
        let direct = build_feather_tessellation(&path, Mat2D::IDENTITY, 10.0, None).unwrap();
        let atlas = build_feather_atlas_tessellation(&path, Mat2D::IDENTITY, 10.0, None).unwrap();
        assert_eq!(atlas.contours[0].vertex_index0, 8);
        assert_eq!(atlas.instance_count * 2, direct.instance_count);
    }

    #[test]
    fn mirrored_feather_fill_uses_cpp_contour_directions() {
        let mut path = RawPath::new();
        path.move_to(4.0, 4.0);
        path.line_to(60.0, 4.0);
        path.line_to(32.0, 60.0);
        path.close();
        let transform = Mat2D([-1.0, 0.0, 0.0, 1.0, 64.0, 0.0]);

        assert_eq!(
            feather_atlas_fill_direction(transform, FillRule::Clockwise, false),
            FeatherFillDirection::Reverse
        );
        assert_eq!(
            feather_atlas_fill_direction(transform, FillRule::NonZero, false),
            FeatherFillDirection::Forward
        );
        assert_eq!(
            feather_atlas_fill_direction(transform, FillRule::Clockwise, true),
            FeatherFillDirection::Forward
        );

        let direct = build_feather_tessellation_with_direction(
            &path,
            transform,
            2.0,
            None,
            FeatherFillDirection::ForwardThenReverse,
        )
        .unwrap()
        .tessellation;
        assert_eq!(direct.contours[0].vertex_index0, 8);
        assert!(
            direct
                .spans
                .iter()
                .filter(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
                .all(|span| span.contour_id_with_flags & NEGATE_PATH_FILL_COVERAGE_FLAG != 0)
        );

        let atlas = build_feather_tessellation_with_direction(
            &path,
            transform,
            40.0,
            None,
            FeatherFillDirection::Reverse,
        )
        .unwrap()
        .tessellation;
        let base = atlas.base_instance * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        let end = base + atlas.instance_count * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
        assert_eq!(atlas.contours[0].vertex_index0, end - 1);
        assert!(
            atlas
                .spans
                .iter()
                .filter(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
                .all(|span| {
                    let (x0, x1) = span.x_range();
                    x0 > x1 && span.contour_id_with_flags & NEGATE_PATH_FILL_COVERAGE_FLAG != 0
                })
        );
    }

    #[test]
    fn source_prepared_large_feather_cusp_is_not_softened_twice() {
        let mut source = RawPath::new();
        source.move_to(0.0, 100.0);
        source.move_to(0.0, 100.0);
        source.cubic_to(90.0, 0.0, 10.0, 0.0, 100.0, 100.0);
        let transform = Mat2D([1.463, 0.0, 0.0, 1.463, 50.0, 50.0]);
        let feather = 4.0f32.exp();
        let softened =
            softened_path_for_feathering(&source, feather * 1.5, max_matrix_scale(transform));

        let expected = build_feather_tessellation_with_direction(
            &source,
            transform,
            feather,
            None,
            FeatherFillDirection::Forward,
        )
        .unwrap();
        let prepared = build_prepared_feather_tessellation_with_direction(
            &softened,
            transform,
            feather,
            None,
            FeatherFillDirection::Forward,
            false,
        )
        .unwrap();

        assert_stroke_tessellation_bytes_eq(&prepared, &expected);
        assert_eq!(
            prepared_feather_pixel_bounds(&softened, transform, feather, None),
            feather_pixel_bounds(&source, transform, feather, None)
        );

        let incorrectly_unprepared = build_prepared_feather_tessellation_with_direction(
            &source,
            transform,
            feather,
            None,
            FeatherFillDirection::Forward,
            false,
        )
        .unwrap();
        assert_ne!(
            bytemuck::cast_slice::<_, u8>(&incorrectly_unprepared.tessellation.spans),
            bytemuck::cast_slice::<_, u8>(&expected.tessellation.spans),
            "the regression fixture must distinguish an original path from the source-softened path"
        );
    }

    #[test]
    fn reverse_feather_atlas_wraps_descending_spans_across_rows() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        for index in 1..=320 {
            path.line_to(index as f32, (index & 1) as f32);
        }
        path.close();

        let atlas = build_feather_tessellation_with_direction(
            &path,
            Mat2D::IDENTITY,
            1.0,
            None,
            FeatherFillDirection::Reverse,
        )
        .unwrap()
        .tessellation;
        assert!(
            atlas.instance_count * MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32
                > TESS_TEXTURE_WIDTH as u32
        );
        assert!(
            atlas
                .spans
                .iter()
                .filter(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
                .all(|span| span.x_range().0 > span.x_range().1)
        );
        assert!(
            atlas
                .spans
                .iter()
                .any(|span| span.x_range().1 < 0 || span.x_range().0 > TESS_TEXTURE_WIDTH)
        );
    }

    #[test]
    fn feather_fill_softens_circle_at_uniform_tangent_rotations() {
        const CONTROL_OFFSET: f32 = 8.83064;
        let mut path = RawPath::new();
        path.move_to(48.0, 32.0);
        path.cubic_to(48.0, 40.83064, 40.83064, 48.0, 32.0, 48.0);
        path.cubic_to(32.0 - CONTROL_OFFSET, 48.0, 16.0, 40.83064, 16.0, 32.0);
        path.cubic_to(16.0, 32.0 - CONTROL_OFFSET, 23.16936, 16.0, 32.0, 16.0);
        path.cubic_to(40.83064, 16.0, 48.0, 23.16936, 48.0, 32.0);
        path.close();

        let softened = softened_path_for_feathering(&path, 30.0, 1.0);
        assert_eq!(
            softened
                .verbs()
                .iter()
                .filter(|verb| **verb == PathVerb::Cubic)
                .count(),
            12
        );
        let atlas = build_feather_atlas_tessellation(&path, Mat2D::IDENTITY, 20.0, None).unwrap();
        assert_eq!(atlas.instance_count, 34);
    }

    #[test]
    fn feather_atlas_boundary_matches_cpp_scale_factor() {
        assert!(!feather_requires_atlas(8.0, Mat2D::IDENTITY, false));
        assert!(!feather_requires_atlas(
            10.0,
            Mat2D([2.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            false
        ));
        assert!(feather_requires_atlas(
            32.0 / 3.0,
            Mat2D([2.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
            false
        ));
        assert!(feather_requires_atlas(0.01, Mat2D::IDENTITY, true));
    }

    #[test]
    fn feather_softening_threshold_uses_authored_feather_without_radius_round_trip() {
        let paint_feather = 5.389_884_f32;
        let matrix_scale = 0.185_532_76_f32;

        assert!(paint_feather * matrix_scale > 1.0);
        assert_eq!((paint_feather * 1.5) / 1.5 * matrix_scale, 1.0);
        assert!(feather_fill_requires_softening(paint_feather, matrix_scale));
    }

    #[test]
    fn path_pixel_bounds_round_out_without_aa_outset() {
        let mut path = RawPath::new();
        path.move_to(1.25, 2.75);
        path.line_to(6.5, 8.125);

        assert_eq!(
            path_pixel_bounds(&path, Mat2D::IDENTITY),
            Some([1, 2, 7, 9])
        );
    }

    #[test]
    fn path_pixel_bounds_uses_pinned_map_bounding_box_nonfinite_normalization() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(1.0, 1.0);

        // Pinned `PathDraw::Make` calls `Mat2D::mapBoundingBox` directly. Its
        // extent subtraction normalizes this infinite mapped box to zero
        // before `roundOut`; a pointwise scalar fold instead returns `None`.
        let transform = Mat2D([f32::INFINITY, 0.0, 0.0, 1.0, 0.0, 0.0]);
        assert_eq!(path_pixel_bounds(&path, transform), Some([0, 0, 0, 0]));
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic]
    fn path_pixel_bounds_retains_pinned_post_translation_width_assertion() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(1.0, 1.0);

        path_pixel_bounds(&path, Mat2D([1.0, 0.0, 0.0, 1.0, f32::INFINITY, 0.0]));
    }

    #[test]
    fn feather_pixel_bounds_include_transformed_radius_and_aa() {
        let mut path = RawPath::new();
        path.move_to(16.0, 16.0);
        path.line_to(48.0, 48.0);
        assert_eq!(
            feather_pixel_bounds(&path, Mat2D::IDENTITY, 80.0, None),
            Some([-105, -105, 169, 169])
        );
        assert_eq!(
            feather_pixel_bounds(&path, Mat2D([2.0, 0.0, 0.0, 0.5, 10.0, -4.0]), 4.0, None,),
            Some([29, 0, 119, 24])
        );
    }

    #[test]
    fn feather_pixel_bounds_include_cpp_stroke_outsets() {
        let mut path = RawPath::new();
        path.move_to(16.0, 16.0);
        path.line_to(48.0, 48.0);

        assert_eq!(
            feather_pixel_bounds(
                &path,
                Mat2D::IDENTITY,
                4.0,
                Some((10.0, StrokeJoin::Bevel, StrokeCap::Butt)),
            ),
            Some([4, 4, 60, 60])
        );
        assert_eq!(
            feather_pixel_bounds(
                &path,
                Mat2D::IDENTITY,
                4.0,
                Some((10.0, StrokeJoin::Miter, StrokeCap::Butt)),
            ),
            Some([-11, -11, 75, 75])
        );
        assert_eq!(
            feather_pixel_bounds(
                &path,
                Mat2D::IDENTITY,
                4.0,
                Some((10.0, StrokeJoin::Bevel, StrokeCap::Square)),
            ),
            Some([1, 1, 63, 63])
        );
    }

    #[test]
    fn feathered_stroke_keeps_stroke_join_flags_and_both_radii() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.line_to(12.0, 0.0);
        let tessellation = build_feather_tessellation(
            &path,
            Mat2D::IDENTITY,
            4.0,
            Some((10.0, StrokeJoin::Round, StrokeCap::Round)),
        )
        .unwrap();

        assert_eq!(tessellation.path.stroke_radius, 5.0);
        assert_eq!(tessellation.path.feather_radius, 6.0);
        assert_eq!(tessellation.contours[0].vertex_index0, 8);
        assert!(geometry_spans(&tessellation).all(|span| {
            span.contour_id_with_flags & crate::gpu::JOIN_TYPE_MASK == ROUND_JOIN_CONTOUR_FLAG
        }));
    }

    #[test]
    fn smooth_miter_stroke_joins_keep_cpp_five_segment_budget() {
        let mut path = RawPath::new();
        path.move_to(100.0, 50.0);
        path.cubic_to(100.0, 75.0, 75.0, 100.0, 50.0, 100.0);
        path.cubic_to(25.0, 100.0, 0.0, 75.0, 0.0, 50.0);
        path.cubic_to(0.0, 25.0, 25.0, 0.0, 50.0, 0.0);
        path.cubic_to(75.0, 0.0, 100.0, 25.0, 100.0, 50.0);
        path.close();

        let tessellation = build_feather_atlas_tessellation(
            &path,
            Mat2D::IDENTITY,
            4.0,
            Some((10.0, StrokeJoin::Miter, StrokeCap::Butt)),
        )
        .unwrap();
        let first_geometry = tessellation
            .spans
            .iter()
            .position(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
            .unwrap();
        assert!(
            tessellation.spans[..first_geometry]
                .iter()
                .all(|span| span.contour_id_with_flags == 0)
        );
        assert!(
            tessellation.spans[first_geometry..]
                .iter()
                .all(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
        );
        assert!(
            tessellation
                .spans
                .iter()
                .filter(|span| span.contour_id_with_flags & CONTOUR_ID_MASK != 0)
                .all(|span| span.segment_counts >> 20 == 5)
        );
    }

    #[test]
    fn cusp_cubic_stroke_emits_full_round_joins_without_pivot_curves() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.cubic_to(100.0, 0.0, -100.0, 0.0, 0.0, 0.0);
        let tessellation = build_stroke_tessellation(
            &path,
            Mat2D::IDENTITY,
            2.0,
            StrokeJoin::Round,
            StrokeCap::Round,
        )
        .unwrap();
        assert_eq!(tessellation.spans.len(), 7);
        let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
        // One initial cap, then three cubics; the two cusp rotations are joins
        // attached to the first two cubics, not additional pivot cubics.
        assert_eq!(geometry.len(), 4);
        assert_eq!(
            geometry
                .iter()
                .filter(
                    |span| span.contour_id_with_flags & crate::gpu::JOIN_TYPE_MASK
                        == CUSP_JOIN_CONTOUR_FLAG
                )
                .count(),
            2
        );
        let pivots = geometry_spans(&tessellation)
            .filter(|span| span.points[0] == span.points[3] && span.points[1] == span.points[2])
            .count();
        assert_eq!(pivots, 0);
    }

    #[test]
    fn cusp_chops_collapse_slivers_and_preserve_surrounding_control_points() {
        // Supplemental coverage of draw.cpp::chop_cubic_at_cusps, for both
        // branches (one and two cusps). The intermediate slivers are not part
        // of the output; only their neighboring endpoints snap to the cusp.
        for curve in [
            [
                Vec2D::new(0.0, 0.0),
                Vec2D::new(0.0, -10.0),
                Vec2D::new(0.0, -10.0),
                Vec2D::new(0.0, 10.0),
            ],
            [
                Vec2D::new(0.0, 0.0),
                Vec2D::new(100.0, 0.0),
                Vec2D::new(-100.0, 0.0),
                Vec2D::new(0.0, 0.0),
            ],
        ] {
            let (roots, are_cusps) = find_cubic_convex_180_chops(curve);
            assert!(are_cusps);
            assert!(!roots.is_empty());
            let mut straddles = Vec::new();
            for (index, &t) in roots.iter().enumerate() {
                let min_t = if index == 0 {
                    0.0
                } else {
                    (roots[index - 1] + t) * 0.5
                };
                let max_t = if index + 1 == roots.len() {
                    1.0
                } else {
                    (roots[index + 1] + t) * 0.5
                };
                straddles.extend([(t - 1.0 / 4096.0).max(min_t), (t + 1.0 / 4096.0).min(max_t)]);
            }
            let intermediate = chop_cubic_at_values(curve, &straddles);
            let actual = chop_cubic_at_cusps(curve, &roots);
            assert_eq!(actual.len(), roots.len() + 1);
            for (index, piece) in actual.iter().enumerate() {
                let expected = [
                    if index == 0 {
                        curve[0]
                    } else {
                        eval_cubic(curve, roots[index - 1])
                    },
                    intermediate[2 * index][1],
                    intermediate[2 * index][2],
                    if index == roots.len() {
                        curve[3]
                    } else {
                        eval_cubic(curve, roots[index])
                    },
                ];
                for (actual, expected) in piece.iter().zip(expected) {
                    assert_eq!(actual.x.to_bits(), expected.x.to_bits());
                    assert_eq!(actual.y.to_bits(), expected.y.to_bits());
                }
            }
        }
    }

    #[test]
    fn degenerate_cubic_chops_carry_cpp_join_tangents() {
        let mut tricky = RawPath::new();
        tricky.move_to(1.0, 1.0);
        tricky.cubic_to(1.66666675, 1.0, 1.66666675, 1.0, 1.0, 1.0);
        let tricky = build_stroke_tessellation(
            &tricky,
            Mat2D([3.32997298, 0.0, 0.0, 3.32997298, 0.0, 0.0]),
            9.00908184,
            StrokeJoin::Miter,
            StrokeCap::Butt,
        )
        .unwrap();
        let tricky_geometry = geometry_spans(&tricky).collect::<Vec<_>>();
        assert_eq!(tricky_geometry.len(), 3);
        assert_eq!(
            tricky_geometry[1].contour_id_with_flags & crate::gpu::JOIN_TYPE_MASK,
            CUSP_JOIN_CONTOUR_FLAG
        );
        let next = tricky_geometry[2].points.map(|p| Vec2D::new(p[0], p[1]));
        let tangent = cubic_tangents(next)[0];
        assert_eq!(tricky_geometry[1].join_tangent, [tangent.x, tangent.y]);
        assert_eq!(tricky_geometry[2].join_tangent, [0.66666675, 0.0]);

        let mut turnaround = RawPath::new();
        turnaround.move_to(0.0, 0.0);
        turnaround.cubic_to(0.0, -10.0, 0.0, -10.0, 0.0, 10.0);
        let turnaround = build_stroke_tessellation(
            &turnaround,
            Mat2D::IDENTITY,
            100.0,
            StrokeJoin::Miter,
            StrokeCap::Butt,
        )
        .unwrap();
        let turnaround_geometry = geometry_spans(&turnaround).collect::<Vec<_>>();
        assert_eq!(turnaround_geometry.len(), 3);
        assert_eq!(
            turnaround_geometry[1].contour_id_with_flags & crate::gpu::JOIN_TYPE_MASK,
            CUSP_JOIN_CONTOUR_FLAG
        );
        let next = turnaround_geometry[2]
            .points
            .map(|p| Vec2D::new(p[0], p[1]));
        let tangent = cubic_tangents(next)[0];
        assert_eq!(turnaround_geometry[1].join_tangent, [tangent.x, tangent.y]);
        assert_eq!(turnaround_geometry[2].join_tangent, [0.0, -20.0]);
    }

    #[test]
    fn degenerate_cubic_single_chop_matches_cpp_mix_bits() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        path.cubic_to(0.0, -10.0, 10.0, 10.0, 0.0, 10.0);
        let tessellation = build_stroke_tessellation(
            &path,
            Mat2D::IDENTITY,
            100.0,
            StrokeJoin::Miter,
            StrokeCap::Butt,
        )
        .unwrap();
        let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
        assert_eq!(geometry.len(), 3);
        assert_eq!(geometry[0].points[0][1].to_bits(), 0x40a5ed0a);
        assert_eq!(geometry[0].points[1][1].to_bits(), 0x350aaaab);
        assert_eq!(geometry[1].points[2][1].to_bits(), 0x350aaaab);
        assert_eq!(geometry[2].join_tangent, [10.0, 0.0]);
    }

    #[test]
    fn empty_round_stroke_emits_opposed_cap_joins() {
        let mut path = RawPath::new();
        path.move_to(20.0, 30.0);
        let tessellation = build_stroke_tessellation(
            &path,
            Mat2D::IDENTITY,
            10.0,
            StrokeJoin::Bevel,
            StrokeCap::Round,
        )
        .unwrap();
        assert_eq!(tessellation.spans.len(), 5);
        let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
        assert_eq!(geometry.len(), 2);
        assert_eq!(geometry[0].points[3], [20.0, 30.0]);
        assert_eq!(geometry[1].points[3], [20.0, 30.0]);
        assert_eq!(
            geometry[0].contour_id_with_flags,
            1 | ROUND_JOIN_CONTOUR_FLAG | EMULATED_STROKE_CAP_CONTOUR_FLAG
        );
    }

    #[test]
    fn zero_length_cubic_stroke_retains_collapsed_source_geometry() {
        let mut path = RawPath::new();
        path.move_to(20.0, 30.0);
        path.cubic_to(20.0, 30.0, 20.0, 30.0, 20.0, 30.0);

        for (cap, flags) in [
            (StrokeCap::Round, ROUND_JOIN_CONTOUR_FLAG),
            (StrokeCap::Square, MITER_CLIP_JOIN_CONTOUR_FLAG),
        ] {
            let tessellation =
                build_stroke_tessellation(&path, Mat2D::IDENTITY, 10.0, StrokeJoin::Bevel, cap)
                    .unwrap();

            assert_eq!(tessellation.spans.len(), 5);
            let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
            assert_eq!(geometry.len(), 2);
            assert!(
                geometry
                    .iter()
                    .flat_map(|span| span.points)
                    .all(|point| point == [20.0, 30.0])
            );
            assert_eq!(
                geometry[0].contour_id_with_flags,
                1 | flags | EMULATED_STROKE_CAP_CONTOUR_FLAG
            );
        }
    }

    #[test]
    fn signed_zero_implicit_close_is_not_pruned() {
        let mut path = RawPath::new();
        path.move_to(-0.0, 0.0);
        path.line_to(0.0, 0.0);
        path.close();

        let tessellation = build_stroke_tessellation(
            &path,
            Mat2D::IDENTITY,
            10.0,
            StrokeJoin::Bevel,
            StrokeCap::Butt,
        )
        .unwrap();

        let geometry = geometry_spans(&tessellation).collect::<Vec<_>>();
        assert_eq!(geometry.len(), 2);
        // Source retains the authored signed-zero line first, then appends the
        // bitwise-distinct implicit close in the opposite direction.
        assert_eq!(geometry[0].points[0][0].to_bits(), (-0.0f32).to_bits());
        assert_eq!(geometry[0].points[3][0].to_bits(), 0.0f32.to_bits());
        assert_eq!(geometry[1].points[0][0].to_bits(), 0.0f32.to_bits());
        assert_eq!(geometry[1].points[3][0].to_bits(), (-0.0f32).to_bits());
    }

    #[test]
    fn stroke_budget_uses_maximum_singular_scale_under_shear() {
        let scale = max_matrix_scale(Mat2D([1.0, 0.0, 1.0, 1.0, 0.0, 0.0]));
        assert!((scale - 1.618_034).abs() < 1e-5);
    }

    #[test]
    fn stroke_spans_wrap_across_tessellation_texture_rows() {
        let mut path = RawPath::new();
        path.move_to(0.0, 0.0);
        for index in 1..600 {
            path.line_to(index as f32, (index % 2) as f32);
        }
        let tessellation = build_stroke_tessellation(
            &path,
            Mat2D::IDENTITY,
            2.0,
            StrokeJoin::Miter,
            StrokeCap::Butt,
        )
        .unwrap();
        assert!(tessellation_texture_height(&tessellation.spans) > 1);
        assert!(
            tessellation
                .spans
                .iter()
                .all(|span| span.x_range().0 < TESS_TEXTURE_WIDTH && span.x_range().1 > 0)
        );
        assert_post_contour_padding(&tessellation);
    }

    #[test]
    fn overstroke_reuses_frame_scoped_stroke_preparation_capacity() {
        use nux_render_stream::{Command, RenderStream};

        let stream = RenderStream::parse(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/renderer/streams/gm/OverStroke.rive-stream"
        )))
        .unwrap();
        let mut scratch = StrokePreparationScratch::default();

        for command in &stream.frames[0].commands {
            let Command::DrawPath { path, paint } = command else {
                continue;
            };
            if paint.style != nux_render_api::RenderPaintStyle::Stroke {
                continue;
            }
            build_stroke_tessellation_with_layout_using_scratch(
                &path.raw_path,
                Mat2D::IDENTITY,
                paint.thickness,
                paint.join,
                paint.cap,
                &mut scratch,
            )
            .unwrap();
        }

        let stats = scratch.stats();
        assert_eq!(stats.builds, 12);
        assert_eq!(stats.contours, 240);
        assert_eq!(
            stats.inline_one_curve_contours + stats.spilled_curve_contours,
            stats.contours
        );
        assert!(stats.spilled_curve_contours >= 4);
        assert!(stats.contour_capacity_growths < stats.builds);
        assert!(stats.prepared_capacity_growths < stats.builds);
        assert!(stats.pending_capacity_growths < stats.builds);
    }
}
