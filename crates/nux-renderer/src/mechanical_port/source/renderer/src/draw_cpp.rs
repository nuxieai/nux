//! Executable bridge for pinned `renderer/src/draw.cpp`.
//!
//! Path subdivision, stroke chopping, feathering, Wang counts, and inner-fan
//! triangulation bind to `crate::draw`, whose source correspondence is already
//! recorded for this exact pinned file. This module owns the source `Draw`
//! construction and callback dispatch which had previously been represented
//! only by nullable/default function slots in `render_context_hpp`.

#![allow(dead_code)]
#![allow(non_snake_case)]

use crate::mechanical_port::source::include::rive::refcnt_hpp::rcp;
use crate::mechanical_port::source::include::rive::renderer_hpp::RenderBuffer as MechanicalRenderBuffer;
use crate::mechanical_port::source::renderer::include::rive::renderer::draw_hpp::{
    ClipReset, ClipResetAction, Draw, DrawObjectType, FillTessellation, ImageMeshDraw,
    ImageRectDraw, InteriorTessellation, PathCoverageType, PathDraw, RiveRenderPaintContract,
    StrokeTessellation,
};
use crate::mechanical_port::source::renderer::include::rive::renderer::gpu_hpp as gpu;
use crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::{
    AABBu16, LogicalFlush, RenderContext, IAABB,
};
use crate::mechanical_port::source::renderer::src::gpu_cpp;
use crate::mechanical_port::source::renderer::src::rive_render_path_hpp::RiveRenderPath;
use nux_render_api::{BlendMode, FillRule, Mat2D, PathVerb, RawPath, StrokeCap, StrokeJoin, Vec2D};

pub fn resolve_path_pixel_bounds(
    path: &RiveRenderPath,
    matrix: Mat2D,
    precomputed_pixel_bounds: Option<IAABB>,
    paint_feather: f32,
    stroke: Option<nux_render_api::StrokeParams>,
    inkbleed: bool,
) -> Option<IAABB> {
    #[cfg(not(debug_assertions))]
    if let Some(pixel_bounds) = precomputed_pixel_bounds {
        return Some(pixel_bounds);
    }

    let pixel_bounds = path.calculatePixelBounds(matrix, stroke.as_ref(), paint_feather, inkbleed);
    #[cfg(debug_assertions)]
    if let Some(precomputed) = precomputed_pixel_bounds {
        debug_assert_eq!(pixel_bounds, precomputed);
    }
    Some(pixel_bounds)
}

pub fn select_path_coverage_type(
    paint_feather: f32,
    matrix: Mat2D,
    platform_features: &gpu::PlatformFeatures,
    interlock_mode: gpu::InterlockMode,
) -> PathCoverageType {
    if paint_feather != 0.0
        && crate::draw::feather_requires_atlas(
            paint_feather,
            matrix,
            platform_features.alwaysFeatherToAtlas
                || interlock_mode == gpu::InterlockMode::depthStencil,
        )
    {
        return PathCoverageType::featherAtlas;
    }
    match interlock_mode {
        gpu::InterlockMode::rasterOrdering | gpu::InterlockMode::atomics => {
            PathCoverageType::pixelLocalStorage
        }
        gpu::InterlockMode::clockwise => PathCoverageType::clockwise,
        gpu::InterlockMode::clockwiseAtomic => PathCoverageType::clockwiseAtomic,
        gpu::InterlockMode::depthStencil => PathCoverageType::depthStencil,
    }
}

pub enum PreparedPathGeometry {
    MidpointFan(FillTessellation),
    Stroke(StrokeTessellation),
    Interior(InteriorTessellation),
}

impl PreparedPathGeometry {
    fn fill(&self) -> Option<&FillTessellation> {
        match self {
            Self::MidpointFan(fill) => Some(fill),
            Self::Stroke(stroke) => Some(&stroke.tessellation),
            Self::Interior(_) => None,
        }
    }

    fn tess_vertex_count(&self) -> u32 {
        match self {
            Self::MidpointFan(fill) => {
                fill.instance_count * gpu::kMidpointFanPatchSegmentSpan as u32
            }
            Self::Stroke(stroke) => {
                stroke.tessellation.instance_count * gpu::kMidpointFanPatchSegmentSpan as u32
            }
            Self::Interior(interior) => {
                interior.instance_count * gpu::OuterCubicPatchSegmentSpanPlusBowtie
            }
        }
    }

    fn relocate_to(&mut self, tess_location: u32) {
        let (spans, base_instance, contours, segment_span) = match self {
            Self::MidpointFan(fill) => (
                &mut fill.spans,
                &mut fill.base_instance,
                &mut fill.contours,
                gpu::kMidpointFanPatchSegmentSpan as u32,
            ),
            Self::Stroke(stroke) => (
                &mut stroke.tessellation.spans,
                &mut stroke.tessellation.base_instance,
                &mut stroke.tessellation.contours,
                gpu::kMidpointFanPatchSegmentSpan as u32,
            ),
            Self::Interior(interior) => (
                &mut interior.spans,
                &mut interior.base_instance,
                &mut interior.contours,
                gpu::OuterCubicPatchSegmentSpanPlusBowtie,
            ),
        };
        debug_assert_eq!(tess_location % segment_span, 0);
        crate::relocate_tessellation_logically(
            spans,
            base_instance,
            contours,
            tess_location / segment_span,
            segment_span,
        );
    }

    fn contour_count(&self) -> usize {
        match self {
            Self::MidpointFan(fill) => fill.contours.len(),
            Self::Stroke(stroke) => stroke.tessellation.contours.len(),
            Self::Interior(interior) => interior.contours.len(),
        }
    }

    fn span_count(&self) -> usize {
        match self {
            Self::MidpointFan(fill) => fill.spans.len(),
            Self::Stroke(stroke) => stroke.tessellation.spans.len(),
            Self::Interior(interior) => interior.spans.len(),
        }
    }

    fn tessellated_segment_record_count(&self) -> usize {
        let spans = match self {
            Self::MidpointFan(fill) => fill.spans.as_slice(),
            Self::Stroke(stroke) => stroke.tessellation.spans.as_slice(),
            Self::Interior(interior) => interior.spans.as_slice(),
        };
        // Count every emitted authored segment record. Row-wrapped fragments
        // are distinct source records and must not be collapsed merely because
        // adjacent line/curve endpoints and flags compare identically.
        spans
            .iter()
            .filter(|span| span.contour_id_with_flags & crate::gpu::CONTOUR_ID_MASK != 0)
            .count()
    }

    fn parts_mut(
        &mut self,
    ) -> (
        &mut Vec<crate::gpu::TessVertexSpan>,
        &mut u32,
        &mut Vec<crate::gpu::ContourData>,
        u32,
    ) {
        match self {
            Self::MidpointFan(fill) => (
                &mut fill.spans,
                &mut fill.base_instance,
                &mut fill.contours,
                gpu::kMidpointFanPatchSegmentSpan as u32,
            ),
            Self::Stroke(stroke) => (
                &mut stroke.tessellation.spans,
                &mut stroke.tessellation.base_instance,
                &mut stroke.tessellation.contours,
                gpu::kMidpointFanPatchSegmentSpan as u32,
            ),
            Self::Interior(interior) => (
                &mut interior.spans,
                &mut interior.base_instance,
                &mut interior.contours,
                gpu::OuterCubicPatchSegmentSpanPlusBowtie,
            ),
        }
    }

    /// Source `pushTessellationData()` maps the two sides to separately
    /// allocated clockwise-atomic prepass and main-pass ranges. Which side is
    /// borrowed is direction-dependent; a contiguous relocation cannot
    /// represent this branch.
    fn relocate_split_borrowed_coverage(
        &mut self,
        main_location: u32,
        borrowed_location: u32,
        half_vertex_count: u32,
        directions: gpu::ContourDirections,
    ) {
        debug_assert!(matches!(
            directions,
            gpu::ContourDirections::reverseThenForward | gpu::ContourDirections::forwardThenReverse
        ));
        let (spans, base_instance, contours, segment_span) = self.parts_mut();
        let old_base = base_instance
            .checked_mul(segment_span)
            .expect("tessellation source base overflow");
        let (source_primary_base, source_reflection_end, primary_target, reflection_target_end) =
            match directions {
                gpu::ContourDirections::reverseThenForward => (
                    old_base + half_vertex_count,
                    old_base + half_vertex_count,
                    main_location,
                    borrowed_location + half_vertex_count,
                ),
                gpu::ContourDirections::forwardThenReverse => (
                    old_base,
                    old_base + half_vertex_count * 2,
                    borrowed_location,
                    main_location + half_vertex_count,
                ),
                _ => unreachable!(),
            };
        let texture_width = crate::gpu::TESS_TEXTURE_WIDTH as u32;
        let mut relocated = Vec::with_capacity(spans.len());
        for mut span in core::mem::take(spans) {
            let (x0, x1) = span.x_range();
            let reverse_only = span.reflection_y.is_nan() && x1 < x0;
            let (logical_x0, logical_x1) = if reverse_only {
                (x1, x0)
            } else {
                debug_assert!(x1 >= x0);
                (x0, x1)
            };
            let width =
                u32::try_from(logical_x1 - logical_x0).expect("nonnegative tessellation span");
            let source_primary = (span.y as u32)
                .checked_mul(texture_width)
                .and_then(|row| row.checked_add_signed(logical_x0))
                .expect("tessellation primary location overflow");
            let primary = if span.contour_id_with_flags & crate::gpu::CONTOUR_ID_MASK == 0 {
                source_primary
                    .checked_add(
                        main_location
                            .checked_sub(old_base)
                            .expect("padding relocation must move forward"),
                    )
                    .expect("padding relocation overflow")
            } else {
                primary_target
                    .checked_add(source_primary - source_primary_base)
                    .expect("split primary relocation overflow")
            };
            let mut y = primary / texture_width;
            let mut relocated_x0 = (primary % texture_width) as i32;
            let mut relocated_x1 = relocated_x0 + width as i32;
            if span.reflection_y.is_finite() {
                let source_reflection_x0 = span.reflection_x0_x1 as i16 as i32;
                let source_reflection = (span.reflection_y as u32)
                    .wrapping_mul(texture_width)
                    .wrapping_add_signed(source_reflection_x0);
                let reflection = reflection_target_end
                    .checked_sub(source_reflection_end - source_reflection)
                    .expect("split reflection relocation underflow");
                let mut reflection_y = reflection.wrapping_sub(1) / texture_width;
                let mut reflection_x0 = (reflection.wrapping_sub(1) % texture_width + 1) as i32;
                let mut reflection_x1 = reflection_x0 - width as i32;
                loop {
                    span.y = y as f32;
                    span.set_ranges(
                        relocated_x0,
                        relocated_x1,
                        reflection_x0,
                        reflection_x1,
                        reflection_y as f32,
                    );
                    relocated.push(span);
                    if relocated_x1 <= crate::gpu::TESS_TEXTURE_WIDTH && reflection_x1 >= 0 {
                        break;
                    }
                    y += 1;
                    relocated_x0 -= crate::gpu::TESS_TEXTURE_WIDTH;
                    relocated_x1 -= crate::gpu::TESS_TEXTURE_WIDTH;
                    reflection_y = reflection_y.wrapping_sub(1);
                    reflection_x0 += crate::gpu::TESS_TEXTURE_WIDTH;
                    reflection_x1 += crate::gpu::TESS_TEXTURE_WIDTH;
                }
            } else if reverse_only {
                let reverse_last = primary
                    .checked_add(width)
                    .and_then(|location| location.checked_sub(1))
                    .expect("reverse tessellation span end overflow");
                let mut reverse_y = reverse_last / texture_width;
                let mut reverse_x0 = (reverse_last % texture_width + 1) as i32;
                let mut reverse_x1 = reverse_x0 - width as i32;
                loop {
                    span.y = reverse_y as f32;
                    span.set_ranges(reverse_x0, reverse_x1, -1, -1, f32::NAN);
                    relocated.push(span);
                    if reverse_x1 >= 0 {
                        break;
                    }
                    reverse_y = reverse_y
                        .checked_sub(1)
                        .expect("reverse tessellation row underflow");
                    reverse_x0 = reverse_x0
                        .checked_add(texture_width as i32)
                        .expect("reverse tessellation x overflow");
                    reverse_x1 = reverse_x1
                        .checked_add(texture_width as i32)
                        .expect("reverse tessellation x overflow");
                }
            } else {
                loop {
                    span.y = y as f32;
                    span.set_ranges(relocated_x0, relocated_x1, -1, -1, f32::NAN);
                    relocated.push(span);
                    if relocated_x1 <= crate::gpu::TESS_TEXTURE_WIDTH {
                        break;
                    }
                    y += 1;
                    relocated_x0 -= crate::gpu::TESS_TEXTURE_WIDTH;
                    relocated_x1 -= crate::gpu::TESS_TEXTURE_WIDTH;
                }
            }
        }
        for contour in contours {
            contour.vertex_index0 = primary_target
                .checked_add(contour.vertex_index0 - source_primary_base)
                .expect("split contour relocation overflow");
        }
        *base_instance = primary_target / segment_span;
        *spans = relocated;
    }
}

/// Complete allocation owner for the source `PathDraw` base plus the exact
/// already-translated draw.cpp geometry. `draw` is first so all source virtual
/// callbacks can recover the most-derived allocation from a `Draw*`.
#[repr(C)]
pub struct PathDrawAllocation {
    pub draw: PathDraw,
    path_ref: rcp<RiveRenderPath>,
    #[cfg(debug_assertions)]
    raw_path_mutation_id: u64,
    geometry: PreparedPathGeometry,
    image_texture: rcp<gpu::Texture>,
    gradient: rcp<crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::Gradient>,
    coverage_type: PathCoverageType,
    has_hairline_pass: bool,
    contour_directions: gpu::ContourDirections,
    path_fill_rule: FillRule,
    triangulator_reverse_triangles: bool,
    triangulator_negate_winding: bool,
    atlas_scale_factor: f32,
    path_id: u32,
    prepass_tess_location: u32,
    tess_location: u32,
    geometry_written: bool,
}

