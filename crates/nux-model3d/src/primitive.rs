//! Pure-Rust procedural `Mesh3D` builders producing canonical 56-byte
//! [`PbrVertex`] [`BakedMesh`] geometry streams and local [`Bounds`].
//!
//! All builders enforce hard vertex/index caps, sanitize hostile/non-finite
//! parameters, generate counter-clockwise outward-facing triangles in
//! right-handed Y-up space, and never panic.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::bake::{BakedMesh, PbrVertex};
use crate::model::Bounds;

/// Maximum vertex count permitted for a single procedural mesh.
pub const MAX_PROCEDURAL_VERTICES: usize = 65_536;
/// Maximum index count permitted for a single procedural mesh.
pub const MAX_PROCEDURAL_INDICES: usize = 196_608;

const DEFAULT_COLOR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
const FALLBACK_NORMAL: [f32; 3] = [0.0, 1.0, 0.0];

#[inline]
fn sanitize_positive(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value > 0.0 {
        value
    } else {
        fallback
    }
}

#[inline]
fn sanitize_non_negative(value: f32, fallback: f32) -> f32 {
    if value.is_finite() && value >= 0.0 {
        value
    } else {
        fallback
    }
}

#[inline]
fn vec3_is_finite([x, y, z]: [f32; 3]) -> bool {
    x.is_finite() && y.is_finite() && z.is_finite()
}

#[inline]
fn vec2_is_finite([u, v]: [f32; 2]) -> bool {
    u.is_finite() && v.is_finite()
}

#[inline]
fn vec4_is_finite([r, g, b, a]: [f32; 4]) -> bool {
    r.is_finite() && g.is_finite() && b.is_finite() && a.is_finite()
}

#[inline]
fn normalize3([x, y, z]: [f32; 3]) -> [f32; 3] {
    if !vec3_is_finite([x, y, z]) {
        return FALLBACK_NORMAL;
    }
    let len = (x * x + y * y + z * z).sqrt();
    if len.is_finite() && len > 1e-6 {
        [x / len, y / len, z / len]
    } else {
        FALLBACK_NORMAL
    }
}

fn finalize_mesh(vertices: Vec<PbrVertex>, indices: Vec<u32>) -> (BakedMesh, Bounds) {
    let mut mesh = BakedMesh {
        mesh: 0,
        primitive: 0,
        skin: None,
        rest_has_nonzero_morph: false,
        vertices,
        indices,
        local_center: [0.0, 0.0, 0.0],
    };
    let bounds = compute_mesh_bounds(&mesh);
    mesh.local_center = if bounds.is_empty() {
        [0.0, 0.0, 0.0]
    } else {
        bounds.center()
    };
    (mesh, bounds)
}

/// Builds a centered axis-aligned box of size `(w, h, d)` with flat face
/// normals and per-face `[0, 1]` UVs (24 vertices, 36 indices).
pub fn build_box(w: f32, h: f32, d: f32) -> (BakedMesh, Bounds) {
    let hx = 0.5 * sanitize_positive(w, 1.0);
    let hy = 0.5 * sanitize_positive(h, 1.0);
    let hz = 0.5 * sanitize_positive(d, 1.0);

    // Six faces with outward normals and CCW corner order.
    let faces: [([[f32; 3]; 4], [f32; 3]); 6] = [
        // +Z (front)
        (
            [[-hx, -hy, hz], [hx, -hy, hz], [hx, hy, hz], [-hx, hy, hz]],
            [0.0, 0.0, 1.0],
        ),
        // -Z (back)
        (
            [
                [hx, -hy, -hz],
                [-hx, -hy, -hz],
                [-hx, hy, -hz],
                [hx, hy, -hz],
            ],
            [0.0, 0.0, -1.0],
        ),
        // +X (right)
        (
            [[hx, -hy, hz], [hx, -hy, -hz], [hx, hy, -hz], [hx, hy, hz]],
            [1.0, 0.0, 0.0],
        ),
        // -X (left)
        (
            [
                [-hx, -hy, -hz],
                [-hx, -hy, hz],
                [-hx, hy, hz],
                [-hx, hy, -hz],
            ],
            [-1.0, 0.0, 0.0],
        ),
        // +Y (top)
        (
            [[-hx, hy, hz], [hx, hy, hz], [hx, hy, -hz], [-hx, hy, -hz]],
            [0.0, 1.0, 0.0],
        ),
        // -Y (bottom)
        (
            [
                [-hx, -hy, -hz],
                [hx, -hy, -hz],
                [hx, -hy, hz],
                [-hx, -hy, hz],
            ],
            [0.0, -1.0, 0.0],
        ),
    ];
    let face_uvs: [[f32; 2]; 4] = [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];

    let mut vertices = Vec::with_capacity(24);
    let mut indices = Vec::with_capacity(36);
    for (corners, normal) in faces {
        let base = u32::try_from(vertices.len()).unwrap_or(0);
        for (position, uv) in corners.into_iter().zip(face_uvs) {
            vertices.push(PbrVertex {
                position,
                normal,
                uv,
                color: DEFAULT_COLOR,
                uv1: uv,
            });
        }
        indices.extend_from_slice(&[
            base,
            base.saturating_add(1),
            base.saturating_add(2),
            base,
            base.saturating_add(2),
            base.saturating_add(3),
        ]);
    }
    finalize_mesh(vertices, indices)
}

