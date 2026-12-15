//! Shared logical tessellation relocation used by both renderer roots.

use crate::gpu;

/// Sentinel `LogicalTessSpan::reflection_location` for forward-only spans.
pub(crate) const SPAN_REFLECTION_NONE: u32 = u32::MAX;
/// Sentinel `LogicalTessSpan::reflection_location` for reverse-only spans.
pub(crate) const SPAN_REFLECTION_REVERSE_ONLY: u32 = u32::MAX - 1;

/// Pre-filtered (`contour_id != 0`), pre-deduped logical tessellation span.
///
/// Captures the source logical vertex start, width, and reflection mode once so
/// steady-state frames stream spans directly into write-only mapped GPU memory
/// with zero intermediate `Vec` allocations and zero per-frame dedup work.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LogicalTessSpan {
    pub(crate) points: [[f32; 2]; 4],
    pub(crate) join_tangent: [f32; 2],
    pub(crate) segment_counts: u32,
    pub(crate) contour_id_with_flags: u32,
    pub(crate) source_logical_x0: u32,
    pub(crate) vertex_count: u32,
    /// `SPAN_REFLECTION_NONE` for forward-only, `SPAN_REFLECTION_REVERSE_ONLY`
    /// for reverse-only, or the source reflection end location for double-sided.
    pub(crate) reflection_location: u32,
}

#[derive(PartialEq, Eq)]
struct SourceSpanKey {
    points: [[u32; 2]; 4],
    join_tangent: [u32; 2],
    logical_x0: i64,
    logical_x1: i64,
    reflection_location: Option<u32>,
    segment_counts: u32,
    contour_id_with_flags: u32,
}

#[inline(always)]
const fn pack_i16_pair(low: i32, high: i32) -> i32 {
    ((high as u32) << 16 | (low as u16 as u32)) as i32
}

#[inline(always)]
fn parse_source_span(span: &gpu::TessVertexSpan) -> (SourceSpanKey, LogicalTessSpan) {
    let texture_width = gpu::TESS_TEXTURE_WIDTH as u32;
    let (source_x0, source_x1) = span.x_range();
    debug_assert!(span.y >= 0.0 && span.y.fract() == 0.0);
    let reverse_only = span.reflection_y.is_nan() && source_x1 < source_x0;
    let (source_logical_local_x0, source_logical_local_x1) = if reverse_only {
        (source_x1, source_x0)
    } else {
        debug_assert!(source_x1 >= source_x0);
        (source_x0, source_x1)
    };
    let vertex_count = u32::try_from(source_logical_local_x1 - source_logical_local_x0)
        .expect("tessellation span width must be non-negative");
    let source_logical_x0_i64 = (span.y as i64)
        .checked_mul(i64::from(texture_width))
        .and_then(|row| row.checked_add(i64::from(source_logical_local_x0)))
        .expect("tessellation source span location overflow");
    let source_logical_x1_i64 = source_logical_x0_i64
        .checked_add(i64::from(vertex_count))
        .expect("tessellation source span end overflow");
    let source_reflection_location = span.reflection_y.is_finite().then(|| {
        debug_assert!(span.reflection_y >= 0.0 && span.reflection_y.fract() == 0.0);
        let source_reflection_x0 = span.reflection_x0_x1 as i16 as i32;
        #[cfg(debug_assertions)]
        {
            let source_reflection_x1 = (span.reflection_x0_x1 >> 16) as i16 as i32;
            debug_assert!(source_reflection_x0 >= source_reflection_x1);
            debug_assert_eq!(
                source_reflection_x0 - source_reflection_x1,
                vertex_count as i32
            );
        }
        (span.reflection_y as u32)
            .wrapping_mul(texture_width)
            .wrapping_add_signed(source_reflection_x0)
    });
    let key = SourceSpanKey {
        points: span.points.map(|point| point.map(f32::to_bits)),
        join_tangent: span.join_tangent.map(f32::to_bits),
        logical_x0: source_logical_x0_i64,
        logical_x1: source_logical_x1_i64,
        reflection_location: source_reflection_location,
        segment_counts: span.segment_counts,
        contour_id_with_flags: span.contour_id_with_flags,
    };
    let reflection_location = match source_reflection_location {
        Some(loc) => {
            debug_assert!(loc < SPAN_REFLECTION_REVERSE_ONLY);
            loc
        }
        None if reverse_only => SPAN_REFLECTION_REVERSE_ONLY,
        None => SPAN_REFLECTION_NONE,
    };
    let logical = LogicalTessSpan {
        points: span.points,
        join_tangent: span.join_tangent,
        segment_counts: span.segment_counts,
        contour_id_with_flags: span.contour_id_with_flags,
        source_logical_x0: u32::try_from(source_logical_x0_i64)
            .expect("tessellation span start must be non-negative"),
        vertex_count,
        reflection_location,
    };
    (key, logical)
}