fn push_reverse_span_fragments(
    output: &mut Vec<crate::gpu::TessVertexSpan>,
    mut span: crate::gpu::TessVertexSpan,
    logical_x0: i32,
    logical_x1: i32,
    source_base: i32,
    reverse_end: i32,
) {
    let vertex_count = logical_x1 - logical_x0;
    let reverse_location = reverse_end - (logical_x0 - source_base);
    let mut y = ((reverse_location - 1) / crate::gpu::TESS_TEXTURE_WIDTH) as u32;
    let mut x0 = (reverse_location - 1) % crate::gpu::TESS_TEXTURE_WIDTH + 1;
    let mut x1 = x0 - vertex_count;
    loop {
        span.y = y as f32;
        span.set_ranges(x0, x1, -1, -1, f32::NAN);
        output.push(span);
        if x1 >= 0 {
            break;
        }
        y = y.wrapping_sub(1);
        x0 += crate::gpu::TESS_TEXTURE_WIDTH;
        x1 += crate::gpu::TESS_TEXTURE_WIDTH;
    }
}

fn push_forward_span_fragments(
    output: &mut Vec<crate::gpu::TessVertexSpan>,
    points: [[f32; 2]; 4],
    join_tangent: [f32; 2],
    logical_x0: i32,
    logical_x1: i32,
    parametric_segments: u32,
    contour_id: u32,
) {
    let mut y = logical_x0 / crate::gpu::TESS_TEXTURE_WIDTH;
    let mut x0 = logical_x0 % crate::gpu::TESS_TEXTURE_WIDTH;
    let mut x1 = x0 + logical_x1 - logical_x0;
    loop {
        output.push(crate::gpu::TessVertexSpan::without_reflection(
            points,
            join_tangent,
            y as f32,
            x0,
            x1,
            parametric_segments,
            1,
            1,
            contour_id,
        ));
        if x1 <= crate::gpu::TESS_TEXTURE_WIDTH {
            break;
        }
        y += 1;
        x0 -= crate::gpu::TESS_TEXTURE_WIDTH;
        x1 -= crate::gpu::TESS_TEXTURE_WIDTH;
    }
}

#[derive(Clone, Copy)]
struct SourceFillCurve {
    points: [Vec2D; 4],
    is_line: bool,
}

fn source_points_equal(a: Vec2D, b: Vec2D) -> bool {
    a.x.to_bits() == b.x.to_bits() && a.y.to_bits() == b.y.to_bits()
}

fn source_stroke_midpoint(closed: bool) -> [f32; 2] {
    [if closed { 1.0 } else { 0.0 }, 0.0]
}

fn source_line_cubic(start: Vec2D, end: Vec2D) -> [Vec2D; 4] {
    let one_third = |a: Vec2D, b: Vec2D| {
        Vec2D::new(
            (b.x - a.x).mul_add(1.0 / 3.0, a.x),
            (b.y - a.y).mul_add(1.0 / 3.0, a.y),
        )
    };
    [start, one_third(start, end), one_third(end, start), end]
}

fn transformed_cubic_segment_count(points: [Vec2D; 4], matrix: Mat2D) -> u32 {
    let mut batch = crate::draw::cubic_batch::CubicBatch::default();
    batch.resize(1, 1, false);
    batch.set_cubic(0, points);
    let mut counts = [0; 4];
    crate::draw::process_pieces(
        &batch,
        1,
        crate::gpu::PARAMETRIC_PRECISION as f32,
        matrix,
        &mut counts,
    );
    counts[0]
}

/// Forward midpoint-fan preparation with the source's bitwise contour-close
/// comparison. This intentionally retains zero-length lines and distinguishes
/// `-0` and NaN payloads exactly like the `uint64_t` bit-cast in draw.cpp.
fn build_source_fill_tessellation(path: &RawPath, matrix: Mat2D) -> Option<FillTessellation> {
    build_source_fill_tessellation_with_batch(path, matrix, &mut Default::default())
        .map(|(fill, _)| fill)
}

fn build_source_fill_tessellation_with_batch(
    path: &RawPath,
    matrix: Mat2D,
    batch: &mut crate::draw::cubic_batch::CubicBatch,
) -> Option<(FillTessellation, bool)> {
    let mut contours = Vec::<Vec<SourceFillCurve>>::new();
    let mut current_curves = Vec::new();
    let mut first = None;
    let mut current = None;
    let mut point_index = 0usize;
    let finish = |contours: &mut Vec<Vec<SourceFillCurve>>,
                  curves: &mut Vec<SourceFillCurve>,
                  first: &mut Option<Vec2D>,
                  current: &mut Option<Vec2D>| {
        if let (Some(start), Some(end)) = (*first, *current) {
            if !source_points_equal(start, end) {
                curves.push(SourceFillCurve {
                    points: source_line_cubic(end, start),
                    is_line: true,
                });
            }
            contours.push(core::mem::take(curves));
        }
        *first = None;
        *current = None;
    };
    for verb in path.verbs() {
        match verb {
            PathVerb::Move => {
                finish(&mut contours, &mut current_curves, &mut first, &mut current);
                let point = path.points()[point_index];
                point_index += 1;
                first = Some(point);
                current = Some(point);
            }
            PathVerb::Line => {
                let end = path.points()[point_index];
                point_index += 1;
                let start = current?;
                current_curves.push(SourceFillCurve {
                    points: source_line_cubic(start, end),
                    is_line: true,
                });
                current = Some(end);
            }
            PathVerb::Quad => {
                unreachable!("pinned draw.cpp requires RawPath quads converted to cubics")
            }
            PathVerb::Cubic => {
                let start = current?;
                let points = [
                    start,
                    path.points()[point_index],
                    path.points()[point_index + 1],
                    path.points()[point_index + 2],
                ];
                point_index += 3;
                current_curves.push(SourceFillCurve {
                    points,
                    is_line: false,
                });
                current = Some(points[3]);
            }
            PathVerb::Close => {}
        }
    }
    finish(&mut contours, &mut current_curves, &mut first, &mut current);
    if contours.is_empty() {
        return None;
    }
    // Collect all cubics before the numerical pass, in the source's four-wide
    // p0/p1 then p2/p3 blocks. Lines do not consume curve slots.
    let cubic_count = contours
        .iter()
        .flatten()
        .filter(|curve| !curve.is_line)
        .count();
    batch.resize(cubic_count, cubic_count, false);
    let mut cubic_index = 0;
    for curve in contours.iter().flatten().filter(|curve| !curve.is_line) {
        batch.set_cubic(cubic_index, curve.points);
        cubic_index += 1;
    }
    // The SIMD tail repeats the last authored cubic, including when scratch
    // retains blocks from a previous larger path.
    if cubic_count % 4 != 0 {
        let last = batch.cubic(cubic_count - 1);
        for index in cubic_count..(cubic_count + 3) / 4 * 4 {
            batch.set_cubic(index, last);
        }
    }
    let mut cubic_counts = std::mem::take(&mut batch.parametric_counts);
    cubic_counts.resize((cubic_count + 3) / 4 * 4, 0);
    crate::draw::process_pieces(
        batch,
        cubic_count,
        crate::gpu::PARAMETRIC_PRECISION as f32,
        matrix,
        &mut cubic_counts,
    );
    batch.parametric_counts = cubic_counts;
    let mut cubic_index = 0;
    let patch_span = crate::gpu::MIDPOINT_FAN_PATCH_SEGMENT_SPAN as u32;
    let mut spans = vec![crate::gpu::TessVertexSpan::without_reflection(
        [[0.0; 2]; 4],
        [0.0; 2],
        0.0,
        0,
        patch_span as i32,
        0,
        0,
        1,
        0,
    )];
    let mut contour_data = Vec::with_capacity(contours.len());
    let mut location = patch_span;
    let path_start = location;
    for (index, curves) in contours.iter().enumerate() {
        let contour_start = location;
        let mut endpoint_sum = Vec2D::new(0.0, 0.0);
        let counts = curves
            .iter()
            .map(|curve| {
                endpoint_sum.x += curve.points[3].x;
                endpoint_sum.y += curve.points[3].y;
                if curve.is_line {
                    1
                } else {
                    let count = batch.parametric_counts[cubic_index];
                    cubic_index += 1;
                    count
                }
            })
            .collect::<Vec<_>>();
        let reciprocal = 1.0 / curves.len() as f32;
        contour_data.push(crate::gpu::ContourData::new(
            [endpoint_sum.x * reciprocal, endpoint_sum.y * reciprocal],
            0,
            contour_start,
        ));
        let raw_vertex_count = counts.iter().sum::<u32>() + curves.len() as u32;
        let padding = (patch_span - raw_vertex_count % patch_span) % patch_span;
        for (curve_index, (curve, segments)) in curves.iter().zip(counts).enumerate() {
            let x0 = location;
            location += segments + 1 + u32::from(curve_index == 0) * padding;
            push_forward_span_fragments(
                &mut spans,
                curve.points.map(|point| [point.x, point.y]),
                if curve.is_line {
                    [0.0, 1.0]
                } else {
                    [0.0, 0.0]
                },
                x0 as i32,
                location as i32,
                segments,
                (index as u32 + 1) & crate::gpu::CONTOUR_ID_MASK,
            );
        }
    }
    if location == path_start {
        return None;
    }
    let geometry_spans = spans.split_off(1);
    let outer_aligned_location =
        location.next_multiple_of(crate::gpu::OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE as u32);
    if outer_aligned_location != location {
        push_forward_span_fragments(
            &mut spans,
            [[0.0; 2]; 4],
            [0.0, 0.0],
            location as i32,
            outer_aligned_location as i32,
            0,
            0,
        );
    }
    push_forward_span_fragments(
        &mut spans,
        [[0.0; 2]; 4],
        [0.0, 0.0],
        outer_aligned_location as i32,
        outer_aligned_location as i32 + 1,
        0,
        0,
    );
    spans.extend(geometry_spans);
    Some((
        FillTessellation {
            spans,
            path: crate::gpu::PathData::new(matrix, 0.0, 0.0),
            contours: contour_data,
            base_instance: 1,
            instance_count: (location - path_start) / patch_span,
        },
        cubic_count > 0,
    ))
}

#[inline]
fn contour_directions_code(directions: gpu::ContourDirections) -> u8 {
    match directions {
        gpu::ContourDirections::forward => 0,
        gpu::ContourDirections::reverse => 1,
        gpu::ContourDirections::reverseThenForward => 2,
        gpu::ContourDirections::forwardThenReverse => 3,
    }
}

/// Builds or reuses a cached object-space midpoint-fan fill tessellation on `render_path`.
///
/// Generational 2nd-sighting admission matches `m_cachedTriangulator`:
/// - Sighting 1 builds directly for `paint_matrix` without retaining cache memory (zero overhead
///   for single-frame renders and paths that mutate every frame).
/// - Sighting 2+ caches at the conservative quantized scale octave `2^ceil(log2(max_scale))`
///   (or scale-invariant `None` for straight-line-only paths), stamping the live `paint_matrix`
///   onto `fill.path` on every hit.
fn build_or_reuse_fill_tessellation(
    render_path: &RiveRenderPath,
    path: &RawPath,
    paint_matrix: Mat2D,
    directions: gpu::ContourDirections,
    batch: &mut crate::draw::cubic_batch::CubicBatch,
) -> Option<FillTessellation> {
    let mutation_id = render_path.getRawPathMutationID();
    let dir_code = contour_directions_code(directions);
    let max_scale = crate::draw::max_matrix_scale(paint_matrix);
    let cacheable_scale = max_scale.is_finite() && max_scale > 0.0 && max_scale <= 65_536.0;
    let octave = if cacheable_scale {
        max_scale.log2().ceil().clamp(-16.0, 16.0) as i16
    } else {
        0
    };

    if cacheable_scale {
        if let Some(entry) = render_path.m_cachedFillTessellation.borrow().as_ref() {
            if entry.mutation_id == mutation_id
                && entry.directions == dir_code
                && (entry.scale_octave.is_none() || entry.scale_octave == Some(octave))
            {
                #[cfg(test)]
                render_path
                    .m_fillCacheHits
                    .set(render_path.m_fillCacheHits.get().saturating_add(1));
                let mut fill = entry.fill.clone();
                fill.path = crate::gpu::PathData::new(paint_matrix, 0.0, 0.0);
                return Some(fill);
            }
        }
    }

    if !cacheable_scale || render_path.m_fillFirstSightingMutationID.get() != mutation_id {
        if render_path.m_fillFirstSightingMutationID.get() != mutation_id {
            render_path.m_fillFirstSightingMutationID.set(mutation_id);
            let mut slot = render_path.m_cachedFillTessellation.borrow_mut();
            if slot
                .as_ref()
                .is_some_and(|entry| entry.mutation_id != mutation_id)
            {
                slot.take();
            }
        }
        let (mut fill, _) = build_source_fill_tessellation_with_batch(path, paint_matrix, batch)?;
        apply_fill_directions(&mut fill, directions);
        return Some(fill);
    }

    // Sighting 2+: tessellate at conservative isotropic octave scale `2^octave >= max_scale`,
    // cache the object-space spans/contours, and stamp the live `paint_matrix` on `fill.path`.
    let octave_scale = 2.0_f32.powi(i32::from(octave));
    let octave_matrix = Mat2D([octave_scale, 0.0, 0.0, octave_scale, 0.0, 0.0]);
    let (mut fill, has_cubics) =
        build_source_fill_tessellation_with_batch(path, octave_matrix, batch)?;
    apply_fill_directions(&mut fill, directions);
    fill.path = crate::gpu::PathData::new(paint_matrix, 0.0, 0.0);
    *render_path.m_cachedFillTessellation.borrow_mut() = Some(
        crate::mechanical_port::source::renderer::src::rive_render_path_hpp::CachedFillTessellation {
            mutation_id,
            scale_octave: has_cubics.then_some(octave),
            directions: dir_code,
            fill: fill.clone(),
        },
    );
    Some(fill)
}