/// Builds a UV sphere centered at the origin with smooth outward normals.
/// `segments` is clamped to `3..=255` and `rings` to `2..=128` to stay safely
/// within [`MAX_PROCEDURAL_VERTICES`] and [`MAX_PROCEDURAL_INDICES`].
pub fn build_sphere(radius: f32, segments: u32, rings: u32) -> (BakedMesh, Bounds) {
    let radius = sanitize_positive(radius, 0.5);
    let segs = segments.clamp(3, 255);
    let rings = rings.clamp(2, 128);
    let stride = segs.saturating_add(1);
    let vert_cap = usize::try_from(stride)
        .unwrap_or(0)
        .saturating_mul(usize::try_from(rings.saturating_add(1)).unwrap_or(0));
    let idx_cap = usize::try_from(segs)
        .unwrap_or(0)
        .saturating_mul(usize::try_from(rings).unwrap_or(0))
        .saturating_mul(6);

    let mut vertices = Vec::with_capacity(vert_cap);
    let mut indices = Vec::with_capacity(idx_cap);

    for r in 0..=rings {
        let v = r as f32 / rings as f32;
        let phi = v * PI;
        let (sin_phi, cos_phi) = phi.sin_cos();
        for s in 0..=segs {
            let u = s as f32 / segs as f32;
            let theta = u * TAU;
            let (sin_theta, cos_theta) = theta.sin_cos();
            let normal = [sin_phi * sin_theta, cos_phi, sin_phi * cos_theta];
            let position = [normal[0] * radius, normal[1] * radius, normal[2] * radius];
            let uv = [u, v];
            vertices.push(PbrVertex {
                position,
                normal,
                uv,
                color: DEFAULT_COLOR,
                uv1: uv,
            });
        }
    }

    let last_ring = rings.saturating_sub(1);
    for r in 0..rings {
        let row0 = r.saturating_mul(stride);
        let row1 = r.saturating_add(1).saturating_mul(stride);
        for s in 0..segs {
            let i00 = row0.saturating_add(s);
            let i01 = i00.saturating_add(1);
            let i10 = row1.saturating_add(s);
            let i11 = i10.saturating_add(1);
            if r < last_ring {
                indices.extend_from_slice(&[i00, i10, i11]);
            }
            if r > 0 {
                indices.extend_from_slice(&[i00, i11, i01]);
            }
        }
    }
    finalize_mesh(vertices, indices)
}

/// Builds a horizontal XZ plane at `y = 0` facing `+Y`, centered at the origin,
/// subdivided into `subdiv_x × subdiv_z` quads (clamped within procedural caps).
pub fn build_plane(w: f32, d: f32, subdiv_x: u32, subdiv_z: u32) -> (BakedMesh, Bounds) {
    let w = sanitize_positive(w, 1.0);
    let d = sanitize_positive(d, 1.0);
    let sx = usize::try_from(subdiv_x.clamp(1, 32_767)).unwrap_or(1);
    let sx_plus_1 = sx.saturating_add(1);
    let sx_times_6 = sx.saturating_mul(6);
    let max_sz_verts = MAX_PROCEDURAL_VERTICES
        .checked_div(sx_plus_1)
        .unwrap_or(2)
        .saturating_sub(1);
    let max_sz_indices = MAX_PROCEDURAL_INDICES.checked_div(sx_times_6).unwrap_or(1);
    let max_sz = max_sz_verts.min(max_sz_indices).max(1);
    let sz = usize::try_from(subdiv_z).unwrap_or(max_sz).clamp(1, max_sz);

    let stride = u32::try_from(sx_plus_1).unwrap_or(2);
    let vert_count = sx_plus_1.saturating_mul(sz.saturating_add(1));
    let idx_count = sx_times_6.saturating_mul(sz);
    let mut vertices = Vec::with_capacity(vert_count);
    let mut indices = Vec::with_capacity(idx_count);

    for iz in 0..=sz {
        let v = iz as f32 / sz as f32;
        let z = (v - 0.5) * d;
        for ix in 0..=sx {
            let u = ix as f32 / sx as f32;
            let x = (u - 0.5) * w;
            let uv = [u, v];
            vertices.push(PbrVertex {
                position: [x, 0.0, z],
                normal: [0.0, 1.0, 0.0],
                uv,
                color: DEFAULT_COLOR,
                uv1: uv,
            });
        }
    }

    let sx_u32 = u32::try_from(sx).unwrap_or(1);
    let sz_u32 = u32::try_from(sz).unwrap_or(1);
    for iz in 0..sz_u32 {
        let row0 = iz.saturating_mul(stride);
        let row1 = iz.saturating_add(1).saturating_mul(stride);
        for ix in 0..sx_u32 {
            let i00 = row0.saturating_add(ix);
            let i01 = i00.saturating_add(1);
            let i10 = row1.saturating_add(ix);
            let i11 = i10.saturating_add(1);
            indices.extend_from_slice(&[i00, i10, i11, i00, i11, i01]);
        }
    }
    finalize_mesh(vertices, indices)
}