/// Compiles raw `TessVertexSpan` fragments into pre-filtered (`contour_id != 0`),
/// pre-deduped `LogicalTessSpan`s suitable for immutable caching on `RiveRenderPath`.
#[allow(dead_code)]
pub(crate) fn compile_logical_spans(spans: &[gpu::TessVertexSpan]) -> Vec<LogicalTessSpan> {
    let mut out = Vec::with_capacity(spans.len());
    let mut previous_key: Option<SourceSpanKey> = None;
    for span in spans {
        if span.contour_id_with_flags & gpu::CONTOUR_ID_MASK == 0 {
            continue;
        }
        let (key, logical) = parse_source_span(span);
        if previous_key.as_ref() == Some(&key) {
            continue;
        }
        previous_key = Some(key);
        out.push(logical);
    }
    out.shrink_to_fit();
    out
}

#[inline(always)]
fn emit_relocated_span<F: FnMut(gpu::TessVertexSpan)>(
    emit: &mut F,
    points: [[f32; 2]; 4],
    join_tangent: [f32; 2],
    segment_counts: u32,
    contour_id_with_flags: u32,
    primary_location: u32,
    vertex_count: u32,
    reflection_location: u32,
) {
    let texture_width = gpu::TESS_TEXTURE_WIDTH as u32;
    let vertex_count_i32 = i32::try_from(vertex_count).expect("tessellation span width fits i32");

    if reflection_location == SPAN_REFLECTION_NONE {
        let mut y = primary_location / texture_width;
        let mut x0 = (primary_location % texture_width) as i32;
        let mut x1 = x0
            .checked_add(vertex_count_i32)
            .expect("tessellation span end overflow");
        loop {
            emit(gpu::TessVertexSpan {
                points,
                join_tangent,
                y: y as f32,
                reflection_y: f32::NAN,
                x0_x1: pack_i16_pair(x0, x1),
                reflection_x0_x1: -1,
                segment_counts,
                contour_id_with_flags,
            });
            if x1 <= gpu::TESS_TEXTURE_WIDTH {
                break;
            }
            y += 1;
            x0 -= gpu::TESS_TEXTURE_WIDTH;
            x1 -= gpu::TESS_TEXTURE_WIDTH;
        }
    } else if reflection_location == SPAN_REFLECTION_REVERSE_ONLY {
        let reverse_location = primary_location
            .checked_add(vertex_count)
            .expect("reverse tessellation span end overflow");
        let reverse_last = reverse_location
            .checked_sub(1)
            .expect("reverse tessellation span underflow");
        let mut reverse_y = reverse_last / texture_width;
        let mut reverse_x0 = (reverse_last % texture_width + 1) as i32;
        let mut reverse_x1 = reverse_x0 - vertex_count_i32;
        loop {
            emit(gpu::TessVertexSpan {
                points,
                join_tangent,
                y: reverse_y as f32,
                reflection_y: f32::NAN,
                x0_x1: pack_i16_pair(reverse_x0, reverse_x1),
                reflection_x0_x1: -1,
                segment_counts,
                contour_id_with_flags,
            });
            if reverse_x1 >= 0 {
                break;
            }
            reverse_y = reverse_y
                .checked_sub(1)
                .expect("reverse tessellation row underflow");
            reverse_x0 = reverse_x0
                .checked_add(gpu::TESS_TEXTURE_WIDTH)
                .expect("reverse tessellation x overflow");
            reverse_x1 = reverse_x1
                .checked_add(gpu::TESS_TEXTURE_WIDTH)
                .expect("reverse tessellation x overflow");
        }
    } else {
        let mut y = primary_location / texture_width;
        let mut x0 = (primary_location % texture_width) as i32;
        let mut x1 = x0
            .checked_add(vertex_count_i32)
            .expect("tessellation span end overflow");
        let reflection_last = reflection_location.wrapping_sub(1);
        let mut reflection_y = reflection_last / texture_width;
        let mut reflection_x0 = (reflection_last % texture_width + 1) as i32;
        let mut reflection_x1 = reflection_x0 - vertex_count_i32;
        loop {
            emit(gpu::TessVertexSpan {
                points,
                join_tangent,
                y: y as f32,
                reflection_y: reflection_y as f32,
                x0_x1: pack_i16_pair(x0, x1),
                reflection_x0_x1: pack_i16_pair(reflection_x0, reflection_x1),
                segment_counts,
                contour_id_with_flags,
            });
            if x1 <= gpu::TESS_TEXTURE_WIDTH && reflection_x1 >= 0 {
                break;
            }
            y += 1;
            x0 -= gpu::TESS_TEXTURE_WIDTH;
            x1 -= gpu::TESS_TEXTURE_WIDTH;
            reflection_y = reflection_y.wrapping_sub(1);
            reflection_x0 += gpu::TESS_TEXTURE_WIDTH;
            reflection_x1 += gpu::TESS_TEXTURE_WIDTH;
        }
    }
}