fn make_fill_single_sided_reverse(fill: &mut FillTessellation, negate_coverage: bool) {
    let base = fill.base_instance * gpu::kMidpointFanPatchSegmentSpan as u32;
    let vertex_count = fill.instance_count * gpu::kMidpointFanPatchSegmentSpan as u32;
    let end = base + vertex_count;
    let mut reversed_geometry = Vec::with_capacity(fill.spans.len());
    let mut previous = None;
    for mut span in fill
        .spans
        .iter()
        .copied()
        .filter(|span| span.contour_id_with_flags & crate::gpu::CONTOUR_ID_MASK != 0)
    {
        let (x0, x1) = span.x_range();
        let logical_x0 = span.y as i32 * crate::gpu::TESS_TEXTURE_WIDTH + x0;
        if previous == Some(logical_x0) {
            continue;
        }
        previous = Some(logical_x0);
        if negate_coverage {
            span.contour_id_with_flags |= crate::gpu::NEGATE_PATH_FILL_COVERAGE_FLAG;
        }
        push_reverse_span_fragments(
            &mut reversed_geometry,
            span,
            logical_x0,
            logical_x0 + x1 - x0,
            base as i32,
            end as i32,
        );
    }
    for contour in &mut fill.contours {
        contour.vertex_index0 = base + end - contour.vertex_index0 - 1;
    }
    let mut reversed = Vec::with_capacity(reversed_geometry.len() + 3);
    reversed.push(crate::gpu::TessVertexSpan::without_reflection(
        [[0.0; 2]; 4],
        [0.0; 2],
        0.0,
        0,
        base as i32,
        0,
        0,
        1,
        0,
    ));
    let outer_aligned_end = end.next_multiple_of(gpu::OuterCubicPatchSegmentSpanPlusBowtie);
    if outer_aligned_end != end {
        push_forward_span_fragments(
            &mut reversed,
            [[0.0; 2]; 4],
            [0.0; 2],
            end as i32,
            outer_aligned_end as i32,
            0,
            0,
        );
    }
    push_forward_span_fragments(
        &mut reversed,
        [[0.0; 2]; 4],
        [0.0; 2],
        outer_aligned_end as i32,
        outer_aligned_end as i32 + 1,
        0,
        0,
    );
    reversed.extend(reversed_geometry);
    fill.spans = reversed;
}

#[repr(C)]
pub struct ImageRectDrawAllocation {
    pub draw: ImageRectDraw,
    image_texture: rcp<gpu::Texture>,
    gradient: rcp<super::gradient_hpp::Gradient>,
}

#[repr(C)]
pub struct ImageMeshDrawAllocation {
    pub draw: ImageMeshDraw,
    image_texture: rcp<gpu::Texture>,
    vertex_buffer: rcp<MechanicalRenderBuffer>,
    uv_buffer: rcp<MechanicalRenderBuffer>,
    index_buffer: rcp<MechanicalRenderBuffer>,
}

/// Frame-ordered complete allocations corresponding to source block-allocated
/// `Draw` objects. The enum owns the most-derived allocation while the
/// mechanical RenderContext receives only its source `DrawUniquePtr` view.
pub enum MechanicalDrawOwner {
    Path(Box<PathDrawAllocation>),
    ImageRect(Box<ImageRectDrawAllocation>),
    ImageMesh(Box<ImageMeshDrawAllocation>),
    ClipReset(Box<ClipReset>),
}

impl MechanicalDrawOwner {
    pub fn draw_ptr(&mut self) -> *mut Draw {
        match self {
            Self::Path(owner) => owner.draw_ptr(),
            Self::ImageRect(owner) => owner.draw_ptr(),
            Self::ImageMesh(owner) => owner.draw_ptr(),
            Self::ClipReset(owner) => core::ptr::addr_of_mut!(owner.base),
        }
    }
}

impl PathDrawAllocation {
    pub fn draw_ptr(&mut self) -> *mut Draw {
        core::ptr::addr_of_mut!(self.draw.base)
    }

    pub fn coverageType(&self) -> PathCoverageType {
        self.coverage_type
    }
    pub fn contourDirections(&self) -> gpu::ContourDirections {
        self.contour_directions
    }
    pub fn isFeatheredFill(&self) -> bool {
        self.draw.featherRadius() != 0.0 && !self.draw.isStroke()
    }
    pub fn isStrokeOrFeather(&self) -> bool {
        self.draw.strokeRadius().to_bits() | self.draw.featherRadius().to_bits() != 0
    }
    pub fn isOutermostClipUpdate(&self) -> bool {
        (self.draw.base.combined_draw_contents
            & (gpu::DrawContents::clipUpdate | gpu::DrawContents::activeClip))
            == gpu::DrawContents::clipUpdate
    }
    pub fn needsBorrowedCoveragePrepass(&self) -> bool {
        debug_assert_eq!(self.coverage_type, PathCoverageType::clockwiseAtomic);
        !self.draw.isStroke() && !self.isOutermostClipUpdate()
    }
    pub fn pathFillRule(&self) -> FillRule {
        self.path_fill_rule
    }
    pub fn triangulatorReverseTriangles(&self) -> bool {
        self.triangulator_reverse_triangles
    }
    pub fn triangulatorNegateWinding(&self) -> bool {
        self.triangulator_negate_winding
    }
    pub fn triangulator(&self) -> Option<&crate::gr_triangulator::InnerFanTriangulator> {
        match &self.geometry {
            PreparedPathGeometry::Interior(interior) => Some(&interior.triangulator),
            PreparedPathGeometry::MidpointFan(_) | PreparedPathGeometry::Stroke(_) => None,
        }
    }
}

// These queries are public on source `PathDraw`, including after a `Draw*` has
// been concretely downcast to `PathDraw*`. Every PathDraw constructed by this
// module is the offset-zero first field of PathDrawAllocation, so recover the
// complete source-shaped owner for state that is not part of the GPU-facing
// prefix.
impl PathDraw {
    /// Zero triangles in either triangulation mode. Outer cubic patches also
    /// cover interior triangles (and flat-edge AA), matching upstream's proxy.
    pub fn isEmpty(&self) -> bool {
        (self.base.resource_counts.midpointFanTessVertexCount
            | self.base.resource_counts.outerCubicTessVertexCount)
            == 0
    }
    pub fn calculatePixelBounds(
        matrix: Mat2D,
        path: &RiveRenderPath,
        paint: &dyn RiveRenderPaintContract,
        inkbleed: bool,
    ) -> IAABB {
        let mut stroke = paint.getIsStroked().then(|| paint.getStrokeParams());
        if let Some(params) = stroke.as_mut() {
            match params.position {
                nux_render_api::StrokePosition::Inside => stroke = None,
                nux_render_api::StrokePosition::Center => {}
                nux_render_api::StrokePosition::Outside => {
                    params.position = nux_render_api::StrokePosition::Center;
                    params.thickness *= 2.0;
                }
            }
        }
        path.calculatePixelBounds(
            matrix,
            stroke.as_ref(),
            paint.getFeather(),
            inkbleed && paint.getType() != gpu::PaintType::clipUpdate,
        )
    }
    fn allocation(&self) -> &PathDrawAllocation {
        unsafe { &*(self as *const PathDraw).cast::<PathDrawAllocation>() }
    }

    pub fn coverageType(&self) -> PathCoverageType {
        self.allocation().coverageType()
    }
    pub fn contourDirections(&self) -> gpu::ContourDirections {
        self.allocation().contourDirections()
    }
    pub fn isFeatheredFill(&self) -> bool {
        self.allocation().isFeatheredFill()
    }
    pub fn isStrokeOrFeather(&self) -> bool {
        self.allocation().isStrokeOrFeather()
    }
    pub fn isOutermostClipUpdate(&self) -> bool {
        self.allocation().isOutermostClipUpdate()
    }
    pub fn needsBorrowedCoveragePrepass(&self) -> bool {
        self.allocation().needsBorrowedCoveragePrepass()
    }
    pub fn triangulator(&self) -> Option<&crate::gr_triangulator::InnerFanTriangulator> {
        self.allocation().triangulator()
    }
    pub fn pathFillRule(&self) -> FillRule {
        self.allocation().pathFillRule()
    }
    pub fn triangulatorReverseTriangles(&self) -> bool {
        self.allocation().triangulatorReverseTriangles()
    }
    pub fn triangulatorNegateWinding(&self) -> bool {
        self.allocation().triangulatorNegateWinding()
    }
}

impl ImageRectDrawAllocation {
    pub fn draw_ptr(&mut self) -> *mut Draw {
        core::ptr::addr_of_mut!(self.draw.base)
    }
}

impl ImageMeshDrawAllocation {
    pub fn draw_ptr(&mut self) -> *mut Draw {
        core::ptr::addr_of_mut!(self.draw.base)
    }
}

unsafe fn release_plain_draw(_: *mut Draw) {}

unsafe fn release_path_draw(draw: *mut Draw) {
    let owner = unsafe { &mut *path_allocation(draw) };
    owner.image_texture.operator_assign_null();
    unsafe {
        (&*owner.path_ref.get()).unlockRawPathMutations();
    }
    owner.path_ref.operator_assign_null();
    owner.gradient.operator_assign_null();
}

unsafe fn release_image_rect(draw: *mut Draw) {
    let owner = unsafe { &mut *draw.cast::<ImageRectDrawAllocation>() };
    owner.image_texture.operator_assign_null();
    owner.gradient.operator_assign_null();
}

unsafe fn allocate_image_rect_resources(draw: *mut Draw, flush: *mut LogicalFlush) -> bool {
    if !unsafe { allocate_plain_draw(draw, flush) } {
        return false;
    }
    let owner = unsafe { &mut *draw.cast::<ImageRectDrawAllocation>() };
    owner.gradient.get().is_null()
        || unsafe {
            (&mut *flush)
                .allocateGradientExecutable(owner.gradient.get(), &mut owner.draw.ramp_location)
        }
}

unsafe fn release_image_mesh(draw: *mut Draw) {
    let owner = unsafe { &mut *draw.cast::<ImageMeshDrawAllocation>() };
    owner.image_texture.operator_assign_null();
    owner.vertex_buffer.operator_assign_null();
    owner.uv_buffer.operator_assign_null();
    owner.index_buffer.operator_assign_null();
    owner.draw.instances = None;
}

unsafe fn allocate_plain_draw(_: *mut Draw, _: *mut LogicalFlush) -> bool {
    true
}

unsafe fn allocate_path_resources(draw: *mut Draw, flush: *mut LogicalFlush) -> bool {
    let owner = unsafe { &mut *path_allocation(draw) };
    let flush_ref = unsafe { &mut *flush };
    #[cfg(debug_assertions)]
    debug_assert_eq!(owner.raw_path_mutation_id, unsafe {
        (&*owner.path_ref.get()).getRawPathMutationID()
    });
    debug_assert!(!unsafe { (&*owner.path_ref.get()).getRawPath() }
        .verbs()
        .is_empty());
    if !owner.gradient.get().is_null()
        && !unsafe {
            flush_ref.allocateGradientExecutable(
                owner.gradient.get(),
                core::ptr::addr_of_mut!(owner.draw.base.simple_paint_value.colorRampLocation),
            )
        }
    {
        return false;
    }

    let is_outermost_clip_update =
        (owner.draw.base.combined_draw_contents.0 & gpu::DrawContents::clipUpdate.0) != 0
            && (owner.draw.base.combined_draw_contents.0 & gpu::DrawContents::activeClip.0) == 0;
    if owner.coverage_type != PathCoverageType::featherAtlas
        && (owner.coverage_type != PathCoverageType::clockwiseAtomic || is_outermost_clip_update)
    {
        return true;
    }

    const PADDING: i32 = 2;
    let frame = flush_ref.frameDescriptor();
    let visible = IAABB::MakeWH(frame.renderTargetWidth, frame.renderTargetHeight)
        .intersect(owner.draw.base.pixel_bounds);
    let width = (visible.right - visible.left).max(0) as u32;
    let height = (visible.bottom - visible.top).max(0) as u32;
    if owner.coverage_type == PathCoverageType::featherAtlas {
        let atlas_width = (width as f32 * owner.atlas_scale_factor).ceil() as u16;
        let atlas_height = (height as f32 * owner.atlas_scale_factor).ceil() as u16;
        let mut x = 0;
        let mut y = 0;
        let mut scissor = AABBu16::default();
        if !unsafe {
            flush_ref.allocateFeatherAtlasDrawExecutable(
                &mut owner.draw,
                atlas_width,
                atlas_height,
                PADDING as u16,
                &mut x,
                &mut y,
                &mut scissor,
            )
        } {
            return false;
        }
        owner.draw.feather_atlas_transform.scaleFactor = owner.atlas_scale_factor;
        owner.draw.feather_atlas_transform.translateX =
            x as f32 - visible.left as f32 * owner.atlas_scale_factor;
        owner.draw.feather_atlas_transform.translateY =
            y as f32 - visible.top as f32 * owner.atlas_scale_factor;
        owner.draw.feather_atlas_scissor = scissor;
        owner.draw.feather_atlas_scissor_enabled = visible != owner.draw.base.pixel_bounds;
    } else {
        let coverage_width = (width + (PADDING * 2) as u32).next_multiple_of(32);
        let coverage_height = (height + (PADDING * 2) as u32).next_multiple_of(32);
        let length = coverage_width as usize * coverage_height as usize;
        let offset = flush_ref.allocateCoverageBufferRangeExecutable(length);
        if offset == usize::MAX {
            return false;
        }
        owner.draw.coverage_buffer_range.offset = offset as u32;
        owner.draw.coverage_buffer_range.pitch = coverage_width;
        owner.draw.coverage_buffer_range.offsetX = -visible.left as f32 + PADDING as f32;
        owner.draw.coverage_buffer_range.offsetY = -visible.top as f32 + PADDING as f32;
    }
    true
}