/// Builds a vertical cylinder or frustum/cone centered around `y = 0` with
/// smooth side normals and flat end caps (omitted when the corresponding radius
/// is zero).
pub fn build_cylinder(r_top: f32, r_bot: f32, height: f32, segments: u32) -> (BakedMesh, Bounds) {
    let height = sanitize_positive(height, 1.0);
    let mut r_top = sanitize_non_negative(r_top, 0.5);
    let mut r_bot = sanitize_non_negative(r_bot, 0.5);
    if r_top == 0.0 && r_bot == 0.0 {
        r_top = 0.5;
        r_bot = 0.5;
    }
    let segs = segments.clamp(3, 1_024);
    let half_h = 0.5 * height;

    let dr = r_bot - r_top;
    let slope_len = height.hypot(dr);
    let (nr, ny) = if slope_len.is_finite() && slope_len > 1e-6 {
        (height / slope_len, dr / slope_len)
    } else {
        (1.0, 0.0)
    };

    let mut vertices = Vec::with_capacity(
        usize::try_from(segs.saturating_add(1))
            .unwrap_or(0)
            .saturating_mul(4)
            .saturating_add(2),
    );
    let mut indices = Vec::with_capacity(usize::try_from(segs).unwrap_or(0).saturating_mul(12));

    // Side wall: pairs of (top, bottom) vertices per segment column.
    let side_base = u32::try_from(vertices.len()).unwrap_or(0);
    for s in 0..=segs {
        let u = s as f32 / segs as f32;
        let theta = u * TAU;
        let (st, ct) = theta.sin_cos();
        let normal = normalize3([st * nr, ny, ct * nr]);
        let uv_top = [u, 0.0];
        let uv_bot = [u, 1.0];
        vertices.push(PbrVertex {
            position: [st * r_top, half_h, ct * r_top],
            normal,
            uv: uv_top,
            color: DEFAULT_COLOR,
            uv1: uv_top,
        });
        vertices.push(PbrVertex {
            position: [st * r_bot, -half_h, ct * r_bot],
            normal,
            uv: uv_bot,
            color: DEFAULT_COLOR,
            uv1: uv_bot,
        });
    }
    for s in 0..segs {
        let c0 = side_base.saturating_add(s.saturating_mul(2));
        let top0 = c0;
        let bot0 = c0.saturating_add(1);
        let top1 = c0.saturating_add(2);
        let bot1 = c0.saturating_add(3);
        if r_bot > 0.0 {
            indices.extend_from_slice(&[top0, bot0, bot1]);
        }
        if r_top > 0.0 {
            indices.extend_from_slice(&[top0, bot1, top1]);
        }
    }

    // Top cap (+Y).
    if r_top > 0.0 {
        let center_idx = u32::try_from(vertices.len()).unwrap_or(0);
        vertices.push(PbrVertex {
            position: [0.0, half_h, 0.0],
            normal: [0.0, 1.0, 0.0],
            uv: [0.5, 0.5],
            color: DEFAULT_COLOR,
            uv1: [0.5, 0.5],
        });
        let rim_base = u32::try_from(vertices.len()).unwrap_or(0);
        for s in 0..=segs {
            let u = s as f32 / segs as f32;
            let (st, ct) = (u * TAU).sin_cos();
            let uv = [0.5 + 0.5 * st, 0.5 - 0.5 * ct];
            vertices.push(PbrVertex {
                position: [st * r_top, half_h, ct * r_top],
                normal: [0.0, 1.0, 0.0],
                uv,
                color: DEFAULT_COLOR,
                uv1: uv,
            });
        }
        for s in 0..segs {
            let r0 = rim_base.saturating_add(s);
            let r1 = r0.saturating_add(1);
            indices.extend_from_slice(&[center_idx, r0, r1]);
        }
    }

    // Bottom cap (-Y).
    if r_bot > 0.0 {
        let center_idx = u32::try_from(vertices.len()).unwrap_or(0);
        vertices.push(PbrVertex {
            position: [0.0, -half_h, 0.0],
            normal: [0.0, -1.0, 0.0],
            uv: [0.5, 0.5],
            color: DEFAULT_COLOR,
            uv1: [0.5, 0.5],
        });
        let rim_base = u32::try_from(vertices.len()).unwrap_or(0);
        for s in 0..=segs {
            let u = s as f32 / segs as f32;
            let (st, ct) = (u * TAU).sin_cos();
            let uv = [0.5 + 0.5 * st, 0.5 + 0.5 * ct];
            vertices.push(PbrVertex {
                position: [st * r_bot, -half_h, ct * r_bot],
                normal: [0.0, -1.0, 0.0],
                uv,
                color: DEFAULT_COLOR,
                uv1: uv,
            });
        }
        for s in 0..segs {
            let r0 = rim_base.saturating_add(s);
            let r1 = r0.saturating_add(1);
            indices.extend_from_slice(&[center_idx, r1, r0]);
        }
    }

    finalize_mesh(vertices, indices)
}