#[inline(always)]
fn relocate_contour_id_with_flags(contour_id_with_flags: u32, contour_id_offset: u32) -> u32 {
    let local_contour_id = contour_id_with_flags & gpu::CONTOUR_ID_MASK;
    debug_assert_ne!(local_contour_id, 0);
    let global_contour_id = local_contour_id
        .checked_add(contour_id_offset)
        .expect("contour ID relocation overflow");
    debug_assert!(global_contour_id <= gpu::CONTOUR_ID_MASK);
    (contour_id_with_flags & !gpu::CONTOUR_ID_MASK) | global_contour_id
}

/// Streams pre-compiled `LogicalTessSpan`s with a contiguous relocation directly
/// into `emit` with zero allocations.
#[allow(dead_code)]
#[inline]
pub(crate) fn stream_logical_spans_contiguous<F: FnMut(gpu::TessVertexSpan)>(
    spans: &[LogicalTessSpan],
    relocation: u32,
    contour_id_offset: u32,
    mut emit: F,
) {
    for span in spans {
        let primary = span
            .source_logical_x0
            .checked_add(relocation)
            .expect("tessellation span relocation overflow");
        let reflection = if span.reflection_location < SPAN_REFLECTION_REVERSE_ONLY {
            span.reflection_location.wrapping_add(relocation)
        } else {
            span.reflection_location
        };
        let contour_id_with_flags =
            relocate_contour_id_with_flags(span.contour_id_with_flags, contour_id_offset);
        emit_relocated_span(
            &mut emit,
            span.points,
            span.join_tangent,
            span.segment_counts,
            contour_id_with_flags,
            primary,
            span.vertex_count,
            reflection,
        );
    }
}

/// Streams pre-compiled `LogicalTessSpan`s with split borrowed-coverage relocation
/// directly into `emit` with zero allocations.
#[allow(dead_code, clippy::too_many_arguments)]
#[inline]
pub(crate) fn stream_logical_spans_split_borrowed<F: FnMut(gpu::TessVertexSpan)>(
    spans: &[LogicalTessSpan],
    source_primary_base: u32,
    source_reflection_end: u32,
    primary_target: u32,
    reflection_target_end: u32,
    contour_id_offset: u32,
    mut emit: F,
) {
    for span in spans {
        let primary = primary_target
            .checked_add(
                span.source_logical_x0
                    .checked_sub(source_primary_base)
                    .expect("split primary relocation underflow"),
            )
            .expect("split primary relocation overflow");
        let reflection = if span.reflection_location < SPAN_REFLECTION_REVERSE_ONLY {
            let reflection_offset = source_reflection_end
                .checked_sub(span.reflection_location)
                .expect("split reflection offset underflow");
            reflection_target_end
                .checked_sub(reflection_offset)
                .expect("split reflection relocation underflow")
        } else {
            span.reflection_location
        };
        let contour_id_with_flags =
            relocate_contour_id_with_flags(span.contour_id_with_flags, contour_id_offset);
        emit_relocated_span(
            &mut emit,
            span.points,
            span.join_tangent,
            span.segment_counts,
            contour_id_with_flags,
            primary,
            span.vertex_count,
            reflection,
        );
    }
}