unsafe fn path_allocation(draw: *mut Draw) -> *mut PathDrawAllocation {
    draw.cast::<PathDrawAllocation>()
}

unsafe fn count_path_subpasses(draw: *mut Draw, features: &gpu::PlatformFeatures) {
    let owner = unsafe { &mut *path_allocation(draw) };
    let interior = matches!(&owner.geometry, PreparedPathGeometry::Interior(_));
    let is_outermost_clip_update = (owner.draw.base.combined_draw_contents
        & (gpu::DrawContents::clipUpdate | gpu::DrawContents::activeClip))
        == gpu::DrawContents::clipUpdate;
    owner.draw.base.prepass_count = 0;
    owner.draw.base.subpass_count = match owner.coverage_type {
        PathCoverageType::featherAtlas => 1,
        PathCoverageType::pixelLocalStorage => {
            if interior {
                2
            } else {
                1
            }
        }
        PathCoverageType::clockwise => {
            if interior {
                3
            } else {
                1
            }
        }
        PathCoverageType::clockwiseAtomic => {
            let subpass_count = if interior { 2 } else { 1 };
            if !owner.draw.isStroke() && !is_outermost_clip_update {
                owner.draw.base.prepass_count = subpass_count;
            }
            subpass_count
        }
        PathCoverageType::depthStencil => {
            if owner.draw.isStroke()
                || ((owner.draw.base.combined_draw_contents
                    & (gpu::DrawContents::clipUpdate | gpu::DrawContents::activeClip))
                    == (gpu::DrawContents::clipUpdate | gpu::DrawContents::activeClip))
            {
                1
            } else if (owner.draw.base.combined_draw_contents.0 & gpu::DrawContents::evenOddFill.0)
                != 0
            {
                2
            } else if features.supportsPipelineDynamicState {
                1
            } else {
                3
            }
        }
    };
    if owner.coverage_type == PathCoverageType::depthStencil
        && owner.draw.base.isOpaque()
        && (owner.draw.base.combined_draw_contents.0
            & (gpu::DrawContents::activeClip | gpu::DrawContents::clipUpdate).0)
            == 0
    {
        owner.draw.base.prepass_count = owner.draw.base.subpass_count;
        owner.draw.base.subpass_count = 0;
    }
    if owner.has_hairline_pass {
        owner.draw.base.subpass_count += 1;
    }
    let pass_count = (owner.draw.base.prepass_count + owner.draw.base.subpass_count) as usize;
    assert!(pass_count <= Draw::MaxSubpassCount);
    owner.draw.base.pass_draw_contents[..pass_count].fill(owner.draw.base.combined_draw_contents);
    if owner.has_hairline_pass {
        owner.draw.base.pass_draw_contents[pass_count - 1] &= !gpu::DrawContents::opaquePaint;
    }
}

fn convert_span(span: crate::gpu::TessVertexSpan) -> gpu::TessVertexSpan {
    gpu::TessVertexSpan {
        pts: span
            .points
            .map(|point| nux_render_api::Vec2D::new(point[0], point[1])),
        joinTangent: nux_render_api::Vec2D::new(span.join_tangent[0], span.join_tangent[1]),
        y: span.y,
        reflectionY: span.reflection_y,
        x0x1: span.x0_x1,
        reflectionX0X1: span.reflection_x0_x1,
        segmentCounts: span.segment_counts,
        contourIDWithFlags: span.contour_id_with_flags,
    }
}

unsafe fn write_path_geometry(owner: &mut PathDrawAllocation, flush: *mut LogicalFlush) {
    if owner.geometry_written {
        return;
    }
    let flush = unsafe { &mut *flush };
    let contour_id_offset = flush.m_current_contour_id;
    let contours = match &owner.geometry {
        PreparedPathGeometry::MidpointFan(fill) => fill.contours.as_slice(),
        PreparedPathGeometry::Stroke(stroke) => stroke.tessellation.contours.as_slice(),
        PreparedPathGeometry::Interior(interior) => interior.contours.as_slice(),
    };
    let contour_count = contours.len() as u32;
    flush.m_current_contour_id = flush
        .m_current_contour_id
        .checked_add(contour_count)
        .expect("contour ID overflow");
    let context = unsafe { flush.m_ctx.as_mut() };
    for contour in contours {
        unsafe {
            context.m_contour_data.emplace_back(gpu::ContourData::new(
                nux_render_api::Vec2D::new(contour.midpoint[0], contour.midpoint[1]),
                owner.path_id,
                contour.vertex_index0,
            ))
        };
    }

    let spans = match &mut owner.geometry {
        PreparedPathGeometry::MidpointFan(fill) => &mut fill.spans,
        PreparedPathGeometry::Stroke(stroke) => &mut stroke.tessellation.spans,
        PreparedPathGeometry::Interior(interior) => &mut interior.spans,
    };
    // Source LogicalFlush owns the three global tessellation-padding spans.
    // Geometry owners carry contour-ID-0 spans for the generic CPU path, but
    // publishing them here once per draw would exceed the source-sized mapping.
    for span in spans
        .iter_mut()
        .filter(|span| span.contour_id_with_flags & crate::gpu::CONTOUR_ID_MASK != 0)
    {
        let local_contour_id = span.contour_id_with_flags & crate::gpu::CONTOUR_ID_MASK;
        if local_contour_id != 0 {
            let global_contour_id = local_contour_id
                .checked_add(contour_id_offset)
                .expect("contour ID relocation overflow");
            debug_assert!(global_contour_id as usize <= gpu::kMaxContourID);
            span.contour_id_with_flags =
                (span.contour_id_with_flags & !crate::gpu::CONTOUR_ID_MASK) | global_contour_id;
        }
        unsafe { context.m_tess_span_data.emplace_back(convert_span(*span)) };
    }
    owner.geometry_written = true;
}

unsafe fn push_interior_triangles(
    draw: *const PathDraw,
    path_id: u32,
    winding: gpu::WindingFaces,
    writer: *mut gpu::WriteOnlyMappedMemory<gpu::TriangleVertex>,
) -> usize {
    let owner = unsafe { &*draw.cast::<PathDrawAllocation>() };
    let PreparedPathGeometry::Interior(interior) = &owner.geometry else {
        return 0;
    };
    let faces = if winding == gpu::WindingFaces::negative {
        crate::gr_triangulator::WindingFaces::Negative
    } else if winding == gpu::WindingFaces::positive {
        crate::gr_triangulator::WindingFaces::Positive
    } else {
        crate::gr_triangulator::WindingFaces::All
    };
    let triangles = interior.triangulator.triangles(
        path_id as u16,
        interior.path_fill_rule,
        interior.triangulator_reverse_triangles,
        interior.triangulator_negate_winding,
        faces,
    );
    for vertex in &triangles {
        unsafe {
            (&mut *writer).emplace_back(gpu::TriangleVertex {
                m_point: nux_render_api::Vec2D::new(vertex.point[0], vertex.point[1]),
                m_weight_pathID: vertex.weight_path_id,
            })
        };
    }
    triangles.len()
}

unsafe fn push_path(
    draw: *mut Draw,
    flush: *mut LogicalFlush,
    subpass: i32,
    z_index: u32,
) -> *mut gpu::DrawBatch {
    let owner = unsafe { &mut *path_allocation(draw) };
    let flush_ref = unsafe { &mut *flush };
    let mut tess_vertex_count = owner.geometry.tess_vertex_count();
    debug_assert!(!owner.draw.isEmpty());
    let subpass_draw_contents = owner.draw.base.subpassDrawContents(subpass);
    if owner.path_id == 0 {
        owner.path_id = unsafe { flush_ref.pushPathExecutable(&owner.draw, z_index) };
    }
    let interior = matches!(&owner.geometry, PreparedPathGeometry::Interior(_));
    match owner.coverage_type {
        PathCoverageType::pixelLocalStorage | PathCoverageType::clockwise => {
            let main_subpass = if owner.coverage_type == PathCoverageType::clockwise && interior {
                1
            } else {
                0
            };
            if subpass == main_subpass {
                owner.tess_location = if interior {
                    flush_ref.allocateOuterCubicTessVerticesExecutable(tess_vertex_count)
                } else {
                    flush_ref.allocateMidpointFanTessVerticesExecutable(tess_vertex_count)
                };
                owner.geometry.relocate_to(owner.tess_location);
                unsafe { write_path_geometry(owner, flush) };
                if interior {
                    unsafe {
                        flush_ref.pushOuterCubicsDrawExecutable(
                            &owner.draw,
                            gpu::DrawType::outerCurvePatches,
                            subpass_draw_contents,
                            tess_vertex_count,
                            owner.tess_location,
                            gpu::ShaderMiscFlags::none,
                        )
                    }
                } else {
                    let draw_type = if owner.draw.featherRadius() != 0.0 && !owner.draw.isStroke() {
                        gpu::DrawType::midpointFanCenterAAPatches
                    } else {
                        gpu::DrawType::midpointFanPatches
                    };
                    unsafe {
                        flush_ref.pushMidpointFanDrawExecutable(
                            &owner.draw,
                            draw_type,
                            subpass_draw_contents,
                            tess_vertex_count,
                            owner.tess_location,
                            gpu::ShaderMiscFlags::none,
                        )
                    }
                }
            } else {
                let winding = if owner.coverage_type == PathCoverageType::clockwise {
                    if subpass == 0 {
                        gpu::WindingFaces::negative
                    } else {
                        gpu::WindingFaces::positive
                    }
                } else {
                    gpu::WindingFaces::all
                };
                unsafe {
                    flush_ref.pushInteriorTriangulationDrawExecutable(
                        &owner.draw,
                        subpass_draw_contents,
                        owner.path_id,
                        winding,
                        if subpass == 0 {
                            gpu::ShaderMiscFlags::borrowedCoveragePass
                        } else {
                            gpu::ShaderMiscFlags::none
                        },
                        #[cfg(debug_assertions)]
                        core::ptr::null_mut(),
                    )
                }
            }
        }
        PathCoverageType::clockwiseAtomic => {
            if owner.draw.base.prepass_count != 0 {
                debug_assert_eq!(owner.draw.base.prepass_count, owner.draw.base.subpass_count);
                debug_assert_eq!(tess_vertex_count & 1, 0);
                tess_vertex_count /= 2;
            }
            match subpass {
                -1 => {
                    debug_assert!(!owner.draw.isStroke());
                    owner.prepass_tess_location = if interior {
                        flush_ref.allocateOuterCubicTessVerticesExecutable(tess_vertex_count)
                    } else {
                        flush_ref.allocateMidpointFanTessVerticesExecutable(tess_vertex_count)
                    };
                    if interior {
                        unsafe {
                            flush_ref.pushOuterCubicsDrawExecutable(
                                &owner.draw,
                                gpu::DrawType::outerCurvePatches,
                                subpass_draw_contents,
                                tess_vertex_count,
                                owner.prepass_tess_location,
                                gpu::ShaderMiscFlags::borrowedCoveragePass,
                            )
                        }
                    } else {
                        unsafe {
                            flush_ref.pushMidpointFanDrawExecutable(
                                &owner.draw,
                                if owner.isFeatheredFill() {
                                    gpu::DrawType::midpointFanCenterAAPatches
                                } else {
                                    gpu::DrawType::midpointFanPatches
                                },
                                subpass_draw_contents,
                                tess_vertex_count,
                                owner.prepass_tess_location,
                                gpu::ShaderMiscFlags::borrowedCoveragePass,
                            )
                        }
                    }
                }
                0 => {
                    owner.tess_location = if interior {
                        flush_ref.allocateOuterCubicTessVerticesExecutable(tess_vertex_count)
                    } else {
                        flush_ref.allocateMidpointFanTessVerticesExecutable(tess_vertex_count)
                    };
                    if owner.draw.base.prepass_count != 0 {
                        debug_assert_ne!(owner.prepass_tess_location, 0);
                        owner.geometry.relocate_split_borrowed_coverage(
                            owner.tess_location,
                            owner.prepass_tess_location,
                            tess_vertex_count,
                            owner.contour_directions,
                        );
                    } else {
                        owner.geometry.relocate_to(owner.tess_location);
                    }
                    unsafe { write_path_geometry(owner, flush) };
                    if interior {
                        unsafe {
                            flush_ref.pushOuterCubicsDrawExecutable(
                                &owner.draw,
                                gpu::DrawType::outerCurvePatches,
                                subpass_draw_contents,
                                tess_vertex_count,
                                owner.tess_location,
                                gpu::ShaderMiscFlags::none,
                            )
                        }
                    } else {
                        let draw_type =
                            if owner.draw.featherRadius() != 0.0 && !owner.draw.isStroke() {
                                gpu::DrawType::midpointFanCenterAAPatches
                            } else {
                                gpu::DrawType::midpointFanPatches
                            };
                        unsafe {
                            flush_ref.pushMidpointFanDrawExecutable(
                                &owner.draw,
                                draw_type,
                                subpass_draw_contents,
                                tess_vertex_count,
                                owner.tess_location,
                                gpu::ShaderMiscFlags::none,
                            )
                        }
                    }
                }
                -2 | 1 => unsafe {
                    flush_ref.pushInteriorTriangulationDrawExecutable(
                        &owner.draw,
                        subpass_draw_contents,
                        owner.path_id,
                        if owner.draw.base.prepass_count == 0 {
                            gpu::WindingFaces::all
                        } else if subpass < 0 {
                            gpu::WindingFaces::negative
                        } else {
                            gpu::WindingFaces::positive
                        },
                        if subpass < 0 {
                            gpu::ShaderMiscFlags::borrowedCoveragePass
                        } else {
                            gpu::ShaderMiscFlags::none
                        },
                        #[cfg(debug_assertions)]
                        core::ptr::null_mut(),
                    )
                },
                _ => core::ptr::null_mut(),
            }
        }
        PathCoverageType::depthStencil => {
            debug_assert!(
                owner.draw.base.prepass_count == 0
                    || owner.draw.base.subpass_count == i32::from(owner.has_hairline_pass)
            );
            let pass_count = owner.draw.base.prepass_count + owner.draw.base.subpass_count
                - i32::from(owner.has_hairline_pass);
            let pass_index = subpass + owner.draw.base.prepass_count;
            if pass_index == 0 {
                owner.tess_location = if interior {
                    flush_ref.allocateOuterCubicTessVerticesExecutable(tess_vertex_count)
                } else {
                    flush_ref.allocateMidpointFanTessVerticesExecutable(tess_vertex_count)
                };
                owner.geometry.relocate_to(owner.tess_location);
                unsafe { write_path_geometry(owner, flush) };
            }
            if owner.has_hairline_pass && pass_index == pass_count {
                debug_assert!(!interior);
                return unsafe {
                    flush_ref.pushMidpointFanDrawExecutable(
                        &owner.draw,
                        gpu::DrawType::depthAAOuterHairline,
                        subpass_draw_contents,
                        tess_vertex_count,
                        owner.tess_location,
                        gpu::ShaderMiscFlags::none,
                    )
                };
            }
            debug_assert!((1..=3).contains(&pass_count));
            debug_assert!(pass_index < pass_count);
            if interior {
                let draw_type = if pass_count == 1 {
                    if (owner.draw.base.combined_draw_contents
                        & (gpu::DrawContents::clipUpdate | gpu::DrawContents::activeClip))
                        == (gpu::DrawContents::clipUpdate | gpu::DrawContents::activeClip)
                    {
                        gpu::DrawType::stencilOuterCubicWinding
                    } else {
                        gpu::DrawType::stencilDynamicOuterCubics
                    }
                } else if pass_count == 2 {
                    [
                        gpu::DrawType::stencilOuterCubicWinding,
                        gpu::DrawType::stencilOuterCubicCover,
                    ][pass_index as usize]
                } else {
                    [
                        gpu::DrawType::stencilOuterCubicBorrowedCoverage,
                        gpu::DrawType::stencilOuterCubics,
                        gpu::DrawType::stencilOuterCubicReset,
                    ][pass_index as usize]
                };
                return unsafe {
                    flush_ref.pushOuterCubicsDrawExecutable(
                        &owner.draw,
                        draw_type,
                        subpass_draw_contents,
                        tess_vertex_count,
                        owner.tess_location,
                        gpu::ShaderMiscFlags::none,
                    )
                };
            }
            let draw_type = if pass_count == 1 {
                if owner.draw.isStroke() {
                    if flush_ref.frameDescriptor().inkbleedOverride {
                        gpu::DrawType::depthAAStrokes
                    } else {
                        gpu::DrawType::depthStrokes
                    }
                } else if (owner.draw.base.combined_draw_contents
                    & (gpu::DrawContents::clipUpdate | gpu::DrawContents::activeClip))
                    == (gpu::DrawContents::clipUpdate | gpu::DrawContents::activeClip)
                {
                    gpu::DrawType::stencilMidpointFanWinding
                } else {
                    gpu::DrawType::stencilDynamicMidpointFans
                }
            } else if pass_count == 2 {
                [
                    gpu::DrawType::stencilMidpointFanWinding,
                    gpu::DrawType::stencilMidpointFanCover,
                ][pass_index as usize]
            } else {
                [
                    gpu::DrawType::stencilMidpointFanBorrowedCoverage,
                    gpu::DrawType::stencilMidpointFans,
                    gpu::DrawType::stencilMidpointFanReset,
                ][pass_index as usize]
            };
            unsafe {
                flush_ref.pushMidpointFanDrawExecutable(
                    &owner.draw,
                    draw_type,
                    subpass_draw_contents,
                    tess_vertex_count,
                    owner.tess_location,
                    gpu::ShaderMiscFlags::none,
                )
            }
        }
        PathCoverageType::featherAtlas => unsafe {
            flush_ref.pushFeatherAtlasBlitExecutable(
                &mut owner.draw,
                subpass_draw_contents,
                owner.path_id,
            )
        },
    }
}