/// Builds a vertical Y-aligned capsule centered at the origin.
/// `height` specifies the total tip-to-tip height (clamped to at least
/// `2 * radius`, degrading smoothly to a sphere when `height <= 2 * radius`).
pub fn build_capsule(radius: f32, height: f32, segments: u32) -> (BakedMesh, Bounds) {
    let radius = sanitize_positive(radius, 0.5);
    let total_height = sanitize_non_negative(height, 2.0 * radius);
    let cyl_half = (total_height - 2.0 * radius).max(0.0) * 0.5;
    let segs = segments.clamp(3, 240);
    let hemi_rings = (segs / 4).clamp(4, 60);

    let arc_hemi = FRAC_PI_2 * radius;
    let arc_total = (2.0 * arc_hemi + 2.0 * cyl_half).max(1e-6);

    // Collect latitude ring descriptors: (y, ring_radius, ny, nr, v).
    let mut ring_rows: Vec<(f32, f32, f32, f32, f32)> = Vec::with_capacity(
        usize::try_from(hemi_rings)
            .unwrap_or(4)
            .saturating_mul(2)
            .saturating_add(2),
    );
    // Top hemisphere: north pole (phi=0) down to top equator (phi=PI/2).
    for i in 0..=hemi_rings {
        let t = i as f32 / hemi_rings as f32;
        let phi = t * FRAC_PI_2;
        let (sin_p, cos_p) = phi.sin_cos();
        let v = (radius * phi) / arc_total;
        ring_rows.push((cyl_half + radius * cos_p, radius * sin_p, cos_p, sin_p, v));
    }
    // Bottom hemisphere: bottom equator (phi=PI/2) down to south pole (phi=PI).
    // When cyl_half == 0, omit the duplicate equator ring.
    let bot_start = if cyl_half > 0.0 { 0 } else { 1 };
    for i in bot_start..=hemi_rings {
        let t = i as f32 / hemi_rings as f32;
        let phi = FRAC_PI_2 + t * FRAC_PI_2;
        let (sin_p, cos_p) = phi.sin_cos();
        let v = (arc_hemi + 2.0 * cyl_half + radius * (t * FRAC_PI_2)) / arc_total;
        ring_rows.push((-cyl_half + radius * cos_p, radius * sin_p, cos_p, sin_p, v));
    }

    let stride = segs.saturating_add(1);
    let ring_count = u32::try_from(ring_rows.len()).unwrap_or(0);
    let mut vertices = Vec::with_capacity(
        usize::try_from(ring_count)
            .unwrap_or(0)
            .saturating_mul(usize::try_from(stride).unwrap_or(0)),
    );
    for &(y, ring_r, ny, nr, v) in &ring_rows {
        for s in 0..=segs {
            let u = s as f32 / segs as f32;
            let (st, ct) = (u * TAU).sin_cos();
            let position = [st * ring_r, y, ct * ring_r];
            let normal = normalize3([st * nr, ny, ct * nr]);
            let uv = [u, v];
            vertices.push(PbrVertex {
                position,
                normal,
                uv,
                color: DEFAULT_COLOR,
                uv1: uv,
            });
        }
    }

    let ring_spans = ring_count.saturating_sub(1);
    let last_span = ring_spans.saturating_sub(1);
    let mut indices = Vec::with_capacity(
        usize::try_from(ring_spans)
            .unwrap_or(0)
            .saturating_mul(usize::try_from(segs).unwrap_or(0))
            .saturating_mul(6),
    );
    for r in 0..ring_spans {
        let row0 = r.saturating_mul(stride);
        let row1 = r.saturating_add(1).saturating_mul(stride);
        for s in 0..segs {
            let i00 = row0.saturating_add(s);
            let i01 = i00.saturating_add(1);
            let i10 = row1.saturating_add(s);
            let i11 = i10.saturating_add(1);
            if r < last_span {
                indices.extend_from_slice(&[i00, i10, i11]);
            }
            if r > 0 {
                indices.extend_from_slice(&[i00, i11, i01]);
            }
        }
    }

    finalize_mesh(vertices, indices)
}

