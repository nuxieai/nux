//! Host-side GPU contracts translated from Rive's `renderer/gpu.hpp`.
#![allow(dead_code)]

use bytemuck::{Pod, Zeroable};
use nux_render_api::{BlendMode, ColorInt, FillRule, Mat2D};

pub(crate) const PARAMETRIC_PRECISION: u32 = 4;
pub(crate) const POLAR_PRECISION: u32 = 8;
pub(crate) const MAX_PARAMETRIC_SEGMENTS: u32 = 1023;
pub(crate) const MAX_POLAR_SEGMENTS: u32 = 1023;
pub(crate) const TESS_TEXTURE_WIDTH: i32 = 2048;
pub(crate) const MIP_MAP_LOD_BIAS: f32 = -0.5;
pub(crate) const FEATHER_JOIN_CONTOUR_FLAG: u32 = 1 << 26;

pub(crate) const GAUSSIAN_INTEGRAL_TEXTURE_STDDEVS: f32 = 3.0;

pub(crate) fn feather_radius_from_feather(feather: f32) -> f32 {
    nux_render_api::paint_outset::feather_radius_from_feather(feather)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct GradientSpan {
    pub horizontal_span: u32,
    pub y_with_flags: u32,
    pub color0: u32,
    pub color1: u32,
}

impl GradientSpan {
    pub(crate) fn new(
        x0_fixed: u32,
        x1_fixed: u32,
        y: u32,
        flags: u32,
        color0: ColorInt,
        color1: ColorInt,
    ) -> Self {
        assert!(x0_fixed < 65_536 && x1_fixed < 65_536);
        Self {
            horizontal_span: x1_fixed << 16 | x0_fixed,
            y_with_flags: flags | y,
            color0,
            color1,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct TessVertexSpan {
    pub points: [[f32; 2]; 4],
    pub join_tangent: [f32; 2],
    pub y: f32,
    pub reflection_y: f32,
    pub x0_x1: i32,
    pub reflection_x0_x1: i32,
    pub segment_counts: u32,
    pub contour_id_with_flags: u32,
}

impl TessVertexSpan {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        points: [[f32; 2]; 4],
        join_tangent: [f32; 2],
        y: f32,
        x0: i32,
        x1: i32,
        reflection_y: f32,
        reflection_x0: i32,
        reflection_x1: i32,
        parametric_segments: u32,
        polar_segments: u32,
        join_segments: u32,
        contour_id_with_flags: u32,
    ) -> Self {
        assert!((-32_768..=32_767).contains(&x0));
        assert!((-32_768..=32_767).contains(&x1));
        assert!((-32_768..=32_767).contains(&reflection_x0));
        assert!((-32_768..=32_767).contains(&reflection_x1));
        assert!(parametric_segments <= MAX_PARAMETRIC_SEGMENTS);
        assert!(polar_segments <= MAX_POLAR_SEGMENTS);
        assert!(join_segments < 1 << 12);
        Self {
            points,
            join_tangent,
            y,
            reflection_y,
            x0_x1: pack_i16_pair(x0, x1),
            reflection_x0_x1: pack_i16_pair(reflection_x0, reflection_x1),
            segment_counts: join_segments << 20 | polar_segments << 10 | parametric_segments,
            contour_id_with_flags,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn without_reflection(
        points: [[f32; 2]; 4],
        join_tangent: [f32; 2],
        y: f32,
        x0: i32,
        x1: i32,
        parametric_segments: u32,
        polar_segments: u32,
        join_segments: u32,
        contour_id_with_flags: u32,
    ) -> Self {
        Self::new(
            points,
            join_tangent,
            y,
            x0,
            x1,
            f32::NAN,
            -1,
            -1,
            parametric_segments,
            polar_segments,
            join_segments,
            contour_id_with_flags,
        )
    }

    pub(crate) fn x_range(&self) -> (i32, i32) {
        (self.x0_x1 as i16 as i32, (self.x0_x1 >> 16) as i16 as i32)
    }

    pub(crate) fn set_ranges(
        &mut self,
        x0: i32,
        x1: i32,
        reflection_x0: i32,
        reflection_x1: i32,
        reflection_y: f32,
    ) {
        self.x0_x1 = pack_i16_pair(x0, x1);
        self.reflection_x0_x1 = pack_i16_pair(reflection_x0, reflection_x1);
        self.reflection_y = reflection_y;
    }
}

const fn pack_i16_pair(low: i32, high: i32) -> i32 {
    ((high as u32) << 16 | (low as u16 as u32)) as i32
}

#[repr(u32)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PaintType {
    ClipUpdate = 0,
    SolidColor = 1,
    LinearGradient = 2,
    RadialGradient = 3,
    AngularGradient = 4,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct PatchVertex {
    pub local_vertex_id: f32,
    pub outset: f32,
    pub fill_coverage: f32,
    pub params: i32,
    pub mirrored_vertex_id: f32,
    pub mirrored_outset: f32,
    pub mirrored_fill_coverage: f32,
    pub padding: i32,
}

impl PatchVertex {
    pub(crate) fn new(local_vertex_id: f32, outset: f32, fill_coverage: f32, params: i32) -> Self {
        Self {
            local_vertex_id,
            outset,
            fill_coverage,
            params,
            mirrored_vertex_id: local_vertex_id,
            mirrored_outset: outset,
            mirrored_fill_coverage: fill_coverage,
            padding: 0,
        }
    }

    pub(crate) fn set_mirrored_position(
        &mut self,
        local_vertex_id: f32,
        outset: f32,
        fill_coverage: f32,
    ) {
        self.mirrored_vertex_id = local_vertex_id;
        self.mirrored_outset = outset;
        self.mirrored_fill_coverage = fill_coverage;
    }
}

pub(crate) const MIDPOINT_FAN_PATCH_SEGMENT_SPAN: usize = 8;
pub(crate) const GRAD_SPAN_TRI_STRIP_VERTEX_COUNT: usize = 8;
pub(crate) const OUTER_CUBIC_PATCH_SEGMENT_SPAN: usize = 16;
pub(crate) const OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE: usize =
    OUTER_CUBIC_PATCH_SEGMENT_SPAN + 1;
pub(crate) const MIDPOINT_FAN_PATCH_VERTEX_COUNT: usize = 42;
pub(crate) const MIDPOINT_FAN_PATCH_BORDER_INDEX_COUNT: usize = 48;
pub(crate) const MIDPOINT_FAN_PATCH_INDEX_COUNT: usize = 72;
pub(crate) const MIDPOINT_FAN_CENTER_AA_PATCH_VERTEX_COUNT: usize = 74;
pub(crate) const MIDPOINT_FAN_CENTER_AA_PATCH_INDEX_COUNT: usize = 120;
pub(crate) const OUTER_CURVE_PATCH_VERTEX_COUNT: usize =
    OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE * 9;
pub(crate) const OUTER_CURVE_PATCH_BORDER_INDEX_COUNT: usize =
    OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE * 12;
pub(crate) const OUTER_CURVE_PATCH_INDEX_COUNT: usize =
    OUTER_CURVE_PATCH_BORDER_INDEX_COUNT + (OUTER_CUBIC_PATCH_SEGMENT_SPAN - 1) * 3;
pub(crate) const PATCH_VERTEX_BUFFER_COUNT: usize = 269;
pub(crate) const DS_MIDPOINT_FILL_INDEX_COUNT: usize =
    MIDPOINT_FAN_PATCH_INDEX_COUNT - MIDPOINT_FAN_PATCH_BORDER_INDEX_COUNT;
pub(crate) const DS_OUTER_FILL_INDEX_COUNT: usize =
    OUTER_CURVE_PATCH_INDEX_COUNT - OUTER_CURVE_PATCH_BORDER_INDEX_COUNT;
pub(crate) const DS_MIDPOINT_FILL_MAX_REPS: usize = 4096;
pub(crate) const DS_OUTER_FILL_MAX_REPS: usize = 2048;
pub(crate) const DS_MIDPOINT_FILL_BASE_INDEX: usize = (MIDPOINT_FAN_PATCH_INDEX_COUNT
    + MIDPOINT_FAN_CENTER_AA_PATCH_INDEX_COUNT
    + OUTER_CURVE_PATCH_INDEX_COUNT
    + 1)
    & !1;
pub(crate) const DS_OUTER_FILL_BASE_INDEX: usize =
    (DS_MIDPOINT_FILL_BASE_INDEX + DS_MIDPOINT_FILL_MAX_REPS * DS_MIDPOINT_FILL_INDEX_COUNT + 1)
        & !1;
pub(crate) const DS_MIDPOINT_FILL_STRIDE_LOG2: u32 = 4;
pub(crate) const DS_OUTER_FILL_STRIDE_LOG2: u32 = 5;
pub(crate) const DS_STROKE_INDEX_COUNT: usize = MIDPOINT_FAN_PATCH_SEGMENT_SPAN * 6;
pub(crate) const DS_STROKE_MAX_REPS: usize = 2048;
pub(crate) const DS_STROKE_BASE_INDEX: usize =
    DS_OUTER_FILL_BASE_INDEX + DS_OUTER_FILL_MAX_REPS * DS_OUTER_FILL_INDEX_COUNT;
pub(crate) const DS_AA_STROKE_INDEX_COUNT: usize = DS_STROKE_INDEX_COUNT * 3;
pub(crate) const DS_AA_STROKE_MAX_REPS: usize = 1024;
pub(crate) const DS_AA_STROKE_BASE_INDEX: usize =
    DS_STROKE_BASE_INDEX + DS_STROKE_INDEX_COUNT * DS_STROKE_MAX_REPS;
pub(crate) const PATCH_INDEX_BUFFER_COUNT: usize =
    DS_AA_STROKE_BASE_INDEX + DS_AA_STROKE_INDEX_COUNT * DS_AA_STROKE_MAX_REPS;
pub(crate) const CONTOUR_ID_MASK: u32 = 0xffff;
pub(crate) const CULL_EXCESS_TESSELLATION_SEGMENTS_CONTOUR_FLAG: u32 = 1 << 29;
pub(crate) const RETROFIT_TRI_STRIP_CONTOUR_FLAG: u32 = 1 << 31;
pub(crate) const NEGATE_PATH_FILL_COVERAGE_FLAG: u32 = 1 << 24;
pub(crate) const PAINT_FLAG_HAS_CLIP_RECT: u32 = 0x400;
pub(crate) const JOIN_TYPE_MASK: u32 = 7 << 26;
pub(crate) const MITER_REVERT_JOIN_CONTOUR_FLAG: u32 = 5 << 26;
pub(crate) const CUSP_JOIN_CONTOUR_FLAG: u32 = 2 << 26;
pub(crate) const ROUND_JOIN_CONTOUR_FLAG: u32 = 3 << 26;
pub(crate) const BEVEL_JOIN_CONTOUR_FLAG: u32 = 4 << 26;
pub(crate) const MITER_CLIP_JOIN_CONTOUR_FLAG: u32 = 6 << 26;
pub(crate) const EMULATED_STROKE_CAP_CONTOUR_FLAG: u32 = 1 << 25;

/// Finalized feather-atlas patch batch shared by platform encoders.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct AtlasDrawBatch {
    pub(crate) scissor: [u16; 4],
    pub(crate) patch_count: u32,
    pub(crate) base_patch: u32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PatchType {
    MidpointFan,
    MidpointFanCenterAa,
    OuterCurves,
}

pub(crate) fn generate_patch_buffer_data() -> (Vec<PatchVertex>, Vec<u16>) {
    let mut vertices = Vec::with_capacity(PATCH_VERTEX_BUFFER_COUNT);
    let mut indices = Vec::with_capacity(PATCH_INDEX_BUFFER_COUNT);
    generate_patch(PatchType::MidpointFan, &mut vertices, &mut indices);
    generate_patch(PatchType::MidpointFanCenterAa, &mut vertices, &mut indices);
    generate_patch(PatchType::OuterCurves, &mut vertices, &mut indices);
    // The attribute-free depth/stencil fills follow the legacy patch region.
    // This cfg-independent source translation also serves the mechanical backend.
    indices.resize(PATCH_INDEX_BUFFER_COUNT, 0);
    for outer in [false, true] {
        generate_depth_stencil_fill_indices(outer, &mut indices);
    }
    for aa in [false, true] {
        generate_depth_stencil_stroke_indices(aa, &mut indices);
    }
    debug_assert_eq!(vertices.len(), PATCH_VERTEX_BUFFER_COUNT);
    debug_assert_eq!(indices.len(), PATCH_INDEX_BUFFER_COUNT);
    (vertices, indices)
}

/// Shared translation of gpu.cpp::generateDepthStencilStrokeIndices.
pub(crate) fn generate_depth_stencil_stroke_indices(aa: bool, indices: &mut [u16]) {
    let (base, patches, stride, lanes) = if aa {
        (DS_AA_STROKE_BASE_INDEX, DS_AA_STROKE_MAX_REPS, 6, 4)
    } else {
        (DS_STROKE_BASE_INDEX, DS_STROKE_MAX_REPS, 5, 2)
    };
    let indices = &mut indices[base..];
    let mut count = 0;
    for patch in 0..patches {
        let patch_base = patch << stride;
        for seg in 0..MIDPOINT_FAN_PATCH_SEGMENT_SPAN {
            for band in 0..lanes - 1 {
                let v0 = patch_base + seg * lanes + band;
                let v1 = v0 + lanes;
                let v2 = v0 + 1;
                let v3 = v1 + 1;
                for v in [v0, v1, v2, v2, v1, v3] {
                    indices[count] = u16::try_from(v).expect("depth/stencil vertex fits uint16");
                    count += 1;
                }
            }
        }
    }
    debug_assert_eq!(
        count,
        patches * MIDPOINT_FAN_PATCH_SEGMENT_SPAN * 6 * (lanes - 1)
    );
}

/// Shared translation of gpu.cpp::generateDepthStencilFillIndices.
pub(crate) fn generate_depth_stencil_fill_indices(outer: bool, indices: &mut [u16]) {
    let (base_index, patch_count, span, stride, index_count) = if outer {
        (
            DS_OUTER_FILL_BASE_INDEX,
            DS_OUTER_FILL_MAX_REPS,
            OUTER_CUBIC_PATCH_SEGMENT_SPAN,
            DS_OUTER_FILL_STRIDE_LOG2,
            DS_OUTER_FILL_INDEX_COUNT,
        )
    } else {
        (
            DS_MIDPOINT_FILL_BASE_INDEX,
            DS_MIDPOINT_FILL_MAX_REPS,
            MIDPOINT_FAN_PATCH_SEGMENT_SPAN,
            DS_MIDPOINT_FILL_STRIDE_LOG2,
            DS_MIDPOINT_FILL_INDEX_COUNT,
        )
    };
    let indices = &mut indices[base_index..];
    let mut count = 0usize;
    for patch in 0..patch_count {
        let base = patch << stride;
        let mut emit = |vertex| {
            indices[count] =
                u16::try_from(base + vertex).expect("depth/stencil patch vertex fits uint16");
            count += 1;
        };
        let mut step = 1usize;
        while step < span {
            let mut i = 0;
            while i < span {
                emit(i);
                emit(i + step);
                emit(i + step * 2);
                i += step * 2;
            }
            step <<= 1;
        }
        if !outer {
            emit(0);
            emit(span);
            emit(MIDPOINT_FAN_PATCH_SEGMENT_SPAN + 1);
        }
    }
    debug_assert_eq!(count, patch_count * index_count);
}

fn generate_patch(patch_type: PatchType, vertices: &mut Vec<PatchVertex>, indices: &mut Vec<u16>) {
    const STROKE_VERTEX: i32 = 0;
    const FAN_VERTEX: i32 = 1;
    const FAN_MIDPOINT_VERTEX: i32 = 2;
    let base_vertex = vertices.len() as u16;
    let base_index = indices.len();
    let segment_span = if patch_type == PatchType::OuterCurves {
        OUTER_CUBIC_PATCH_SEGMENT_SPAN_PLUS_BOWTIE
    } else {
        MIDPOINT_FAN_PATCH_SEGMENT_SPAN
    };
    let params = |vertex_type| ((segment_span as i32) << 2) | vertex_type;

    for segment in 0..segment_span {
        let left = segment as f32;
        let right = left + 1.0;
        let start = vertices.len();
        match patch_type {
            PatchType::OuterCurves | PatchType::MidpointFanCenterAa => {
                vertices.extend([
                    PatchVertex::new(left, 0.0, 0.5, params(STROKE_VERTEX)),
                    PatchVertex::new(left, 1.0, 0.0, params(STROKE_VERTEX)),
                    PatchVertex::new(right, 0.0, 0.5, params(STROKE_VERTEX)),
                    PatchVertex::new(right, 1.0, 0.0, params(STROKE_VERTEX)),
                ]);
                let shift = if patch_type == PatchType::OuterCurves {
                    0.0
                } else {
                    -1.0
                };
                vertices[start].set_mirrored_position(right + shift, 0.0, 0.5);
                vertices[start + 1].set_mirrored_position(left + shift, 0.0, 0.5);
                vertices[start + 2].set_mirrored_position(right + shift, 1.0, 0.0);
                vertices[start + 3].set_mirrored_position(left + shift, 1.0, 0.0);
            }
            PatchType::MidpointFan => {
                vertices.extend([
                    PatchVertex::new(left, -1.0, 1.0, params(STROKE_VERTEX)),
                    PatchVertex::new(left, 1.0, 0.0, params(STROKE_VERTEX)),
                    PatchVertex::new(right, -1.0, 1.0, params(STROKE_VERTEX)),
                    PatchVertex::new(right, 1.0, 0.0, params(STROKE_VERTEX)),
                ]);
                vertices[start].set_mirrored_position(right - 1.0, -1.0, 1.0);
                vertices[start + 1].set_mirrored_position(left - 1.0, -1.0, 1.0);
                vertices[start + 2].set_mirrored_position(right - 1.0, 1.0, 0.0);
                vertices[start + 3].set_mirrored_position(left - 1.0, 1.0, 0.0);
            }
        }
    }

    if patch_type != PatchType::MidpointFan {
        for segment in 0..segment_span {
            let left = segment as f32;
            let right = left + 1.0;
            let start = vertices.len();
            vertices.extend([
                PatchVertex::new(left, -0.0, 0.5, params(STROKE_VERTEX)),
                PatchVertex::new(right, -0.0, 0.5, params(STROKE_VERTEX)),
                PatchVertex::new(left, -1.0, 0.0, params(STROKE_VERTEX)),
                PatchVertex::new(right, -1.0, 0.0, params(STROKE_VERTEX)),
            ]);
            let shift = if patch_type == PatchType::OuterCurves {
                0.0
            } else {
                -1.0
            };
            vertices[start].set_mirrored_position(right + shift, -0.0, 0.5);
            vertices[start + 1].set_mirrored_position(right + shift, -1.0, 0.0);
            vertices[start + 2].set_mirrored_position(left + shift, -0.0, 0.5);
            vertices[start + 3].set_mirrored_position(left + shift, -1.0, 0.0);
        }
    }

    let fan_vertices = vertices.len() as u16;
    let fan_segment_span = if patch_type == PatchType::OuterCurves {
        segment_span - 1
    } else {
        segment_span
    };
    for segment in 0..=fan_segment_span {
        let local_id = segment as f32;
        let outset = if patch_type == PatchType::MidpointFan {
            -1.0
        } else {
            0.0
        };
        let mut vertex = PatchVertex::new(local_id, outset, 1.0, params(FAN_VERTEX));
        if patch_type != PatchType::OuterCurves {
            vertex.set_mirrored_position(local_id - 1.0, outset, 1.0);
        }
        vertices.push(vertex);
    }
    let midpoint = vertices.len() as u16;
    if patch_type != PatchType::OuterCurves {
        vertices.push(PatchVertex::new(0.0, 0.0, 1.0, params(FAN_MIDPOINT_VERTEX)));
    }

    const BORDER: [u16; 6] = [0, 1, 2, 2, 1, 3];
    const NEGATIVE_BORDER: [u16; 6] = [0, 2, 1, 1, 2, 3];
    let mut edge_vertex = base_vertex;
    for _ in 0..segment_span {
        indices.extend(BORDER.map(|index| edge_vertex + index));
        edge_vertex += 4;
    }
    if patch_type != PatchType::MidpointFan {
        for _ in 0..segment_span {
            indices.extend(NEGATIVE_BORDER.map(|index| edge_vertex + index));
            edge_vertex += 4;
        }
    }
    debug_assert_eq!(edge_vertex, fan_vertices);

    let mut step = 1;
    while step < fan_segment_span {
        for segment in (0..fan_segment_span).step_by(step * 2) {
            indices.extend([
                fan_vertices + segment as u16,
                fan_vertices + (segment + step) as u16,
                fan_vertices + (segment + step * 2) as u16,
            ]);
        }
        step *= 2;
    }
    if patch_type != PatchType::OuterCurves {
        indices.extend([
            fan_vertices,
            fan_vertices + fan_segment_span as u16,
            midpoint,
        ]);
    }

    let expected = match patch_type {
        PatchType::MidpointFan => (
            MIDPOINT_FAN_PATCH_VERTEX_COUNT,
            MIDPOINT_FAN_PATCH_INDEX_COUNT,
        ),
        PatchType::MidpointFanCenterAa => (
            MIDPOINT_FAN_CENTER_AA_PATCH_VERTEX_COUNT,
            MIDPOINT_FAN_CENTER_AA_PATCH_INDEX_COUNT,
        ),
        PatchType::OuterCurves => (
            OUTER_CURVE_PATCH_VERTEX_COUNT,
            OUTER_CURVE_PATCH_INDEX_COUNT,
        ),
    };
    debug_assert_eq!(vertices.len() - base_vertex as usize, expected.0);
    debug_assert_eq!(indices.len() - base_index, expected.1);
}

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DrawType {
    MidpointFanPatches = 0,
    MidpointFanCenterAaPatches,
    OuterCurvePatches,
    InteriorTriangulation,
    AtlasBlit,
    ImageRect,
    ImageMesh,
    StencilMidpointFanBorrowedCoverage,
    StencilMidpointFans,
    StencilMidpointFanReset,
    StencilDynamicMidpointFans,
    StencilOuterCubicBorrowedCoverage,
    StencilOuterCubics,
    StencilOuterCubicReset,
    StencilDynamicOuterCubics,
    StencilMidpointFanWinding,
    StencilMidpointFanCover,
    StencilOuterCubicWinding,
    StencilOuterCubicCover,
    DepthStrokes,
    DepthAAStrokes,
    DepthAAOuterHairline,
    ClipReset,
    RenderPassInitialize,
    RenderPassResolve,
}

impl DrawType {
    pub(crate) const fn is_image_draw(self) -> bool {
        matches!(self, Self::ImageRect | Self::ImageMesh)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct FlushUniforms {
    pub inverse_viewports: [f32; 4],
    pub render_target_width: u32,
    pub render_target_height: u32,
    pub color_clear_value: u32,
    pub coverage_clear_value: u32,
    pub render_target_update_bounds: [i32; 4],
    pub atlas_texture_inverse_size: [f32; 2],
    pub atlas_content_inverse_viewport: [f32; 2],
    pub coverage_buffer_prefix: u32,
    pub epsilon_for_pseudo_memory_barrier: f32,
    pub path_id_granularity: u32,
    pub vertex_discard_value: f32,
    pub mip_map_lod_bias: f32,
    pub max_path_id: u32,
    pub dither_scale: f32,
    pub dither_bias: f32,
    pub dither_conversion_to_rgb10: f32,
    pub wireframe_enabled: u32,
    pub render_target_bottom_up: u32,
    pub grad_texture_y_scale: f32,
    pub grad_texture_y_bias: f32,
    pub padding: [u8; 140],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct AtlasTransform {
    pub scale_factor: f32,
    pub translate_x: f32,
    pub translate_y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct CoverageBufferRange {
    pub offset: u32,
    pub pitch: u32,
    pub offset_x: f32,
    pub offset_y: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct PathData {
    pub matrix: [f32; 6],
    pub paint_params: u32,
    pub color_or_idx: u32,
    pub stroke_radius: f32,
    pub feather_radius: f32,
    pub unused: [u32; 2],
    // Upstream union: feather atlas transform OR clockwise coverage range.
    pub atlas_or_coverage: [u32; 4],
}

impl PathData {
    pub(crate) fn new(matrix: Mat2D, stroke_radius: f32, feather_radius: f32) -> Self {
        Self {
            matrix: matrix.0,
            paint_params: if stroke_radius != 0.0 || feather_radius != 0.0 {
                0x8000
            } else {
                0
            },
            stroke_radius,
            feather_radius,
            ..Self::zeroed()
        }
    }

    pub(crate) fn with_atlas_transform(mut self, atlas: AtlasTransform) -> Self {
        self.atlas_or_coverage = [
            atlas.scale_factor.to_bits(),
            atlas.translate_x.to_bits(),
            atlas.translate_y.to_bits(),
            0,
        ];
        self
    }

    pub(crate) fn with_coverage_buffer_range(mut self, range: CoverageBufferRange) -> Self {
        self.atlas_or_coverage = [
            range.offset,
            range.pitch,
            range.offset_x.to_bits(),
            range.offset_y.to_bits(),
        ];
        self
    }

    pub(crate) fn with_z_index(mut self, z_index: u16) -> Self {
        self.paint_params = (self.paint_params & 0xffff) | (u32::from(z_index) << 16);
        self
    }

    pub(crate) fn with_has_image(mut self) -> Self {
        self.paint_params |= 0x800;
        self
    }
}

fn swizzle_rive_color_to_rgba_premul_additive(
    color: ColorInt,
    blend_mode: BlendMode,
    additiveness: f32,
) -> u32 {
    assert!(additiveness >= 0.0 && additiveness <= 1.0);
    let complement = if blend_mode == BlendMode::SrcOver {
        1.0 - additiveness
    } else {
        1.0
    };
    let rgba = swizzle_rive_color_to_rgba_premul(color);
    (rgba & 0x00ff_ffff) | ((((color >> 24) as f32 * complement + 0.5) as u32) << 24)
}

impl PathData {
    fn fill_flag(fill_rule: FillRule) -> u32 {
        match fill_rule {
            FillRule::NonZero | FillRule::Clockwise => 0x100,
            FillRule::EvenOdd => 0x200,
        }
    }

    pub(crate) fn with_solid(
        self,
        color: ColorInt,
        fill_rule: FillRule,
        blend_mode: BlendMode,
        solid_unmultiplied: bool,
        additiveness: f32,
    ) -> Self {
        assert!(additiveness >= 0.0 && additiveness <= 1.0);
        Self {
            paint_params: (self.paint_params & 0xffff8000)
                | PaintType::SolidColor as u32
                | Self::fill_flag(fill_rule)
                | blend_mode_id(blend_mode) << 4,
            color_or_idx: if solid_unmultiplied && blend_mode != BlendMode::SrcOver {
                swizzle_rive_color_to_rgba(color)
            } else {
                swizzle_rive_color_to_rgba_premul_additive(color, blend_mode, additiveness)
            },
            ..self
        }
    }

    pub(crate) fn with_solid_stroke(
        self,
        color: ColorInt,
        blend_mode: BlendMode,
        solid_unmultiplied: bool,
        additiveness: f32,
    ) -> Self {
        assert!(additiveness >= 0.0 && additiveness <= 1.0);
        Self {
            paint_params: (self.paint_params & 0xffff8000)
                | PaintType::SolidColor as u32
                | blend_mode_id(blend_mode) << 4,
            color_or_idx: if solid_unmultiplied && blend_mode != BlendMode::SrcOver {
                swizzle_rive_color_to_rgba(color)
            } else {
                swizzle_rive_color_to_rgba_premul_additive(color, blend_mode, additiveness)
            },
            ..self
        }
    }

    pub(crate) fn with_gradient(
        self,
        paint_type: PaintType,
        fill_rule: FillRule,
        blend_mode: BlendMode,
        additiveness: f32,
    ) -> Self {
        assert!(additiveness >= 0.0 && additiveness <= 1.0);
        debug_assert!(matches!(
            paint_type,
            PaintType::LinearGradient | PaintType::RadialGradient | PaintType::AngularGradient
        ));
        Self {
            paint_params: (self.paint_params & 0xffff8000)
                | paint_type as u32
                | Self::fill_flag(fill_rule)
                | blend_mode_id(blend_mode) << 4,
            color_or_idx: (1.0 - additiveness).to_bits(),
            ..self
        }
    }

    pub(crate) fn with_gradient_stroke(
        self,
        paint_type: PaintType,
        blend_mode: BlendMode,
        additiveness: f32,
    ) -> Self {
        assert!(additiveness >= 0.0 && additiveness <= 1.0);
        debug_assert!(matches!(
            paint_type,
            PaintType::LinearGradient | PaintType::RadialGradient | PaintType::AngularGradient
        ));
        Self {
            paint_params: (self.paint_params & 0xffff8000)
                | paint_type as u32
                | blend_mode_id(blend_mode) << 4,
            color_or_idx: (1.0 - additiveness).to_bits(),
            ..self
        }
    }

    pub(crate) fn with_clip_rect(mut self) -> Self {
        self.paint_params |= PAINT_FLAG_HAS_CLIP_RECT;
        self
    }

    pub(crate) fn with_generic_clockwise_fill(mut self) -> Self {
        self.paint_params &= !(0x100 | 0x200);
        self
    }

    pub(crate) fn with_clip_id(mut self, clip_id: u16) -> Self {
        self.paint_params = (self.paint_params & 0xffff) | (u32::from(clip_id) << 16);
        self
    }

    pub(crate) fn with_clip_update(
        self,
        replacement_id: u16,
        parent_id: u16,
        fill_rule: FillRule,
    ) -> Self {
        Self {
            paint_params: (self.paint_params & 0x8000)
                | Self::fill_flag(fill_rule)
                | u32::from(parent_id) << 16,
            color_or_idx: u32::from(replacement_id) << 16,
            ..self
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct PaintAuxData {
    pub matrix: [f32; 6],
    pub paint_value: [f32; 2],
    pub clip_rect_inverse_matrix: [f32; 6],
    pub inverse_fwidth: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ContourData {
    pub midpoint: [f32; 2],
    pub path_id: u32,
    pub vertex_index0: u32,
}

impl ContourData {
    pub(crate) const fn new(midpoint: [f32; 2], path_id: u32, vertex_index0: u32) -> Self {
        Self {
            midpoint,
            path_id,
            vertex_index0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct TriangleVertex {
    pub point: [f32; 2],
    pub weight_path_id: i32,
}

impl TriangleVertex {
    pub(crate) const fn new(point: [f32; 2], weight: i16, path_id: u16) -> Self {
        Self {
            point,
            weight_path_id: ((weight as i32) << 16) | path_id as i32,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ImageDrawInstanceBase {
    pub view_matrix: [f32; 4],
    pub clip_rect_inverse_matrix: [f32; 4],
    pub translates: [f32; 4],
    pub opacity: f32,
    pub clip_id: u32,
    pub blend_mode: u32,
    pub z_index: u32,
}

impl ImageDrawInstanceBase {
    pub(crate) fn new(
        matrix: Mat2D,
        opacity: f32,
        clip_rect_inverse_matrix: [f32; 6],
        clip_id: u16,
        blend_mode: BlendMode,
        z_index: u32,
    ) -> Self {
        let [xx, yx, xy, yy, tx, ty] = matrix.0;
        let [clip_xx, clip_yx, clip_xy, clip_yy, clip_tx, clip_ty] = clip_rect_inverse_matrix;
        Self {
            view_matrix: [xx, yx, xy, yy],
            clip_rect_inverse_matrix: [clip_xx, clip_yx, clip_xy, clip_yy],
            translates: [tx, ty, clip_tx, clip_ty],
            opacity,
            clip_id: u32::from(clip_id),
            blend_mode: blend_mode_id(blend_mode),
            z_index,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct ImageRectVertex {
    pub position: [f32; 2],
    pub aa_offset: [f32; 2],
}

impl ImageRectVertex {}

pub(crate) const IMAGE_RECT_VERTICES: [ImageRectVertex; 12] = [
    ImageRectVertex {
        position: [0.0, 0.0],
        aa_offset: [0.0, -1.0],
    },
    ImageRectVertex {
        position: [1.0, 0.0],
        aa_offset: [0.0, -1.0],
    },
    ImageRectVertex {
        position: [1.0, 0.0],
        aa_offset: [1.0, 0.0],
    },
    ImageRectVertex {
        position: [1.0, 1.0],
        aa_offset: [1.0, 0.0],
    },
    ImageRectVertex {
        position: [1.0, 1.0],
        aa_offset: [0.0, 1.0],
    },
    ImageRectVertex {
        position: [0.0, 1.0],
        aa_offset: [0.0, 1.0],
    },
    ImageRectVertex {
        position: [0.0, 1.0],
        aa_offset: [-1.0, 0.0],
    },
    ImageRectVertex {
        position: [0.0, 0.0],
        aa_offset: [-1.0, 0.0],
    },
    ImageRectVertex {
        position: [0.0, 0.0],
        aa_offset: [1.0, 1.0],
    },
    ImageRectVertex {
        position: [1.0, 0.0],
        aa_offset: [-1.0, 1.0],
    },
    ImageRectVertex {
        position: [1.0, 1.0],
        aa_offset: [-1.0, -1.0],
    },
    ImageRectVertex {
        position: [0.0, 1.0],
        aa_offset: [1.0, -1.0],
    },
];

pub(crate) const IMAGE_RECT_INDICES: [u16; 42] = [
    8, 0, 9, 9, 0, 1, 1, 2, 9, 9, 2, 10, 10, 2, 3, 3, 4, 10, 10, 4, 11, 11, 4, 5, 5, 6, 11, 11, 6,
    8, 8, 6, 7, 7, 0, 8, 9, 10, 8, 10, 8, 11,
];

pub(crate) const fn swizzle_rive_color_to_rgba(color: ColorInt) -> u32 {
    (color & 0xff00_ff00) | (color.rotate_left(16) & 0x00ff_00ff)
}

pub(crate) fn swizzle_rive_color_to_rgba_premul(color: ColorInt) -> u32 {
    let [alpha, red, green, blue] = color.to_be_bytes();
    let premul = |channel: u8| (u32::from(channel) * u32::from(alpha) + 127) / 255;
    premul(red) | premul(green) << 8 | premul(blue) << 16 | u32::from(alpha) << 24
}

pub(crate) const fn blend_mode_id(mode: BlendMode) -> u32 {
    match mode {
        BlendMode::SrcOver => 0,
        BlendMode::Additive => {
            debug_assert!(false, "additive should have been resolved to srcOver");
            0
        }
        BlendMode::Screen => 1,
        BlendMode::Overlay => 2,
        BlendMode::Darken => 3,
        BlendMode::Lighten => 4,
        BlendMode::ColorDodge => 5,
        BlendMode::ColorBurn => 6,
        BlendMode::HardLight => 7,
        BlendMode::SoftLight => 8,
        BlendMode::Difference => 9,
        BlendMode::Exclusion => 10,
        BlendMode::Multiply => 11,
        BlendMode::Hue => 12,
        BlendMode::Saturation => 13,
        BlendMode::Color => 14,
        BlendMode::Luminosity => 15,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    #[test]
    fn merged_path_record_keeps_geometry_and_exclusive_tail_payload() {
        let matrix = Mat2D([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        let path = PathData::new(matrix, 2.0, 3.0)
            .with_solid(
                0x8040_2010,
                FillRule::EvenOdd,
                BlendMode::SrcOver,
                true,
                0.0,
            )
            .with_z_index(7)
            .with_atlas_transform(AtlasTransform {
                scale_factor: 2.0,
                translate_x: 3.0,
                translate_y: 4.0,
            });
        assert_eq!(path.matrix, matrix.0);
        assert_eq!(path.paint_params, (7 << 16) | 0x8000 | 0x200 | 1);
        assert_eq!(path.color_or_idx, 0x8008_1020);
        let words: &[u32] = bytemuck::cast_slice(std::slice::from_ref(&path));
        assert_eq!(words[6], path.paint_params);
        assert_eq!(words[7], path.color_or_idx);
        assert_eq!(words[8], 2.0f32.to_bits());
        assert_eq!(words[9], 3.0f32.to_bits());
        assert_eq!(
            &words[12..],
            &[2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits(), 0]
        );
        let path = path
            .with_coverage_buffer_range(CoverageBufferRange {
                offset: 19,
                pitch: 23,
                offset_x: -1.0,
                offset_y: -2.0,
            })
            .with_clip_id(5);
        assert_eq!(path.paint_params >> 16, 5);
        assert_eq!(
            path.atlas_or_coverage,
            [19, 23, (-1.0f32).to_bits(), (-2.0f32).to_bits()]
        );
    }

    #[test]
    fn gpu_upload_records_match_cpp_abi() {
        assert_eq!(size_of::<GradientSpan>(), 16);
        assert_eq!(size_of::<TessVertexSpan>(), 64);
        assert_eq!(size_of::<PatchVertex>(), 32);
        assert_eq!(size_of::<FlushUniforms>(), 256);
        assert_eq!(size_of::<AtlasTransform>(), 12);
        assert_eq!(size_of::<CoverageBufferRange>(), 16);
        assert_eq!(size_of::<PathData>(), 64);
        assert_eq!(size_of::<PaintAuxData>(), 64);
        assert_eq!(size_of::<ContourData>(), 16);
        assert_eq!(size_of::<TriangleVertex>(), 12);
        assert_eq!(size_of::<ImageDrawInstanceBase>(), 64);
        assert_eq!(size_of::<ImageRectVertex>(), 16);
        assert_eq!(size_of::<PaintType>(), 4);
        assert_eq!(size_of::<DrawType>(), 1);
        assert_eq!(align_of::<FlushUniforms>(), 4);

        assert_eq!(offset_of!(PathData, paint_params), 24);
        assert_eq!(offset_of!(PathData, color_or_idx), 28);
        assert_eq!(offset_of!(PathData, stroke_radius), 32);
        assert_eq!(offset_of!(PathData, feather_radius), 36);
        assert_eq!(offset_of!(PathData, unused), 40);
        assert_eq!(offset_of!(PathData, atlas_or_coverage), 48);
        assert_eq!(offset_of!(PaintAuxData, clip_rect_inverse_matrix), 32);
        assert_eq!(offset_of!(ImageDrawInstanceBase, view_matrix), 0);
        assert_eq!(
            offset_of!(ImageDrawInstanceBase, clip_rect_inverse_matrix),
            16
        );
        assert_eq!(offset_of!(ImageDrawInstanceBase, translates), 32);
        assert_eq!(offset_of!(ImageDrawInstanceBase, opacity), 48);
        assert_eq!(offset_of!(ImageDrawInstanceBase, clip_id), 52);
        assert_eq!(offset_of!(ImageDrawInstanceBase, blend_mode), 56);
        assert_eq!(offset_of!(ImageDrawInstanceBase, z_index), 60);
    }

    #[test]
    fn draw_type_discriminants_match_pinned_upstream_order() {
        let draw_types = [
            DrawType::MidpointFanPatches,
            DrawType::MidpointFanCenterAaPatches,
            DrawType::OuterCurvePatches,
            DrawType::InteriorTriangulation,
            DrawType::AtlasBlit,
            DrawType::ImageRect,
            DrawType::ImageMesh,
            DrawType::StencilMidpointFanBorrowedCoverage,
            DrawType::StencilMidpointFans,
            DrawType::StencilMidpointFanReset,
            DrawType::StencilDynamicMidpointFans,
            DrawType::StencilOuterCubicBorrowedCoverage,
            DrawType::StencilOuterCubics,
            DrawType::StencilOuterCubicReset,
            DrawType::StencilDynamicOuterCubics,
            DrawType::StencilMidpointFanWinding,
            DrawType::StencilMidpointFanCover,
            DrawType::StencilOuterCubicWinding,
            DrawType::StencilOuterCubicCover,
            DrawType::DepthStrokes,
            DrawType::DepthAAStrokes,
            DrawType::DepthAAOuterHairline,
            DrawType::ClipReset,
            DrawType::RenderPassInitialize,
            DrawType::RenderPassResolve,
        ];

        for (expected, draw_type) in draw_types.into_iter().enumerate() {
            assert_eq!(draw_type as u8, expected as u8);
        }
    }

    #[test]
    fn tessellation_span_packs_cpp_bitfields() {
        let span = TessVertexSpan::new(
            [[0.0; 2]; 4],
            [0.0; 2],
            3.0,
            -2,
            7,
            4.0,
            -3,
            8,
            9,
            10,
            11,
            0x8000_0012,
        );
        assert_eq!(span.x0_x1 as u32, 0x0007_fffe);
        assert_eq!(span.reflection_x0_x1 as u32, 0x0008_fffd);
        assert_eq!(span.segment_counts, 11 << 20 | 10 << 10 | 9);
        assert_eq!(span.contour_id_with_flags, 0x8000_0012);
    }

    #[test]
    fn color_and_blend_helpers_match_shader_encoding() {
        assert_eq!(swizzle_rive_color_to_rgba(0x8040_2010), 0x8010_2040);
        assert_eq!(swizzle_rive_color_to_rgba_premul(0x8040_2010), 0x8008_1020);
        assert_eq!(swizzle_rive_color_to_rgba_premul(0x8001_0101), 0x8001_0101);
        assert_eq!(blend_mode_id(BlendMode::SrcOver), 0);
        assert_eq!(blend_mode_id(BlendMode::Luminosity), 15);
    }

    #[test]
    fn constructors_match_cpp_record_encoding() {
        let gradient = GradientSpan::new(2, 5, 7, 0x4000_0000, 11, 13);
        assert_eq!(gradient.horizontal_span, 0x0005_0002);
        assert_eq!(gradient.y_with_flags, 0x4000_0007);

        let triangle = TriangleVertex::new([1.0, 2.0], -2, 7);
        assert_eq!(triangle.weight_path_id as u32, 0xfffe_0007);

        let mut patch = PatchVertex::new(1.0, 2.0, 0.5, 12);
        patch.set_mirrored_position(0.0, -2.0, -0.5);
        assert_eq!(patch.mirrored_vertex_id, 0.0);
        assert_eq!(patch.mirrored_outset, -2.0);
        assert_eq!(patch.mirrored_fill_coverage, -0.5);

        let paint = PathData::zeroed().with_solid(
            0x8040_2010,
            FillRule::EvenOdd,
            BlendMode::Multiply,
            true,
            0.0,
        );
        assert_eq!(paint.paint_params, 1 | 0x200 | 11 << 4);
        assert_eq!(paint.color_or_idx, 0x8010_2040);
        assert_eq!(
            PathData::zeroed()
                .with_solid(
                    0x8040_2010,
                    FillRule::EvenOdd,
                    BlendMode::SrcOver,
                    false,
                    0.0
                )
                .color_or_idx,
            0x8008_1020
        );
        // The KHR advanced-blend path also explicitly requests premultiplied solids.
        assert_eq!(
            PathData::zeroed()
                .with_solid(
                    0x8040_2010,
                    FillRule::EvenOdd,
                    BlendMode::Multiply,
                    false,
                    0.0
                )
                .color_or_idx,
            0x8008_1020
        );
        assert_eq!(
            paint.with_clip_rect().paint_params,
            1 | 0x200 | 0x400 | 11 << 4
        );
        assert_eq!(
            paint.with_clip_id(7).paint_params,
            7 << 16 | 1 | 0x200 | 11 << 4
        );
        assert_eq!(
            PathData::zeroed()
                .with_clip_update(7, 3, FillRule::EvenOdd)
                .paint_params,
            3 << 16 | 0x200
        );
        assert_eq!(
            PathData::zeroed()
                .with_clip_update(7, 3, FillRule::EvenOdd)
                .color_or_idx,
            7 << 16
        );
        assert_eq!(
            PathData::zeroed()
                .with_solid(
                    0x8040_2010,
                    FillRule::Clockwise,
                    BlendMode::Multiply,
                    true,
                    0.0
                )
                .with_generic_clockwise_fill()
                .paint_params,
            1 | 11 << 4
        );
        for fill_rule in [FillRule::NonZero, FillRule::EvenOdd, FillRule::Clockwise] {
            assert_eq!(
                PathData::zeroed()
                    .with_solid(0x8040_2010, fill_rule, BlendMode::Multiply, true, 0.0)
                    .with_generic_clockwise_fill()
                    .paint_params
                    & 0x300,
                0
            );
            assert_eq!(
                PathData::zeroed()
                    .with_gradient(
                        PaintType::LinearGradient,
                        fill_rule,
                        BlendMode::Multiply,
                        0.0,
                    )
                    .with_generic_clockwise_fill()
                    .paint_params
                    & 0x300,
                0
            );
            assert_eq!(
                PathData::zeroed()
                    .with_clip_update(7, 3, fill_rule)
                    .with_generic_clockwise_fill()
                    .paint_params
                    & 0x300,
                0
            );
        }
        let stroke =
            PathData::zeroed().with_solid_stroke(0x8040_2010, BlendMode::Multiply, true, 0.0);
        assert_eq!(stroke.paint_params, 1 | 11 << 4);

        let image_paint = PathData::zeroed()
            .with_solid(0x8040_2010, FillRule::NonZero, BlendMode::Screen, true, 0.0)
            .with_has_image();
        assert_eq!(image_paint.paint_params, 1 | 0x100 | 1 << 4 | 0x800);
        assert_eq!(image_paint.color_or_idx, 0x8010_2040);

        let image = ImageDrawInstanceBase::new(
            Mat2D([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]),
            0.5,
            [7.0, 8.0, 9.0, 10.0, 11.0, 12.0],
            13,
            BlendMode::Multiply,
            14,
        );
        assert_eq!(image.view_matrix, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(image.clip_rect_inverse_matrix, [7.0, 8.0, 9.0, 10.0]);
        assert_eq!(image.translates, [5.0, 6.0, 11.0, 12.0]);
        assert_eq!(image.opacity, 0.5);
        assert_eq!(image.clip_id, 13);
        assert_eq!(image.blend_mode, 11);
        assert_eq!(image.z_index, 14);
        assert_eq!(IMAGE_RECT_VERTICES.len(), 12);
        assert_eq!(IMAGE_RECT_INDICES.len(), 42);
        assert_eq!(&IMAGE_RECT_INDICES[..6], &[8, 0, 9, 9, 0, 1]);
    }

    #[test]
    fn patch_buffers_match_cpp_counts_and_topology() {
        // color_ramp.glsl addresses four ramp columns with vertex_id >> 1,
        // which requires the same two vertices per column as upstream.
        assert_eq!(GRAD_SPAN_TRI_STRIP_VERTEX_COUNT, 4 * 2);

        let (vertices, indices) = generate_patch_buffer_data();
        assert_eq!(vertices.len(), PATCH_VERTEX_BUFFER_COUNT);
        assert_eq!(indices.len(), PATCH_INDEX_BUFFER_COUNT);
        assert_eq!(
            &indices[DS_STROKE_BASE_INDEX..DS_STROKE_BASE_INDEX + 6],
            &[0, 2, 1, 1, 2, 3]
        );
        assert_eq!(
            &indices[DS_AA_STROKE_BASE_INDEX..DS_AA_STROKE_BASE_INDEX + 6],
            &[0, 4, 1, 1, 4, 5]
        );
        assert_eq!(&indices[..6], &[0, 1, 2, 2, 1, 3]);
        assert_eq!(
            indices[MIDPOINT_FAN_PATCH_INDEX_COUNT - 3..MIDPOINT_FAN_PATCH_INDEX_COUNT],
            [32, 40, 41]
        );
        assert_eq!(
            indices[MIDPOINT_FAN_PATCH_INDEX_COUNT..][..6],
            [42, 43, 44, 44, 43, 45]
        );
        // Only the old attribute-driven region indexes the vertex buffer;
        // depth/stencil ranges encode shader-generated vertices instead.
        let legacy_count = MIDPOINT_FAN_PATCH_INDEX_COUNT
            + MIDPOINT_FAN_CENTER_AA_PATCH_INDEX_COUNT
            + OUTER_CURVE_PATCH_INDEX_COUNT;
        assert!(
            indices[..legacy_count]
                .iter()
                .all(|index| *index < vertices.len() as u16)
        );
    }
}