unsafe fn push_feather_atlas(
    draw: *mut PathDraw,
    flush: *mut LogicalFlush,
    tess_vertex_count: *mut u32,
    tess_base_vertex: *mut u32,
) {
    let owner = unsafe { &mut *draw.cast::<PathDrawAllocation>() };
    let count = owner.geometry.tess_vertex_count();
    unsafe { *tess_vertex_count = count };
    debug_assert!(!owner.draw.isEmpty());
    let flush_ref = unsafe { &mut *flush };
    let location = if matches!(&owner.geometry, PreparedPathGeometry::Interior(_)) {
        flush_ref.allocateOuterCubicTessVerticesExecutable(count)
    } else {
        flush_ref.allocateMidpointFanTessVerticesExecutable(count)
    };
    owner.tess_location = location;
    unsafe { *tess_base_vertex = location };
    owner.geometry.relocate_to(location);
    unsafe { write_path_geometry(owner, flush) };
}

unsafe fn push_image_rect(
    draw: *mut Draw,
    flush: *mut LogicalFlush,
    subpass: i32,
    z_index: u32,
) -> *mut gpu::DrawBatch {
    let subpass_draw_contents = unsafe { (&*draw).subpassDrawContents(subpass) };
    debug_assert_eq!(subpass, 0);
    unsafe {
        (&mut *flush).pushImageRectDrawExecutable(
            draw.cast::<ImageRectDraw>(),
            subpass_draw_contents,
            z_index,
        )
    }
}

unsafe fn push_image_mesh(
    draw: *mut Draw,
    flush: *mut LogicalFlush,
    subpass: i32,
    z_index: u32,
) -> *mut gpu::DrawBatch {
    let subpass_draw_contents = unsafe { (&*draw).subpassDrawContents(subpass) };
    debug_assert_eq!(subpass, 0);
    unsafe {
        (&mut *flush).pushImageMeshDrawExecutable(
            draw.cast::<ImageMeshDraw>(),
            subpass_draw_contents,
            z_index,
        )
    }
}

unsafe fn push_clip_reset(
    draw: *mut Draw,
    flush: *mut LogicalFlush,
    subpass: i32,
    z_index: u32,
) -> *mut gpu::DrawBatch {
    let subpass_draw_contents = unsafe { (&*draw).subpassDrawContents(subpass) };
    debug_assert_eq!(subpass, 0);
    unsafe {
        (&mut *flush).pushClipResetDrawExecutable(
            draw.cast::<ClipReset>(),
            subpass_draw_contents,
            z_index,
        )
    }
}

fn base_draw(
    draw_type: DrawObjectType,
    pixel_bounds: IAABB,
    paint_matrix: Mat2D,
    image_matrix: Option<Mat2D>,
    blend_mode: BlendMode,
    additiveness: f32,
    image_texture: *mut gpu::Texture,
    image_sampler: crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler,
    combined_draw_contents: gpu::DrawContents,
    clip_id: u32,
    scissor: Option<AABBu16>,
) -> Draw {
    let mut draw = Draw::new();
    draw.release_refs = release_plain_draw;
    // Image and clip-reset draws keep Draw's default countSubpasses, as upstream.
    draw.allocate_resources = allocate_plain_draw;
    draw.draw_type = draw_type;
    draw.pixel_bounds = pixel_bounds;
    draw.clipped_pixel_bounds = pixel_bounds;
    draw.paint_matrix = paint_matrix;
    draw.image_matrix = image_matrix.unwrap_or(paint_matrix);
    draw.blend_mode = blend_mode;
    draw.additiveness = additiveness.max(0.0).min(1.0);
    draw.image_texture = image_texture;
    draw.image_sampler = image_sampler;
    draw.combined_draw_contents = combined_draw_contents;
    if blend_mode != BlendMode::SrcOver {
        draw.combined_draw_contents |= gpu::DrawContents::advancedBlend;
    }
    draw.setClipID(clip_id);
    draw.scissor_rect = scissor;
    draw
}

pub(crate) fn color_modulate(value: u32, color: u32, opacity: f32) -> u32 {
    let alpha = ((value >> 24) as f32 / 255.0) * ((color >> 24) as f32 / 255.0) * opacity;
    let upper = if alpha < 1.0 { alpha } else { 1.0 };
    let alpha = if 0.0 < upper { upper } else { 0.0 };
    let mul8 = |shift: u32| (((value >> shift) & 255) * ((color >> shift) & 255) + 127) / 255;
    (((255.0 * alpha).round() as u32) << 24) | (mul8(16) << 16) | (mul8(8) << 8) | mul8(0)
}

pub(crate) fn color_modulate_opacity(value: u32, opacity: f32) -> u32 {
    let source_alpha = (value >> 24) as f32 / 255.0;
    let opacity = source_alpha * opacity;
    // Preserve std::max(0, std::min(1, opacity)), including NaN selecting 1.
    let upper = if opacity < 1.0 { opacity } else { 1.0 };
    let alpha = if 0.0 < upper { upper } else { 0.0 };
    (value & 0x00ff_ffff) | (((255.0 * alpha).round() as u32) << 24)
}

fn contour_directions_for_path(
    path: &RawPath,
    matrix: Mat2D,
    initial_fill_rule: FillRule,
    is_stroke: bool,
    coverage_type: PathCoverageType,
    clockwise_fill_override: bool,
) -> gpu::ContourDirections {
    if is_stroke {
        return gpu::ContourDirections::forward;
    }
    let determinant = crate::draw::mat2d_determinant(matrix);
    if initial_fill_rule == FillRule::Clockwise {
        if determinant < 0.0 {
            if matches!(
                coverage_type,
                PathCoverageType::depthStencil | PathCoverageType::featherAtlas
            ) {
                gpu::ContourDirections::reverse
            } else {
                gpu::ContourDirections::forwardThenReverse
            }
        } else if matches!(
            coverage_type,
            PathCoverageType::depthStencil | PathCoverageType::featherAtlas
        ) {
            gpu::ContourDirections::forward
        } else {
            gpu::ContourDirections::reverseThenForward
        }
    } else if coverage_type != PathCoverageType::depthStencil {
        if clockwise_fill_override && crate::draw::path_coarse_area(path) * determinant < 0.0 {
            if coverage_type == PathCoverageType::featherAtlas {
                gpu::ContourDirections::reverse
            } else {
                gpu::ContourDirections::forwardThenReverse
            }
        } else if coverage_type == PathCoverageType::featherAtlas {
            gpu::ContourDirections::forward
        } else {
            gpu::ContourDirections::reverseThenForward
        }
    } else if initial_fill_rule == FillRule::NonZero || clockwise_fill_override {
        if crate::draw::path_coarse_area(path) * determinant >= 0.0 {
            gpu::ContourDirections::forward
        } else {
            gpu::ContourDirections::reverse
        }
    } else {
        gpu::ContourDirections::forward
    }
}

fn apply_fill_directions(fill: &mut FillTessellation, directions: gpu::ContourDirections) {
    match directions {
        gpu::ContourDirections::forward => {}
        gpu::ContourDirections::reverse => make_fill_single_sided_reverse(fill, false),
        gpu::ContourDirections::reverseThenForward => fill.make_double_sided(),
        gpu::ContourDirections::forwardThenReverse => fill.make_double_sided_with_direction(true),
    }
}

/// Literal executable `PathDraw::Make` plus the `PathDraw` constructor. Paint
/// state is read from its source getter contract here so callers cannot bypass
/// opacity modulation, fill flags, coverage selection, or geometry admission.
pub unsafe fn make_path_draw_from_source(
    context: &mut RenderContext,
    paint_matrix: Mat2D,
    image_matrix: Option<Mat2D>,
    path_ref: rcp<RiveRenderPath>,
    initial_fill_rule: FillRule,
    paint: &dyn RiveRenderPaintContract,
    modulated_opacity: f32,
    modulated_color: u32,
    precomputed_pixel_bounds: Option<IAABB>,
) -> Option<Box<PathDrawAllocation>> {
    unsafe {
        make_path_draw_from_source_with_clockwise_override(
            context,
            paint_matrix,
            image_matrix,
            path_ref,
            initial_fill_rule,
            paint,
            modulated_opacity,
            modulated_color,
            precomputed_pixel_bounds,
            false,
        )
    }
}