/// Validates and builds a custom procedural [`BakedMesh`] + local [`Bounds`]
/// from caller-supplied attribute slices.
///
/// Enforces [`MAX_PROCEDURAL_VERTICES`], [`MAX_PROCEDURAL_INDICES`], matching
/// attribute lengths, finite floating-point data, non-empty triangle lists, and
/// in-bounds vertex indices. When `normals` is `None`, area-weighted smooth
/// vertex normals are computed automatically via [`recompute_mesh_normals`].
pub fn build_from_data(
    positions: &[[f32; 3]],
    normals: Option<&[[f32; 3]]>,
    uvs: Option<&[[f32; 2]]>,
    colors: Option<&[[f32; 4]]>,
    indices: &[u32],
) -> Result<(BakedMesh, Bounds), String> {
    if positions.is_empty() {
        return Err("procedural mesh must have at least one vertex".to_owned());
    }
    if positions.len() > MAX_PROCEDURAL_VERTICES {
        return Err(format!(
            "procedural mesh vertex count {} exceeds cap {}",
            positions.len(),
            MAX_PROCEDURAL_VERTICES
        ));
    }
    if indices.is_empty() {
        return Err("procedural mesh must have at least one triangle".to_owned());
    }
    if indices.len() > MAX_PROCEDURAL_INDICES {
        return Err(format!(
            "procedural mesh index count {} exceeds cap {}",
            indices.len(),
            MAX_PROCEDURAL_INDICES
        ));
    }
    if !indices.len().is_multiple_of(3) {
        return Err(format!(
            "procedural mesh index count {} must be a multiple of 3",
            indices.len()
        ));
    }
    if let Some(ns) = normals
        && ns.len() != positions.len()
    {
        return Err(format!(
            "normals length {} does not match positions length {}",
            ns.len(),
            positions.len()
        ));
    }
    if let Some(us) = uvs
        && us.len() != positions.len()
    {
        return Err(format!(
            "uvs length {} does not match positions length {}",
            us.len(),
            positions.len()
        ));
    }
    if let Some(cs) = colors
        && cs.len() != positions.len()
    {
        return Err(format!(
            "colors length {} does not match positions length {}",
            cs.len(),
            positions.len()
        ));
    }

    for (i, &p) in positions.iter().enumerate() {
        if !vec3_is_finite(p) {
            return Err(format!("non-finite vertex position at index {i}"));
        }
    }
    if let Some(ns) = normals {
        for (i, &n) in ns.iter().enumerate() {
            if !vec3_is_finite(n) {
                return Err(format!("non-finite vertex normal at index {i}"));
            }
        }
    }
    if let Some(us) = uvs {
        for (i, &u) in us.iter().enumerate() {
            if !vec2_is_finite(u) {
                return Err(format!("non-finite vertex uv at index {i}"));
            }
        }
    }
    if let Some(cs) = colors {
        for (i, &c) in cs.iter().enumerate() {
            if !vec4_is_finite(c) {
                return Err(format!("non-finite vertex color at index {i}"));
            }
        }
    }

    let vert_count = positions.len();
    for (i, &idx) in indices.iter().enumerate() {
        let idx_usize = usize::try_from(idx).unwrap_or(usize::MAX);
        if idx_usize >= vert_count {
            return Err(format!(
                "index {idx} at position {i} out of bounds for {vert_count} vertices"
            ));
        }
    }

    let mut vertices = Vec::with_capacity(vert_count);
    for (i, &position) in positions.iter().enumerate() {
        let normal = normals
            .and_then(|ns| ns.get(i).copied())
            .map(normalize3)
            .unwrap_or(FALLBACK_NORMAL);
        let uv = uvs.and_then(|us| us.get(i).copied()).unwrap_or([0.0, 0.0]);
        let color = colors
            .and_then(|cs| cs.get(i).copied())
            .unwrap_or(DEFAULT_COLOR);
        vertices.push(PbrVertex {
            position,
            normal,
            uv,
            color,
            uv1: uv,
        });
    }

    let mut mesh = BakedMesh {
        mesh: 0,
        primitive: 0,
        skin: None,
        rest_has_nonzero_morph: false,
        vertices,
        indices: indices.to_vec(),
        local_center: [0.0, 0.0, 0.0],
    };
    if normals.is_none() {
        recompute_mesh_normals(&mut mesh);
    }
    let bounds = compute_mesh_bounds(&mesh);
    mesh.local_center = if bounds.is_empty() {
        [0.0, 0.0, 0.0]
    } else {
        bounds.center()
    };
    Ok((mesh, bounds))
}