/// Streams raw (uncached) `TessVertexSpan`s with contiguous relocation directly
/// into `emit` with zero allocations, collapsing source row-wrap fragments.
#[allow(dead_code)]
#[inline]
pub(crate) fn stream_raw_spans_contiguous<F: FnMut(gpu::TessVertexSpan)>(
    spans: &[gpu::TessVertexSpan],
    relocation: u32,
    contour_id_offset: u32,
    mut emit: F,
) {
    let mut previous_key: Option<SourceSpanKey> = None;
    for span in spans {
        if span.contour_id_with_flags & gpu::CONTOUR_ID_MASK == 0 {
            continue;
        }
        let (key, logical) = parse_source_span(span);
        if previous_key.as_ref() == Some(&key) {
            continue;
        }
        previous_key = Some(key);
        let primary = logical
            .source_logical_x0
            .checked_add(relocation)
            .expect("tessellation span relocation overflow");
        let reflection = if logical.reflection_location < SPAN_REFLECTION_REVERSE_ONLY {
            logical.reflection_location.wrapping_add(relocation)
        } else {
            logical.reflection_location
        };
        let contour_id_with_flags =
            relocate_contour_id_with_flags(logical.contour_id_with_flags, contour_id_offset);
        emit_relocated_span(
            &mut emit,
            logical.points,
            logical.join_tangent,
            logical.segment_counts,
            contour_id_with_flags,
            primary,
            logical.vertex_count,
            reflection,
        );
    }
}

/// Streams raw (uncached) `TessVertexSpan`s with split borrowed-coverage
/// relocation directly into `emit` with zero allocations, collapsing source
/// row-wrap fragments.
#[allow(dead_code, clippy::too_many_arguments)]
#[inline]
pub(crate) fn stream_raw_spans_split_borrowed<F: FnMut(gpu::TessVertexSpan)>(
    spans: &[gpu::TessVertexSpan],
    source_primary_base: u32,
    source_reflection_end: u32,
    primary_target: u32,
    reflection_target_end: u32,
    contour_id_offset: u32,
    mut emit: F,
) {
    let mut previous_key: Option<SourceSpanKey> = None;
    for span in spans {
        if span.contour_id_with_flags & gpu::CONTOUR_ID_MASK == 0 {
            continue;
        }
        let (key, logical) = parse_source_span(span);
        if previous_key.as_ref() == Some(&key) {
            continue;
        }
        previous_key = Some(key);
        let primary = primary_target
            .checked_add(
                logical
                    .source_logical_x0
                    .checked_sub(source_primary_base)
                    .expect("split primary relocation underflow"),
            )
            .expect("split primary relocation overflow");
        let reflection = if logical.reflection_location < SPAN_REFLECTION_REVERSE_ONLY {
            let reflection_offset = source_reflection_end
                .checked_sub(logical.reflection_location)
                .expect("split reflection offset underflow");
            reflection_target_end
                .checked_sub(reflection_offset)
                .expect("split reflection relocation underflow")
        } else {
            logical.reflection_location
        };
        let contour_id_with_flags =
            relocate_contour_id_with_flags(logical.contour_id_with_flags, contour_id_offset);
        emit_relocated_span(
            &mut emit,
            logical.points,
            logical.join_tangent,
            logical.segment_counts,
            contour_id_with_flags,
            primary,
            logical.vertex_count,
            reflection,
        );
    }
}