/// Nuxie addition (UNIV-5018): `PathDraw::Make` that can build one draw as a
/// `clockwiseFillOverride` frame would, whatever the frame says.
/// `RiveRenderer::drawPath` asks for it for feathered fills whose rule is not
/// clockwise, which upstream drops outside clockwise-override frames.
#[allow(clippy::too_many_arguments)]
pub unsafe fn make_path_draw_from_source_with_clockwise_override(
    context: &mut RenderContext,
    paint_matrix: Mat2D,
    image_matrix: Option<Mat2D>,
    path_ref: rcp<RiveRenderPath>,
    initial_fill_rule: FillRule,
    paint: &dyn RiveRenderPaintContract,
    modulated_opacity: f32,
    modulated_color: u32,
    precomputed_pixel_bounds: Option<IAABB>,
    draw_clockwise_fill_override: bool,
) -> Option<Box<PathDrawAllocation>> {
    let render_path = unsafe { &*path_ref.get() };
    let path = render_path.getRawPath();
    debug_assert!(!path.verbs().is_empty());
    let coverage_type = select_path_coverage_type(
        paint.getFeather(),
        paint_matrix,
        context.platformFeatures(),
        context.frameInterlockMode(),
    );
    let pixel_bounds = resolve_path_pixel_bounds(
        render_path,
        paint_matrix,
        precomputed_pixel_bounds,
        paint.getFeather(),
        paint.getIsStroked().then_some(paint.getStrokeParams()),
        context.frameDescriptor().inkbleedOverride && paint.getType() != gpu::PaintType::clipUpdate,
    )?;
    if context.isOutsideCurrentFrameExecutable(&pixel_bounds) {
        debug_assert!(precomputed_pixel_bounds.is_none());
        return None;
    }

    let clockwise_fill_override =
        context.frameDescriptor().clockwiseFillOverride || draw_clockwise_fill_override;
    let directions = contour_directions_for_path(
        path,
        paint_matrix,
        initial_fill_rule,
        paint.getIsStroked(),
        coverage_type,
        clockwise_fill_override,
    );
    let mut triangulator = None;
    if !paint.getIsStroked()
        && paint.getFeather() == 0.0
        && !context.frameDescriptor().inkbleedOverride
        && paint.getAdditionalOutset() == 0.0
    {
        let triangle_area = gpu_cpp::find_transformed_area(render_path.getBounds(), paint_matrix);
        let triangle_verb_count = path.verbs().len();
        let eligible = context
            .m_triangulation_controller
            .isEligible(triangle_area, triangle_verb_count);
        if eligible {
            triangulator = render_path.cachedTriangulator();
            if triangulator.is_some() {
                context.m_triangulation_controller.recordCacheHit();
            } else if context
                .m_triangulation_controller
                .admits(triangle_area, triangle_verb_count)
            {
                let start = context.m_impl.contract().secondsNow();
                triangulator = Some(render_path.createTriangulator(context.perFrameAllocator()));
                let elapsed = context.m_impl.contract().secondsNow() - start;
                context.m_triangulation_controller.recordBuilt(elapsed);
            }
        }
    }
    let mut geometry = if let Some(triangulator) = triangulator {
        PreparedPathGeometry::Interior(crate::draw::build_interior_tessellation(
            path,
            paint_matrix,
            initial_fill_rule,
            clockwise_fill_override,
            triangulator,
            coverage_type == PathCoverageType::depthStencil,
        )?)
    } else if paint.getFeather() != 0.0 {
        let direction = match directions {
            gpu::ContourDirections::forward => crate::draw::FeatherFillDirection::Forward,
            gpu::ContourDirections::reverse => crate::draw::FeatherFillDirection::Reverse,
            gpu::ContourDirections::reverseThenForward => {
                crate::draw::FeatherFillDirection::ReverseThenForward
            }
            gpu::ContourDirections::forwardThenReverse => {
                crate::draw::FeatherFillDirection::ForwardThenReverse
            }
        };
        let (preparation_scratch, cubic_batch) = context.strokePreparationScratchAndCubicBatch();
        PreparedPathGeometry::Stroke(crate::draw::build_prepared_feather_tessellation_with_batch(
            path,
            paint_matrix,
            paint.getFeather(),
            paint
                .getIsStroked()
                .then_some((paint.getThickness(), paint.getJoin(), paint.getCap())),
            direction,
            paint.getForceClosed(),
            preparation_scratch,
            cubic_batch,
        )?)
    } else if paint.getIsStroked() {
        let (preparation_scratch, cubic_batch) = context.strokePreparationScratchAndCubicBatch();
        PreparedPathGeometry::Stroke(
            crate::draw::build_stroke_or_feather_tessellation_with_batch(
                path,
                paint_matrix,
                Some((paint.getThickness(), paint.getJoin(), paint.getCap())),
                0.0,
                false,
                paint.getForceClosed(),
                coverage_type == PathCoverageType::depthStencil,
                preparation_scratch,
                cubic_batch,
            )?,
        )
    } else {
        let fill = build_or_reuse_fill_tessellation(
            render_path,
            path,
            paint_matrix,
            directions,
            context.cubicBatch(),
        )?;
        PreparedPathGeometry::MidpointFan(fill)
    };
    if paint.getIsStroked() {
        if let PreparedPathGeometry::Stroke(stroke) = &mut geometry {
            for contour in &mut stroke.tessellation.contours {
                contour.midpoint = source_stroke_midpoint(contour.midpoint[0] != 0.0);
            }
        }
    }

    let feather_radius = if paint.getFeather() != 0.0 {
        let radius = gpu::featherRadiusFromFeather(paint.getFeather());
        debug_assert!(!radius.is_nan() && radius > 0.0);
        radius
    } else {
        0.0
    };
    let stroke_radius = if paint.getIsStroked() {
        (paint.getThickness() * 0.5).max(f32::MIN_POSITIVE)
    } else {
        0.0
    };
    let mut combined_draw_contents = gpu::DrawContents::none;
    // Nuxie fix (UNIV-5963): opaquePaint promises the draw emits alpha 1
    // (gpu.cpp's blend table and the depth-stencil prepass trust it). A
    // modulateOpacity or modulateColor scope lowers the alpha the paint emits
    // (below), so the flag reads the alpha after the scope.
    let emits_opaque =
        (color_modulate(0xffff_ffff, modulated_color, modulated_opacity) >> 24) == 0xff;
    if paint.getIsOpaque()
        && emits_opaque
        && !(context.frameDescriptor().inkbleedOverride && paint.getIsStroked())
    {
        combined_draw_contents |= gpu::DrawContents::opaquePaint;
    }
    if coverage_type != PathCoverageType::featherAtlas {
        if stroke_radius != 0.0 {
            combined_draw_contents |= gpu::DrawContents::stroke;
        } else {
            if feather_radius != 0.0 {
                combined_draw_contents |= gpu::DrawContents::featheredFill;
            }
            if initial_fill_rule == FillRule::Clockwise || clockwise_fill_override {
                combined_draw_contents |= gpu::DrawContents::clockwiseFill;
            } else if initial_fill_rule == FillRule::NonZero {
                combined_draw_contents |= gpu::DrawContents::nonZeroFill;
            } else {
                combined_draw_contents |= gpu::DrawContents::evenOddFill;
            }
        }
    }

    let paint_type = paint.getType();
    let mut simple_paint_value = paint.getSimpleValue();
    if paint_type == gpu::PaintType::clipUpdate {
        combined_draw_contents |= gpu::DrawContents::clipUpdate;
        if unsafe { simple_paint_value.outerClipID } != 0 {
            combined_draw_contents |= gpu::DrawContents::activeClip;
        }
    }
    if modulated_opacity != 1.0 || modulated_color != 0xffff_ffff {
        match paint_type {
            gpu::PaintType::solidColor => {
                simple_paint_value.color = color_modulate(
                    unsafe { simple_paint_value.color },
                    modulated_color,
                    modulated_opacity,
                )
            }
            gpu::PaintType::linearGradient
            | gpu::PaintType::radialGradient
            | gpu::PaintType::angularGradient
            | gpu::PaintType::clipUpdate => {}
        }
    }
    let image_texture = paint.getImageTexture();
    let gradient = paint.getModulatedGradient(modulated_opacity, modulated_color);
    let mut owner = unsafe {
        make_path_draw(
            pixel_bounds,
            path_ref,
            paint_matrix,
            image_matrix,
            paint.getBlendMode(),
            paint.getAdditiveness(),
            image_texture,
            paint.getImageSampler(),
            combined_draw_contents,
            0,
            None,
            geometry,
            coverage_type,
            directions,
            crate::draw::feather_atlas_scale(paint.getFeather(), paint_matrix),
            gradient,
            paint_type,
            paint.getInverseGradientTransform(),
            simple_paint_value,
            stroke_radius,
            feather_radius,
            gpu::AtlasTransform::default(),
            AABBu16::default(),
            false,
            gpu::CoverageBufferRange::default(),
        )
    };
    owner.draw.additional_outset = paint.getAdditionalOutset();
    owner.path_fill_rule = if clockwise_fill_override {
        FillRule::Clockwise
    } else {
        initial_fill_rule
    };
    owner.has_hairline_pass = context.frameDescriptor().inkbleedOverride
        && coverage_type == PathCoverageType::depthStencil
        && owner.path_fill_rule == FillRule::Clockwise
        && !paint.getIsStroked()
        && paint.getFeather() == 0.0
        && paint.getType() != gpu::PaintType::clipUpdate;
    owner.draw.base.is_layer_mask = paint.getIsLayerMask();
    owner.draw.base.layer_mask_mode = paint.getLayerMaskMode();
    owner.triangulator_reverse_triangles = crate::draw::mat2d_determinant(paint_matrix) < 0.0;
    owner.triangulator_negate_winding = owner.triangulator_reverse_triangles
        != (directions == gpu::ContourDirections::forwardThenReverse);
    // Source PathDrawUniquePtr releases retained resources on this early exit.
    // Our complete Box allocation owns storage, while this hook releases the
    // source mutation lock and references before the Box drops.
    if owner.draw.isEmpty() {
        unsafe { release_path_draw(owner.draw_ptr()) };
        return None;
    }
    Some(owner)
}

#[cfg(test)]
mod transformed_area_consumer_tests {
    use super::{
        build_source_fill_tessellation, count_path_subpasses, make_path_draw, release_path_draw,
        Draw, PreparedPathGeometry, RiveRenderPath,
    };
    use super::{
        contour_directions_for_path, gpu, transformed_cubic_segment_count, FillRule, Mat2D,
        PathCoverageType, RawPath,
    };
    use crate::mechanical_port::source::include::rive::refcnt_hpp::{make_rcp, rcp};
    use nux_render_api::Vec2D;

    /// A drawing script's `Path:quadTo` reaches the renderer through
    /// `addUntrustedRawPath`. Its fill and coarse area once hit
    /// RIVE_UNREACHABLE; they now draw the quad's own cubic.
    #[test]
    fn a_scripted_quad_fills_as_the_cubic_it_is() {
        use nux_render_api::{PathVerb, RenderPath};
        let (start, control, end) = (
            Vec2D::new(0.0, 0.0),
            Vec2D::new(30.0, 0.0),
            Vec2D::new(30.0, 30.0),
        );
        let mut quad = RawPath::new();
        quad.move_to(start.x, start.y);
        quad.quad_to(control.x, control.y, end.x, end.y);
        quad.line_to(0.0, 30.0);
        quad.close();
        let mut cubic = RawPath::new();
        cubic.move_to(start.x, start.y);
        cubic.cubic(
            Vec2D::lerp(start, control, 2.0 / 3.0),
            Vec2D::lerp(end, control, 2.0 / 3.0),
            end,
        );
        cubic.line_to(0.0, 30.0);
        cubic.close();

        let mut scripted = RiveRenderPath::default();
        scripted.add_untrusted_raw_path(&quad);
        assert!(!scripted.m_rawPath.verbs().contains(&PathVerb::Quad));
        assert_eq!(scripted.m_rawPath.verbs(), cubic.verbs());
        assert_eq!(scripted.m_rawPath.points(), cubic.points());

        let filled = build_source_fill_tessellation(&scripted.m_rawPath, Mat2D::IDENTITY)
            .expect("a scripted quad fills");
        let expected = build_source_fill_tessellation(&cubic, Mat2D::IDENTITY).unwrap();
        assert_eq!(filled.spans.len(), expected.spans.len());
        assert_eq!(filled.instance_count, expected.instance_count);

        let mut authored = RiveRenderPath::default();
        authored.add_raw_path(cubic.as_ref());
        assert_eq!(scripted.getCoarseArea(), authored.getCoarseArea());
    }

    #[test]
    fn single_pass_draws_push_their_combined_contents() {
        use super::{gpu_cpp, make_clip_reset, ClipResetAction};
        // Clip resets, image rects and image meshes push the contents of
        // their one pass. depthStencil decides from them whether a reset
        // intersects a nested clip with the clip before it or clears the
        // clip: pushed without them, a nested clip's reset clears the outer
        // clip and everything drawn inside the nested clip is lost.
        let features = gpu::PlatformFeatures::default();
        let bounds = gpu::IAABB {
            left: 0,
            top: 0,
            right: 8,
            bottom: 8,
        };
        for (action, stencil_type) in [
            (
                ClipResetAction::intersectPreviousClip,
                gpu::StencilType::nestedClipReset,
            ),
            (
                ClipResetAction::clearPreviousClip,
                gpu::StencilType::clipReset,
            ),
        ] {
            let mut reset = make_clip_reset(bounds, 1, gpu::DrawContents::clockwiseFill, action);
            unsafe { reset.base.countSubpasses(&features) };
            assert_eq!(reset.base.prepassCount(), 0);
            assert_eq!(reset.base.subpassCount(), 1);
            let pushed = reset.base.subpassDrawContents(0);
            assert_eq!(pushed, reset.base.combinedDrawContents());
            let info = gpu_cpp::get_stencil_info(
                gpu::InterlockMode::depthStencil,
                gpu::DrawType::clipReset,
                pushed,
            );
            assert_eq!(info.stencilType, stencil_type);
        }

        // Image rects and image meshes count through the same default.
        use super::{make_image_mesh_draw, make_image_rect_draw, BlendMode};
        use crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler;
        let contents = gpu::DrawContents::opaquePaint;
        let mut rect = unsafe {
            make_image_rect_draw(
                bounds,
                Mat2D::IDENTITY,
                BlendMode::SrcOver,
                1.0,
                0xffffffff,
                rcp::new(),
                rcp::new(),
                ImageSampler::LinearClamp(),
                contents,
                0,
                None,
                Mat2D::IDENTITY,
                Mat2D::IDENTITY,
                Mat2D::IDENTITY,
            )
        };
        let mut mesh = unsafe {
            make_image_mesh_draw(
                bounds,
                Mat2D::IDENTITY,
                BlendMode::SrcOver,
                1.0,
                0xffffffff,
                rcp::new(),
                ImageSampler::LinearClamp(),
                contents,
                0,
                None,
                rcp::new(),
                rcp::new(),
                rcp::new(),
                0,
            )
        };
        for draw in [&mut rect.draw.base, &mut mesh.draw.base] {
            unsafe { draw.countSubpasses(&features) };
            assert_eq!(draw.prepassCount(), 0);
            assert_eq!(draw.subpassCount(), 1);
            assert_eq!(draw.combinedDrawContents(), contents);
            assert_eq!(draw.subpassDrawContents(0), contents);
        }
    }