/// Recomputes area-weighted smooth vertex normals in place from `mesh.indices`
/// and vertex positions (useful after dynamic `updatePositions`).
///
/// Degenerate or unreferenced vertices fall back cleanly to `[0.0, 1.0, 0.0]`.
pub fn recompute_mesh_normals(mesh: &mut BakedMesh) {
    let mut accum = vec![[0.0f64; 3]; mesh.vertices.len()];
    for &[i0_u32, i1_u32, i2_u32] in mesh.indices.as_chunks::<3>().0 {
        let (Ok(i0), Ok(i1), Ok(i2)) = (
            usize::try_from(i0_u32),
            usize::try_from(i1_u32),
            usize::try_from(i2_u32),
        ) else {
            continue;
        };
        let (Some(v0), Some(v1), Some(v2)) = (
            mesh.vertices.get(i0),
            mesh.vertices.get(i1),
            mesh.vertices.get(i2),
        ) else {
            continue;
        };
        if !vec3_is_finite(v0.position)
            || !vec3_is_finite(v1.position)
            || !vec3_is_finite(v2.position)
        {
            continue;
        }
        let e1 = [
            f64::from(v1.position[0]) - f64::from(v0.position[0]),
            f64::from(v1.position[1]) - f64::from(v0.position[1]),
            f64::from(v1.position[2]) - f64::from(v0.position[2]),
        ];
        let e2 = [
            f64::from(v2.position[0]) - f64::from(v0.position[0]),
            f64::from(v2.position[1]) - f64::from(v0.position[1]),
            f64::from(v2.position[2]) - f64::from(v0.position[2]),
        ];
        // Unnormalized cross product has magnitude 2 * triangle_area.
        let face = [
            e1[1] * e2[2] - e1[2] * e2[1],
            e1[2] * e2[0] - e1[0] * e2[2],
            e1[0] * e2[1] - e1[1] * e2[0],
        ];
        if !(face[0].is_finite() && face[1].is_finite() && face[2].is_finite()) {
            continue;
        }
        for idx in [i0, i1, i2] {
            if let Some(slot) = accum.get_mut(idx) {
                slot[0] += face[0];
                slot[1] += face[1];
                slot[2] += face[2];
            }
        }
    }

    for (vertex, sum) in mesh.vertices.iter_mut().zip(accum) {
        let len = (sum[0] * sum[0] + sum[1] * sum[1] + sum[2] * sum[2]).sqrt();
        if len.is_finite() && len > 1e-12 {
            vertex.normal = [
                (sum[0] / len) as f32,
                (sum[1] / len) as f32,
                (sum[2] / len) as f32,
            ];
        } else {
            vertex.normal = FALLBACK_NORMAL;
        }
    }
}

/// Computes the local-space axis-aligned [`Bounds`] of all finite vertex
/// positions in `mesh`.
pub fn compute_mesh_bounds(mesh: &BakedMesh) -> Bounds {
    let mut bounds = Bounds::EMPTY;
    for vertex in &mesh.vertices {
        if vec3_is_finite(vertex.position) {
            bounds.include(vertex.position);
        }
    }
    bounds
}