    #[test]
    fn additional_outset_packs_third_vector_z_without_becoming_a_stroke() {
        use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_paint_hpp::RiveRenderPaint;
        use crate::mechanical_port::source::renderer::src::shaders::constants_glsl::PAINT_FLAG_LOAD_RADIUS_AND_OUTSET_PATH_DATA;
        let mut paint = RiveRenderPaint::new();
        assert_eq!(paint.getAdditionalOutset(), 0.0);
        paint.additionalOutset(1.0);
        let copied = paint.clone();
        assert_eq!(unsafe { (&*copied.get()).getAdditionalOutset() }, 1.0);
        let mut raw = RawPath::new();
        raw.move_to(1.0, 1.0);
        raw.line_to(10.0, 1.0);
        raw.line_to(10.0, 10.0);
        raw.close();
        let geometry = PreparedPathGeometry::MidpointFan(
            build_source_fill_tessellation(&raw, Mat2D::IDENTITY).unwrap(),
        );
        let path = make_rcp(|| RiveRenderPath::new_with_raw_path(FillRule::Clockwise, &mut raw));
        let mut owner = unsafe {
            make_path_draw(
            gpu::IAABB { left: 0, top: 0, right: 11, bottom: 11 },
            path, Mat2D::IDENTITY, None, nux_render_api::BlendMode::SrcOver,
            0.0, rcp::new(),
            crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler::LinearClamp(),
            gpu::DrawContents::clockwiseFill, 0, None, geometry, PathCoverageType::pixelLocalStorage,
            gpu::ContourDirections::forward, 1.0, rcp::new(), gpu::PaintType::solidColor,
            Mat2D::IDENTITY, gpu::SimplePaintValue { color: 0xffff_ffff },
            0.0, 0.0, gpu::AtlasTransform::default(), Default::default(), false,
            gpu::CoverageBufferRange::default(),
        )
        };
        for outset in [0.0, 1.0] {
            owner.draw.additional_outset = outset;
            let packed = gpu::PathData::new(
                &owner.draw,
                0,
                gpu::InterlockMode::rasterOrdering,
                &gpu::PlatformFeatures::default(),
            );
            assert_eq!(
                packed.m_params & PAINT_FLAG_LOAD_RADIUS_AND_OUTSET_PATH_DATA != 0,
                outset != 0.0
            );
            assert_eq!(packed.m_strokeRadius, 0.0);
            assert_eq!(packed.m_featherRadius, 0.0);
            assert_eq!(packed.m_additionalOutset, outset);
            assert!(!owner.draw.isStroke());
        }
        assert_eq!(core::mem::offset_of!(gpu::PathData, m_additionalOutset), 40);
        assert_eq!(core::mem::size_of::<gpu::PathData>(), 64);
        unsafe { release_path_draw(owner.draw_ptr()) };
    }

    #[test]
    fn inkbleed_fill_hairline_preserves_signed_pass_contents() {
        for opaque in [false, true] {
            let mut raw = RawPath::new();
            raw.move_to(1.0, 1.0);
            raw.line_to(10.0, 1.0);
            raw.line_to(10.0, 10.0);
            raw.close();
            let geometry = PreparedPathGeometry::MidpointFan(
                build_source_fill_tessellation(&raw, Mat2D::IDENTITY).unwrap(),
            );
            let path =
                make_rcp(|| RiveRenderPath::new_with_raw_path(FillRule::Clockwise, &mut raw));
            let contents = gpu::DrawContents::clockwiseFill
                | if opaque {
                    gpu::DrawContents::opaquePaint
                } else {
                    gpu::DrawContents::none
                };
            let mut owner = unsafe {
                make_path_draw(
                gpu::IAABB { left: 0, top: 0, right: 11, bottom: 11 },
                path, Mat2D::IDENTITY, None, nux_render_api::BlendMode::SrcOver,
                0.0, rcp::new(),
                crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler::LinearClamp(),
                contents, 0, None, geometry, PathCoverageType::depthStencil,
                gpu::ContourDirections::forward, 1.0, rcp::new(), gpu::PaintType::solidColor,
                Mat2D::IDENTITY, gpu::SimplePaintValue { color: 0xffff_ffff },
                0.0, 0.0, gpu::AtlasTransform::default(), Default::default(), false,
                gpu::CoverageBufferRange::default(),
            )
            };
            owner.has_hairline_pass = true;
            let features = gpu::PlatformFeatures {
                supportsPipelineDynamicState: false,
                ..Default::default()
            };
            unsafe {
                count_path_subpasses(owner.draw_ptr(), &features);
            }
            assert_eq!(owner.draw.base.prepassCount(), if opaque { 3 } else { 0 });
            assert_eq!(owner.draw.base.subpassCount(), if opaque { 1 } else { 4 });
            assert_eq!(Draw::MaxSubpassCount, 4);
            let first = -owner.draw.base.prepassCount();
            for pass in first..first + 3 {
                assert_eq!(owner.draw.base.subpassDrawContents(pass), contents);
            }
            assert_eq!(
                owner.draw.base.subpassDrawContents(first + 3),
                gpu::DrawContents::clockwiseFill
            );
            unsafe {
                release_path_draw(owner.draw_ptr());
            }
        }
    }

    #[test]
    fn path_draw_bounds_respect_inside_center_and_outside_strokes() {
        use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_paint_hpp::RiveRenderPaint;
        use nux_render_api::{RenderPaintStyle, StrokeJoin, StrokePosition};
        let mut raw = RawPath::new();
        raw.move_to(10.0, 10.0);
        raw.line_to(30.0, 10.0);
        raw.line_to(30.0, 30.0);
        raw.line_to(10.0, 30.0);
        raw.close();
        let path = RiveRenderPath::new_with_raw_path(FillRule::Clockwise, &mut raw);
        let mut paint = RiveRenderPaint::new();
        paint.style(RenderPaintStyle::Stroke);
        paint.thickness(4.0);
        paint.join(StrokeJoin::Bevel);
        for (position, expected) in [
            (StrokePosition::Inside, (10, 10, 30, 30)),
            (StrokePosition::Center, (7, 7, 33, 33)),
            (StrokePosition::Outside, (5, 5, 35, 35)),
        ] {
            paint.strokePosition(position);
            let bounds =
                super::PathDraw::calculatePixelBounds(Mat2D::IDENTITY, &path, &paint, false);
            assert_eq!(
                (bounds.left, bounds.top, bounds.right, bounds.bottom),
                expected
            );
            assert_eq!(paint.getStrokeParams().thickness, 4.0);
            assert_eq!(paint.getStrokeParams().position, position);
        }
    }

    #[test]
    fn inkbleed_bounds_expand_half_a_pixel_before_rounding() {
        let mut raw = RawPath::new();
        raw.move_to(1.0, 1.0);
        raw.line_to(10.0, 10.0);
        let path = RiveRenderPath::new_with_raw_path(FillRule::Clockwise, &mut raw);
        let ordinary = path.calculatePixelBounds(Mat2D::IDENTITY, None, 0.0, false);
        let inkbleed = path.calculatePixelBounds(Mat2D::IDENTITY, None, 0.0, true);
        assert_eq!(
            (ordinary.left, ordinary.top, ordinary.right, ordinary.bottom),
            (1, 1, 10, 10)
        );
        assert_eq!(
            (inkbleed.left, inkbleed.top, inkbleed.right, inkbleed.bottom),
            (0, 0, 11, 11)
        );
    }