/// Packs `mesh` into little-endian GPU vertex bytes (`56 B` [`PbrVertex`]
/// stride) and `u32` little-endian index bytes.
pub fn pack_baked_mesh_bytes(mesh: &BakedMesh) -> (Vec<u8>, Vec<u8>) {
    (mesh.vertex_bytes(), mesh.index_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_valid_ccw_mesh(mesh: &BakedMesh, bounds: &Bounds) {
        assert!(!mesh.vertices.is_empty());
        assert!(!mesh.indices.is_empty());
        assert_eq!(mesh.indices.len() % 3, 0);
        assert!(mesh.vertices.len() <= MAX_PROCEDURAL_VERTICES);
        assert!(mesh.indices.len() <= MAX_PROCEDURAL_INDICES);
        assert!(!bounds.is_empty());

        for v in &mesh.vertices {
            assert!(
                vec3_is_finite(v.position),
                "non-finite pos: {:?}",
                v.position
            );
            assert!(
                vec3_is_finite(v.normal),
                "non-finite normal: {:?}",
                v.normal
            );
            let nlen =
                (v.normal[0] * v.normal[0] + v.normal[1] * v.normal[1] + v.normal[2] * v.normal[2])
                    .sqrt();
            assert!((nlen - 1.0).abs() < 1e-4, "non-unit normal: {:?}", v.normal);
            assert!(vec2_is_finite(v.uv));
            assert!(vec2_is_finite(v.uv1));
            assert!(vec4_is_finite(v.color));
            for axis in 0..3 {
                assert!(v.position[axis] >= bounds.min[axis] - 1e-5);
                assert!(v.position[axis] <= bounds.max[axis] + 1e-5);
            }
        }

        for tri in mesh.indices.chunks_exact(3) {
            let v0 = &mesh.vertices[tri[0] as usize];
            let v1 = &mesh.vertices[tri[1] as usize];
            let v2 = &mesh.vertices[tri[2] as usize];
            let e1 = [
                v1.position[0] - v0.position[0],
                v1.position[1] - v0.position[1],
                v1.position[2] - v0.position[2],
            ];
            let e2 = [
                v2.position[0] - v0.position[0],
                v2.position[1] - v0.position[1],
                v2.position[2] - v0.position[2],
            ];
            let face = [
                e1[1] * e2[2] - e1[2] * e2[1],
                e1[2] * e2[0] - e1[0] * e2[2],
                e1[0] * e2[1] - e1[1] * e2[0],
            ];
            let area2 = (face[0] * face[0] + face[1] * face[1] + face[2] * face[2]).sqrt();
            if area2 > 1e-7 {
                let avg_n = [
                    v0.normal[0] + v1.normal[0] + v2.normal[0],
                    v0.normal[1] + v1.normal[1] + v2.normal[1],
                    v0.normal[2] + v1.normal[2] + v2.normal[2],
                ];
                let dot = face[0] * avg_n[0] + face[1] * avg_n[1] + face[2] * avg_n[2];
                assert!(
                    dot > 0.0,
                    "triangle {:?} has CW/inward winding (dot={dot}, face={face:?}, avg_n={avg_n:?})",
                    tri
                );
            }
        }

        let (vb, ib) = pack_baked_mesh_bytes(mesh);
        assert_eq!(vb.len(), mesh.vertices.len() * PbrVertex::STRIDE_BYTES);
        assert_eq!(ib.len(), mesh.indices.len() * 4);
    }

    #[test]
    fn built_in_primitives_have_valid_ccw_geometry_and_exact_bounds() {
        let (box_m, box_b) = build_box(2.0, 4.0, 6.0);
        assert_valid_ccw_mesh(&box_m, &box_b);
        assert_eq!(box_m.vertices.len(), 24);
        assert_eq!(box_m.indices.len(), 36);
        assert_eq!(box_b.min, [-1.0, -2.0, -3.0]);
        assert_eq!(box_b.max, [1.0, 2.0, 3.0]);

        let (sph_m, sph_b) = build_sphere(1.5, 16, 12);
        assert_valid_ccw_mesh(&sph_m, &sph_b);
        assert!((sph_b.min[1] + 1.5).abs() < 1e-4);
        assert!((sph_b.max[1] - 1.5).abs() < 1e-4);

        let (pln_m, pln_b) = build_plane(10.0, 4.0, 4, 2);
        assert_valid_ccw_mesh(&pln_m, &pln_b);
        assert_eq!(pln_m.vertices.len(), 15);
        assert_eq!(pln_m.indices.len(), 48);
        assert_eq!(pln_b.min, [-5.0, 0.0, -2.0]);
        assert_eq!(pln_b.max, [5.0, 0.0, 2.0]);

        let (cyl_m, cyl_b) = build_cylinder(0.5, 1.0, 3.0, 20);
        assert_valid_ccw_mesh(&cyl_m, &cyl_b);
        assert!((cyl_b.min[1] + 1.5).abs() < 1e-4);
        assert!((cyl_b.max[1] - 1.5).abs() < 1e-4);

        // Cone (r_top == 0) and inverted cone (r_bot == 0).
        let (cone_m, cone_b) = build_cylinder(0.0, 1.0, 2.0, 12);
        assert_valid_ccw_mesh(&cone_m, &cone_b);
        let (inv_cone_m, inv_cone_b) = build_cylinder(1.0, 0.0, 2.0, 12);
        assert_valid_ccw_mesh(&inv_cone_m, &inv_cone_b);

        // Capsule with barrel and sphere-degenerate capsule (height <= 2*r).
        let (cap_m, cap_b) = build_capsule(0.5, 2.5, 16);
        assert_valid_ccw_mesh(&cap_m, &cap_b);
        assert!((cap_b.min[1] + 1.25).abs() < 1e-4);
        assert!((cap_b.max[1] - 1.25).abs() < 1e-4);

        let (cap_sph_m, cap_sph_b) = build_capsule(0.5, 0.5, 16);
        assert_valid_ccw_mesh(&cap_sph_m, &cap_sph_b);
        assert!((cap_sph_b.min[1] + 0.5).abs() < 1e-4);
        assert!((cap_sph_b.max[1] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn primitive_builders_sanitize_hostile_and_extreme_parameters() {
        let (b, bb) = build_box(f32::NAN, -5.0, f32::INFINITY);
        assert_valid_ccw_mesh(&b, &bb);

        let (s, sb) = build_sphere(0.0, 0, u32::MAX);
        assert_valid_ccw_mesh(&s, &sb);

        let (p, pb) = build_plane(f32::NEG_INFINITY, 0.0, u32::MAX, u32::MAX);
        assert_valid_ccw_mesh(&p, &pb);

        let (c, cb) = build_cylinder(0.0, 0.0, f32::NAN, u32::MAX);
        assert_valid_ccw_mesh(&c, &cb);

        let (cap, capb) = build_capsule(-1.0, f32::NAN, u32::MAX);
        assert_valid_ccw_mesh(&cap, &capb);
    }

    #[test]
    fn build_from_data_validates_inputs_and_computes_area_weighted_normals() {
        // Two triangles sharing edge (0, 2): one in XY (+Z normal, area 0.5),
        // one in YZ (+X normal, area 1.0) -> shared vertices lean toward +X (2:1).
        let positions = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, -2.0],
        ];
        let indices = [0, 1, 2, 0, 3, 2];
        let (mut mesh, bounds) =
            build_from_data(&positions, None, None, None, &indices).expect("valid custom mesh");
        assert_eq!(bounds.min, [0.0, 0.0, -2.0]);
        assert_eq!(bounds.max, [1.0, 1.0, 0.0]);
        // Vertex 1 belongs only to XY triangle -> exact +Z normal.
        assert!((mesh.vertices[1].normal[2] - 1.0).abs() < 1e-5);
        // Vertex 3 belongs only to YZ triangle -> exact +X normal.
        assert!((mesh.vertices[3].normal[0] - 1.0).abs() < 1e-5);
        // Shared vertex 0 blends (2, 0, 1) normalized -> nx = 2/sqrt(5), nz = 1/sqrt(5).
        let inv_sqrt5 = 1.0 / 5.0f32.sqrt();
        assert!((mesh.vertices[0].normal[0] - 2.0 * inv_sqrt5).abs() < 1e-5);
        assert!((mesh.vertices[0].normal[2] - inv_sqrt5).abs() < 1e-5);

        // Mutating positions and calling recompute_mesh_normals + compute_mesh_bounds updates cleanly.
        mesh.vertices[3].position = [0.0, 0.0, -4.0];
        recompute_mesh_normals(&mut mesh);
        let new_bounds = compute_mesh_bounds(&mesh);
        assert_eq!(new_bounds.min, [0.0, 0.0, -4.0]);
        assert!(mesh.vertices[0].normal[0] > 0.95);

        // Validation error cases.
        assert!(build_from_data(&[], None, None, None, &[0, 1, 2]).is_err());
        assert!(build_from_data(&positions, None, None, None, &[]).is_err());
        assert!(build_from_data(&positions, None, None, None, &[0, 1]).is_err());
        assert!(build_from_data(&positions, None, None, None, &[0, 1, 99]).is_err());
        assert!(
            build_from_data(
                &[[f32::NAN, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]],
                None,
                None,
                None,
                &[0, 1, 2],
            )
            .is_err()
        );
        assert!(
            build_from_data(&positions, Some(&[[0.0, 1.0, 0.0]]), None, None, &[0, 1, 2]).is_err()
        );
        assert!(build_from_data(&positions, None, Some(&[[0.0, 0.0]]), None, &[0, 1, 2]).is_err());
        assert!(
            build_from_data(
                &positions,
                None,
                None,
                Some(&[[1.0, 1.0, 1.0, 1.0]]),
                &[0, 1, 2]
            )
            .is_err()
        );
        // Oversized caps rejected without panicking.
        let huge_verts = vec![[0.0, 0.0, 0.0]; MAX_PROCEDURAL_VERTICES + 1];
        assert!(build_from_data(&huge_verts, None, None, None, &[0, 1, 2]).is_err());
        let huge_indices = vec![0u32; MAX_PROCEDURAL_INDICES + 3];
        assert!(build_from_data(&positions, None, None, None, &huge_indices).is_err());
    }
}