    #[test]
    fn source_path_draw_wang_vector_xform_preserves_pinned_segment_boundary() {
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
        // Wang's formula to the 4th power lands just above 9^4 (6561.002).
        // Upstream processPieces counts through the four-wide
        // wangs_formula::cubicSegmentCounts, whose fast inverse sqrt applied
        // twice yields 10 on NEON and 9 under SSE. Pinned C++ (cd5351c3)
        // built on arm64 prints 10 with -ffp-contract on, off and fast;
        // built for x86_64 and run under Rosetta it prints 9. On targets
        // with neither, the port's unfused pow4 (6561.00195) gives
        // sqrt(sqrt()) = 9.000001, so 10; C++ there would give 9 only if
        // the compiler contracted pow4 to 6561.00098 (not checked).
        let expected = if cfg!(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse"
        )) {
            9
        } else {
            10
        };
        assert_eq!(transformed_cubic_segment_count(points, transform), expected);
    }

    #[test]
    fn source_path_draw_wang_matches_upstream_platform_boundary() {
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

        // Exact upstream 86594b71 C++ pool results: SSE 33, NEON 34.
        // The non-hardware sqrt(sqrt(x)) source branch still yields 34.
        let expected = if cfg!(all(
            any(target_arch = "x86", target_arch = "x86_64"),
            target_feature = "sse"
        )) {
            33
        } else {
            34
        };
        assert_eq!(transformed_cubic_segment_count(points, transform), expected);
    }

    #[test]
    fn path_draw_contour_direction_uses_pinned_contracted_determinant() {
        let matrix = Mat2D([
            f32::from_bits(0x26cd_29b3),
            f32::from_bits(0x2533_fdc2),
            f32::from_bits(0xd01a_d4bb),
            f32::from_bits(0xce87_d5a9),
            0.0,
            0.0,
        ]);
        assert_eq!(
            contour_directions_for_path(
                &RawPath::new(),
                matrix,
                FillRule::Clockwise,
                false,
                PathCoverageType::depthStencil,
                false,
            ),
            gpu::ContourDirections::reverse,
        );
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn make_path_draw(
    pixel_bounds: IAABB,
    path_ref: rcp<RiveRenderPath>,
    paint_matrix: Mat2D,
    image_matrix: Option<Mat2D>,
    blend_mode: BlendMode,
    additiveness: f32,
    image_texture: rcp<gpu::Texture>,
    image_sampler: crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler,
    combined_draw_contents: gpu::DrawContents,
    clip_id: u32,
    scissor: Option<AABBu16>,
    geometry: PreparedPathGeometry,
    coverage_type: PathCoverageType,
    contour_directions: gpu::ContourDirections,
    atlas_scale_factor: f32,
    gradient: rcp<crate::mechanical_port::source::renderer::include::rive::renderer::render_context_hpp::Gradient>,
    paint_type: gpu::PaintType,
    inverse_gradient_transform: Mat2D,
    simple_paint_value: gpu::SimplePaintValue,
    stroke_radius: f32,
    feather_radius: f32,
    feather_atlas_transform: gpu::AtlasTransform,
    feather_atlas_scissor: AABBu16,
    feather_atlas_scissor_enabled: bool,
    coverage_buffer_range: gpu::CoverageBufferRange,
) -> Box<PathDrawAllocation> {
    unsafe {
        (&*path_ref.get()).lockRawPathMutations();
    }
    #[cfg(debug_assertions)]
    let raw_path_mutation_id = unsafe { (&*path_ref.get()).getRawPathMutationID() };
    let image_texture_ptr = image_texture.get();
    let gradient_ptr = gradient.get();
    let tess_vertex_count = geometry.tess_vertex_count() as usize;
    let contour_count = geometry.contour_count();
    let tessellated_segment_record_count = geometry.tessellated_segment_record_count();
    let max_triangle_vertex_count = if coverage_type == PathCoverageType::featherAtlas {
        6
    } else {
        match &geometry {
            PreparedPathGeometry::Interior(interior) => interior.max_triangle_vertex_count,
            PreparedPathGeometry::MidpointFan(_) | PreparedPathGeometry::Stroke(_) => 0,
        }
    };
    let mut base = base_draw(
        DrawObjectType::path,
        pixel_bounds,
        paint_matrix,
        image_matrix,
        blend_mode,
        additiveness,
        image_texture_ptr,
        image_sampler,
        combined_draw_contents,
        clip_id,
        scissor,
    );
    base.count_subpasses = count_path_subpasses;
    base.release_refs = release_path_draw;
    base.allocate_resources = allocate_path_resources;
    base.push_to_render_context = push_path;
    base.simple_paint_value = simple_paint_value;
    base.resource_counts.maxTriangleVertexCount = max_triangle_vertex_count;
    // Source leaves path/contour/tessellation counts at zero when an admitted
    // draw (for example an empty butt-cap stroke) has no tessellation vertices.
    if tess_vertex_count != 0 {
        base.resource_counts.pathCount = 1;
        base.resource_counts.contourCount = contour_count;
        base.resource_counts.maxTessellatedSegmentCount = tessellated_segment_record_count;
        if matches!(&geometry, PreparedPathGeometry::Interior(_)) {
            base.resource_counts.outerCubicTessVertexCount = tess_vertex_count;
        } else {
            base.resource_counts.midpointFanTessVertexCount = tess_vertex_count;
        }
    }
    Box::new(PathDrawAllocation {
        draw: PathDraw {
            base,
            is_stroke: stroke_radius != 0.0,
            feather_atlas_scissor_enabled,
            feather_atlas_scissor,
            push_feather_atlas,
            gradient: gradient_ptr,
            inverse_gradient_transform,
            paint_type,
            stroke_radius,
            feather_radius,
            additional_outset: 0.0,
            feather_atlas_transform,
            coverage_buffer_range,
            push_interior_triangles,
        },
        path_ref,
        #[cfg(debug_assertions)]
        raw_path_mutation_id,
        geometry,
        image_texture,
        gradient,
        coverage_type,
        has_hairline_pass: false,
        contour_directions,
        path_fill_rule: FillRule::NonZero,
        triangulator_reverse_triangles: false,
        triangulator_negate_winding: false,
        atlas_scale_factor,
        path_id: 0,
        prepass_tess_location: 0,
        tess_location: 0,
        geometry_written: false,
    })
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn make_image_rect_draw(
    pixel_bounds: IAABB,
    matrix: Mat2D,
    blend_mode: BlendMode,
    additiveness: f32,
    modulated_color: u32,
    image_texture: rcp<gpu::Texture>,
    gradient: rcp<super::gradient_hpp::Gradient>,
    image_sampler: crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler,
    combined_draw_contents: gpu::DrawContents,
    clip_id: u32,
    scissor: Option<AABBu16>,
    image_matrix: Mat2D,
    gradient_matrix: Mat2D,
    inverse_gradient_transform: Mat2D,
) -> Box<ImageRectDrawAllocation> {
    let image_texture_ptr = image_texture.get();
    let mut base = base_draw(
        DrawObjectType::imageRect,
        pixel_bounds,
        matrix,
        Some(image_matrix),
        blend_mode,
        additiveness,
        image_texture_ptr,
        image_sampler,
        combined_draw_contents,
        clip_id,
        scissor,
    );
    base.push_to_render_context = push_image_rect;
    base.release_refs = release_image_rect;
    base.allocate_resources = allocate_image_rect_resources;
    base.resource_counts.imageRectCount = 1;
    Box::new(ImageRectDrawAllocation {
        draw: ImageRectDraw {
            base,
            modulated_color,
            gradient_matrix,
            inverse_gradient_transform,
            gradient_ref: gradient.get(),
            ramp_location: gpu::ColorRampLocation::default(),
        },
        image_texture,
        gradient,
    })
}

/// Source `ImageRectDraw` constructor used by renderer call sites. The context
/// assertion is part of the constructor contract: image rectangles are only
/// legal when path image paints are unavailable.
#[allow(clippy::too_many_arguments)]
pub unsafe fn make_image_rect_draw_from_source(
    context: &RenderContext,
    pixel_bounds: IAABB,
    matrix: Mat2D,
    blend_mode: BlendMode,
    additiveness: f32,
    image_texture: rcp<gpu::Texture>,
    gradient: rcp<super::gradient_hpp::Gradient>,
    image_sampler: crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler,
    modulated_color: u32,
    image_matrix: Mat2D,
    gradient_matrix: Mat2D,
    inverse_gradient_transform: Mat2D,
) -> Box<ImageRectDrawAllocation> {
    debug_assert!(!context.frameSupportsImagePaintForPathsExecutable());
    unsafe {
        make_image_rect_draw(
            pixel_bounds,
            matrix,
            blend_mode,
            additiveness,
            modulated_color,
            image_texture,
            gradient,
            image_sampler,
            gpu::DrawContents::none,
            0,
            None,
            image_matrix,
            gradient_matrix,
            inverse_gradient_transform,
        )
    }
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn make_image_mesh_draw(
    pixel_bounds: IAABB,
    matrix: Mat2D,
    blend_mode: BlendMode,
    additiveness: f32,
    modulated_color: u32,
    image_texture: rcp<gpu::Texture>,
    image_sampler: crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler,
    combined_draw_contents: gpu::DrawContents,
    clip_id: u32,
    scissor: Option<AABBu16>,
    vertex_buffer: rcp<MechanicalRenderBuffer>,
    uv_buffer: rcp<MechanicalRenderBuffer>,
    index_buffer: rcp<MechanicalRenderBuffer>,
    index_count: u32,
) -> Box<ImageMeshDrawAllocation> {
    let image_texture_ptr = image_texture.get();
    let vertex_buffer_ptr = vertex_buffer.get();
    let uv_buffer_ptr = uv_buffer.get();
    let index_buffer_ptr = index_buffer.get();
    let mut base = base_draw(
        DrawObjectType::imageMesh,
        pixel_bounds,
        matrix,
        None,
        blend_mode,
        additiveness,
        image_texture_ptr,
        image_sampler,
        combined_draw_contents,
        clip_id,
        scissor,
    );
    base.push_to_render_context = push_image_mesh;
    base.release_refs = release_image_mesh;
    base.resource_counts.imageMeshCount = 1;
    Box::new(ImageMeshDrawAllocation {
        draw: ImageMeshDraw {
            base,
            modulated_color,
            index_count,
            vertex_buffer: vertex_buffer_ptr,
            uv_buffer: uv_buffer_ptr,
            index_buffer: index_buffer_ptr,
            uv_translate: [0.0; 2],
            uv_scale: [1.0; 2],
            instances: None,
            instances_edit_count: 0,
            modulated_opacity: 1.0,
        },
        image_texture,
        vertex_buffer,
        uv_buffer,
        index_buffer,
    })
}

#[allow(clippy::too_many_arguments)]
pub unsafe fn make_image_mesh_draw_from_source(
    pixel_bounds: IAABB,
    matrix: Mat2D,
    blend_mode: BlendMode,
    additiveness: f32,
    image_texture: rcp<gpu::Texture>,
    image_sampler: crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler,
    vertex_buffer: rcp<MechanicalRenderBuffer>,
    uv_buffer: rcp<MechanicalRenderBuffer>,
    index_buffer: rcp<MechanicalRenderBuffer>,
    index_count: u32,
    modulated_color: u32,
    uv_translate: [f32; 2],
    uv_scale: [f32; 2],
) -> Box<ImageMeshDrawAllocation> {
    debug_assert!(!vertex_buffer.get().is_null());
    debug_assert!(!uv_buffer.get().is_null());
    debug_assert!(!index_buffer.get().is_null());
    let mut owner = unsafe {
        make_image_mesh_draw(
            pixel_bounds,
            matrix,
            blend_mode,
            additiveness,
            modulated_color,
            image_texture,
            image_sampler,
            gpu::DrawContents::none,
            0,
            None,
            vertex_buffer,
            uv_buffer,
            index_buffer,
            index_count,
        )
    };
    owner.draw.uv_translate = uv_translate;
    owner.draw.uv_scale = uv_scale;
    owner
}

pub fn make_clip_reset(
    pixel_bounds: IAABB,
    previous_clip_id: u32,
    previous_clip_draw_contents: gpu::DrawContents,
    reset_action: ClipResetAction,
) -> Box<ClipReset> {
    let fill_rule_flags = gpu::DrawContents::nonZeroFill
        | gpu::DrawContents::evenOddFill
        | gpu::DrawContents::clockwiseFill;
    let mut combined_draw_contents = previous_clip_draw_contents & fill_rule_flags;
    if reset_action == ClipResetAction::intersectPreviousClip {
        combined_draw_contents |= gpu::DrawContents::activeClip;
    }
    combined_draw_contents |= gpu::DrawContents::clipUpdate;
    let mut base = base_draw(
        DrawObjectType::stencilClipReset,
        pixel_bounds,
        Mat2D::IDENTITY,
        None,
        BlendMode::SrcOver,
        0.0,
        core::ptr::null_mut(),
        crate::mechanical_port::source::include::rive::shapes::paint::image_sampler_hpp::ImageSampler::LinearClamp(),
        combined_draw_contents,
        0,
        None,
    );
    base.push_to_render_context = push_clip_reset;
    base.resource_counts.maxTriangleVertexCount = 6;
    Box::new(ClipReset {
        base,
        previous_clip_id,
    })
}

/// Source `ClipReset` constructor call site: bounds are owned by the current
/// clip record and must not be supplied independently by a caller.
pub fn make_clip_reset_from_source(
    context: &RenderContext,
    previous_clip_id: u32,
    previous_clip_draw_contents: gpu::DrawContents,
    reset_action: ClipResetAction,
) -> Box<ClipReset> {
    make_clip_reset(
        *context.getClipContentBounds(previous_clip_id),
        previous_clip_id,
        previous_clip_draw_contents,
        reset_action,
    )
}

#[cfg(test)]
mod fill_tessellation_cache_tests {
    use super::*;

    fn make_rect_path(w: f32, h: f32) -> RiveRenderPath {
        let mut path = RiveRenderPath::default();
        path.move_to(0.0, 0.0);
        path.line_to(w, 0.0);
        path.line_to(w, h);
        path.line_to(0.0, h);
        path.close();
        path
    }

    fn make_cubic_path() -> RiveRenderPath {
        let mut path = RiveRenderPath::default();
        path.move_to(0.0, 0.0);
        path.cubic_to(40.0, 0.0, 100.0, 60.0, 100.0, 100.0);
        path.line_to(0.0, 100.0);
        path.close();
        path
    }

    #[test]
    fn straight_line_path_hits_fill_cache_across_pan_and_all_zoom_scales() {
        let mut render_path = make_rect_path(120.0, 80.0);
        let mut batch = crate::draw::cubic_batch::CubicBatch::default();

        // Sighting 1 builds without retaining cache entry.
        let m1 = Mat2D([1.0, 0.0, 0.0, 1.0, 10.0, 20.0]);
        let f1 = build_or_reuse_fill_tessellation(
            &render_path,
            render_path.getRawPath(),
            m1,
            gpu::ContourDirections::forward,
            &mut batch,
        )
        .expect("sighting 1");
        assert_eq!(render_path.m_fillCacheHits.get(), 0);
        assert!(render_path.m_cachedFillTessellation.borrow().is_none());
        assert_eq!(f1.path.matrix_translate, [10.0, 20.0]);

        // Sighting 2 populates scale-invariant cache entry (`scale_octave == None`).
        let m2 = Mat2D([1.0, 0.0, 0.0, 1.0, 45.0, -15.0]);
        let f2 = build_or_reuse_fill_tessellation(
            &render_path,
            render_path.getRawPath(),
            m2,
            gpu::ContourDirections::forward,
            &mut batch,
        )
        .expect("sighting 2");
        assert_eq!(render_path.m_fillCacheHits.get(), 0);
        assert!(render_path
            .m_cachedFillTessellation
            .borrow()
            .as_ref()
            .expect("cached entry")
            .scale_octave
            .is_none());
        assert_eq!(f2.path.matrix_translate, [45.0, -15.0]);

        // Sighting 3+ hits cache across pan AND extreme zoom scales, stamping live matrix.
        for (scale, tx, ty) in [(0.25, 100.0, 50.0), (1.0, -30.0, 12.0), (8.0, 420.0, -80.0)] {
            let m = Mat2D([scale, 0.0, 0.0, scale, tx, ty]);
            let f = build_or_reuse_fill_tessellation(
                &render_path,
                render_path.getRawPath(),
                m,
                gpu::ContourDirections::forward,
                &mut batch,
            )
            .expect("cached hit");
            assert_eq!(f.path.matrix_translate, [tx, ty]);
            assert_eq!(f.path.matrix_2x2, [scale, 0.0, 0.0, scale]);
            assert_eq!(f.spans.len(), f2.spans.len());
        }
        assert_eq!(render_path.m_fillCacheHits.get(), 3);

        // Mutating the path clears cache immediately.
        render_path.rewind();
        assert!(render_path.m_cachedFillTessellation.borrow().is_none());
    }

    #[test]
    fn cubic_path_hits_within_scale_octave_and_rebuilds_on_octave_change() {
        let render_path = make_cubic_path();
        let mut batch = crate::draw::cubic_batch::CubicBatch::default();

        // Sighting 1 + Sighting 2 at scale 1.2 (octave 1 -> conservative scale 2.0).
        let _ = build_or_reuse_fill_tessellation(
            &render_path,
            render_path.getRawPath(),
            Mat2D([1.2, 0.0, 0.0, 1.2, 0.0, 0.0]),
            gpu::ContourDirections::forward,
            &mut batch,
        )
        .unwrap();
        let _ = build_or_reuse_fill_tessellation(
            &render_path,
            render_path.getRawPath(),
            Mat2D([1.2, 0.0, 0.0, 1.2, 0.0, 0.0]),
            gpu::ContourDirections::forward,
            &mut batch,
        )
        .unwrap();
        assert_eq!(
            render_path
                .m_cachedFillTessellation
                .borrow()
                .as_ref()
                .unwrap()
                .scale_octave,
            Some(1)
        );

        // Panning and zooming inside (1.0, 2.0] hits the cached octave 1 entry.
        let hit_a = build_or_reuse_fill_tessellation(
            &render_path,
            render_path.getRawPath(),
            Mat2D([1.5, 0.0, 0.0, 1.5, 300.0, -40.0]),
            gpu::ContourDirections::forward,
            &mut batch,
        )
        .unwrap();
        assert_eq!(hit_a.path.matrix_translate, [300.0, -40.0]);
        let _ = build_or_reuse_fill_tessellation(
            &render_path,
            render_path.getRawPath(),
            Mat2D([1.95, 0.0, 0.0, 1.95, -10.0, 5.0]),
            gpu::ContourDirections::forward,
            &mut batch,
        )
        .unwrap();
        assert_eq!(render_path.m_fillCacheHits.get(), 2);

        // Crossing into octave 2 (scale 2.5 -> octave 2, conservative scale 4.0) refreshes cache.
        let _ = build_or_reuse_fill_tessellation(
            &render_path,
            render_path.getRawPath(),
            Mat2D([2.5, 0.0, 0.0, 2.5, 0.0, 0.0]),
            gpu::ContourDirections::forward,
            &mut batch,
        )
        .unwrap();
        assert_eq!(
            render_path
                .m_cachedFillTessellation
                .borrow()
                .as_ref()
                .unwrap()
                .scale_octave,
            Some(2)
        );
        // Subsequent zoom within (2.0, 4.0] hits octave 2 cache.
        let _ = build_or_reuse_fill_tessellation(
            &render_path,
            render_path.getRawPath(),
            Mat2D([3.7, 0.0, 0.0, 3.7, 0.0, 0.0]),
            gpu::ContourDirections::forward,
            &mut batch,
        )
        .unwrap();
        assert_eq!(render_path.m_fillCacheHits.get(), 3);
    }
}
