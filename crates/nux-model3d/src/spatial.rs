//! Pure-Rust 3D camera projections, matrix inversion, screen/world ray
//! conversion, and spatial queries (AABB, OBB, sphere, triangle, overlaps).
//!
//! All camera matrices match [`crate::bake::orbit_camera_matrices`]: right-handed
//! Y-up view space (camera looks down `-Z`) with WebGPU/Metal `[0, 1]` clip Z.
//! All functions are panic-free and reject/sanitize non-finite inputs cleanly.

use std::f32::consts::PI;

use crate::math::{self, Matrix};

#[inline]
fn vec3_is_finite([x, y, z]: [f32; 3]) -> bool {
    x.is_finite() && y.is_finite() && z.is_finite()
}

#[inline]
fn mat_is_finite(m: &Matrix) -> bool {
    m.iter().all(|v| v.is_finite())
}

#[inline]
fn dot3([ax, ay, az]: [f32; 3], [bx, by, bz]: [f32; 3]) -> f32 {
    ax * bx + ay * by + az * bz
}

#[inline]
fn cross3([ax, ay, az]: [f32; 3], [bx, by, bz]: [f32; 3]) -> [f32; 3] {
    [ay * bz - az * by, az * bx - ax * bz, ax * by - ay * bx]
}

#[inline]
fn normalize3([x, y, z]: [f32; 3]) -> Option<[f32; 3]> {
    if !vec3_is_finite([x, y, z]) {
        return None;
    }
    let len = (x * x + y * y + z * z).sqrt();
    (len.is_finite() && len > 1e-6).then_some([x / len, y / len, z / len])
}

/// Right-handed perspective projection matrix mapping view-space Z in
/// `[-near, -far]` to WebGPU/Metal `[0, 1]` NDC Z (matching `bake.rs`).
pub fn perspective_matrix(fov_y_rad: f32, aspect: f32, near: f32, far: f32) -> Matrix {
    let fov = if fov_y_rad.is_finite() {
        fov_y_rad.clamp(1e-3, PI - 1e-3)
    } else {
        40.0_f32.to_radians()
    };
    let aspect = if aspect.is_finite() && aspect > 1e-4 {
        aspect
    } else {
        1.0
    };
    let near = if near.is_finite() && near > 1e-5 {
        near
    } else {
        0.05
    };
    let far = if far.is_finite() && far > near + 1e-4 {
        far
    } else {
        near + 200.0
    };

    let f = 1.0 / (0.5 * fov).tan();
    let nf = 1.0 / (near - far);
    [
        f / aspect,
        0.0,
        0.0,
        0.0, // col 0
        0.0,
        f,
        0.0,
        0.0, // col 1
        0.0,
        0.0,
        far * nf,
        -1.0, // col 2
        0.0,
        0.0,
        far * near * nf,
        0.0, // col 3
    ]
}

/// Right-handed orthographic projection matrix mapping `[-half_w, half_w]`,
/// `[-half_h, half_h]`, and view-space Z in `[-near, -far]` to WebGPU/Metal
/// `[-1, 1] × [-1, 1] × [0, 1]` NDC.
pub fn ortho_matrix(half_w: f32, half_h: f32, near: f32, far: f32) -> Matrix {
    let hw = if half_w.is_finite() && half_w > 1e-5 {
        half_w
    } else {
        1.0
    };
    let hh = if half_h.is_finite() && half_h > 1e-5 {
        half_h
    } else {
        1.0
    };
    let near = if near.is_finite() { near } else { 0.05 };
    let far = if far.is_finite() && far > near + 1e-4 {
        far
    } else {
        near + 200.0
    };

    let nf = 1.0 / (near - far);
    [
        1.0 / hw,
        0.0,
        0.0,
        0.0, // col 0
        0.0,
        1.0 / hh,
        0.0,
        0.0, // col 1
        0.0,
        0.0,
        nf,
        0.0, // col 2
        0.0,
        0.0,
        near * nf,
        1.0, // col 3
    ]
}

/// Right-handed view matrix placing the camera at `eye`, looking toward
/// `target` (local `-Z`), with `up` orienting local `+Y` (matching `bake.rs`).
pub fn look_at_matrix(eye: [f32; 3], target: [f32; 3], up: [f32; 3]) -> Matrix {
    let eye = if vec3_is_finite(eye) {
        eye
    } else {
        [0.0, 0.0, 0.0]
    };
    let target = if vec3_is_finite(target) {
        target
    } else {
        [eye[0], eye[1], eye[2] - 1.0]
    };
    let up_hint = normalize3(up).unwrap_or([0.0, 1.0, 0.0]);
    let f = normalize3([target[0] - eye[0], target[1] - eye[1], target[2] - eye[2]])
        .unwrap_or([0.0, 0.0, -1.0]);
    let s = normalize3(cross3(f, up_hint)).unwrap_or_else(|| {
        let fallback = if f[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        normalize3(cross3(f, fallback)).unwrap_or([1.0, 0.0, 0.0])
    });
    let u = cross3(s, f);
    [
        s[0],
        u[0],
        -f[0],
        0.0, // col 0
        s[1],
        u[1],
        -f[1],
        0.0, // col 1
        s[2],
        u[2],
        -f[2],
        0.0, // col 2
        -dot3(s, eye),
        -dot3(u, eye),
        dot3(f, eye),
        1.0, // col 3
    ]
}

/// Inverts a column-major 4x4 matrix in `f64` precision. Returns `None` if `m`
/// is singular or contains non-finite elements.
pub fn invert_mat4(m: &Matrix) -> Option<Matrix> {
    if !mat_is_finite(m) {
        return None;
    }
    let a0 = f64::from(m[0]);
    let a1 = f64::from(m[4]);
    let a2 = f64::from(m[8]);
    let a3 = f64::from(m[12]);

    let b0 = f64::from(m[1]);
    let b1 = f64::from(m[5]);
    let b2 = f64::from(m[9]);
    let b3 = f64::from(m[13]);

    let r2_0 = f64::from(m[2]);
    let r2_1 = f64::from(m[6]);
    let r2_2 = f64::from(m[10]);
    let r2_3 = f64::from(m[14]);

    let d0 = f64::from(m[3]);
    let d1 = f64::from(m[7]);
    let d2 = f64::from(m[11]);
    let d3 = f64::from(m[15]);

    let s0 = a0 * b1 - a1 * b0;
    let s1 = a0 * b2 - a2 * b0;
    let s2 = a0 * b3 - a3 * b0;
    let s3 = a1 * b2 - a2 * b1;
    let s4 = a1 * b3 - a3 * b1;
    let s5 = a2 * b3 - a3 * b2;

    let c5 = r2_2 * d3 - r2_3 * d2;
    let c4 = r2_1 * d3 - r2_3 * d1;
    let c3 = r2_1 * d2 - r2_2 * d1;
    let c2 = r2_0 * d3 - r2_3 * d0;
    let c1 = r2_0 * d2 - r2_2 * d0;
    let c0 = r2_0 * d1 - r2_1 * d0;

    let det = s0 * c5 - s1 * c4 + s2 * c3 + s3 * c2 - s4 * c1 + s5 * c0;
    if !det.is_finite() || det.abs() <= 1e-18 {
        return None;
    }
    let inv_det = 1.0 / det;
    let inv = [
        ((b1 * c5 - b2 * c4 + b3 * c3) * inv_det) as f32,
        ((-b0 * c5 + b2 * c2 - b3 * c1) * inv_det) as f32,
        ((b0 * c4 - b1 * c2 + b3 * c0) * inv_det) as f32,
        ((-b0 * c3 + b1 * c1 - b2 * c0) * inv_det) as f32,
        ((-a1 * c5 + a2 * c4 - a3 * c3) * inv_det) as f32,
        ((a0 * c5 - a2 * c2 + a3 * c1) * inv_det) as f32,
        ((-a0 * c4 + a1 * c2 - a3 * c0) * inv_det) as f32,
        ((a0 * c3 - a1 * c1 + a2 * c0) * inv_det) as f32,
        ((d1 * s5 - d2 * s4 + d3 * s3) * inv_det) as f32,
        ((-d0 * s5 + d2 * s2 - d3 * s1) * inv_det) as f32,
        ((d0 * s4 - d1 * s2 + d3 * s0) * inv_det) as f32,
        ((-d0 * s3 + d1 * s1 - d2 * s0) * inv_det) as f32,
        ((-r2_1 * s5 + r2_2 * s4 - r2_3 * s3) * inv_det) as f32,
        ((r2_0 * s5 - r2_2 * s2 + r2_3 * s1) * inv_det) as f32,
        ((-r2_0 * s4 + r2_1 * s2 - r2_3 * s0) * inv_det) as f32,
        ((r2_0 * s3 - r2_1 * s1 + r2_2 * s0) * inv_det) as f32,
    ];
    mat_is_finite(&inv).then_some(inv)
}

#[inline]
fn mul_mat4_vec4(m: &Matrix, [x, y, z, w]: [f32; 4]) -> [f32; 4] {
    [
        m[0] * x + m[4] * y + m[8] * z + m[12] * w,
        m[1] * x + m[5] * y + m[9] * z + m[13] * w,
        m[2] * x + m[6] * y + m[10] * z + m[14] * w,
        m[3] * x + m[7] * y + m[11] * z + m[15] * w,
    ]
}

/// Unprojects local logical screen coordinates `(x, y)` inside a
/// `width × height` viewport (top-left origin) into a world-space ray
/// `(origin, normalized_dir)` using `inv_view_proj` (`[0, 1]` NDC Z).
pub fn screen_to_ray(
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    inv_view_proj: &Matrix,
) -> Option<([f32; 3], [f32; 3])> {
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || !mat_is_finite(inv_view_proj)
    {
        return None;
    }
    let ndc_x = f64::from(x) / f64::from(width) * 2.0 - 1.0;
    let ndc_y = 1.0 - f64::from(y) / f64::from(height) * 2.0;

    // Multiply in f64 and compute the homogeneous depth derivative at z=0:
    //   p(z) = (near_h + z * col2) / (w0 + z * dw)
    //   d/dz (p.xyz / p.w)|_{z=0} = (w0 * col2.xyz - dw * near_h.xyz) / w0^2
    // This handles both finite and infinite/near-zero-W far planes (e.g. near=1e-4, far=1e4)
    // as well as orthographic projections without f32 cancellation or division by zero.
    let m: [f64; 16] = inv_view_proj.map(f64::from);
    let mul4 = |v: [f64; 4]| -> [f64; 4] {
        [
            m[0] * v[0] + m[4] * v[1] + m[8] * v[2] + m[12] * v[3],
            m[1] * v[0] + m[5] * v[1] + m[9] * v[2] + m[13] * v[3],
            m[2] * v[0] + m[6] * v[1] + m[10] * v[2] + m[14] * v[3],
            m[3] * v[0] + m[7] * v[1] + m[11] * v[2] + m[15] * v[3],
        ]
    };
    let near_h = mul4([ndc_x, ndc_y, 0.0, 1.0]);
    let w0 = near_h[3];
    if !w0.is_finite() || w0.abs() <= 1e-12 {
        return None;
    }
    let col2 = [m[8], m[9], m[10], m[11]];
    let dw = col2[3];
    // Verify interior depth z=0.5 lies on the same side of the plane at infinity as z=0.
    let mid_w = w0 + 0.5 * dw;
    if !mid_w.is_finite() || mid_w * w0 <= 0.0 {
        return None;
    }
    let origin = [
        (near_h[0] / w0) as f32,
        (near_h[1] / w0) as f32,
        (near_h[2] / w0) as f32,
    ];
    if !vec3_is_finite(origin) {
        return None;
    }
    let raw_dir = [
        w0 * col2[0] - dw * near_h[0],
        w0 * col2[1] - dw * near_h[1],
        w0 * col2[2] - dw * near_h[2],
    ];
    let len2 = raw_dir[0] * raw_dir[0] + raw_dir[1] * raw_dir[1] + raw_dir[2] * raw_dir[2];
    if !len2.is_finite() || len2 <= 1e-30 {
        return None;
    }
    let inv_len = 1.0 / len2.sqrt();
    let dir = [
        (raw_dir[0] * inv_len) as f32,
        (raw_dir[1] * inv_len) as f32,
        (raw_dir[2] * inv_len) as f32,
    ];
    if !vec3_is_finite(dir) {
        return None;
    }
    Some((origin, dir))
}

/// Projects `world_pos` into local logical viewport coordinates
/// `([x_px, y_px], ndc_depth, visible)` using `view_proj` (`[0, 1]` NDC Z).
///
/// `visible` is `true` iff the point lies inside the view frustum
/// (`cw > 0`, `ndc_x in [-1, 1]`, `ndc_y in [-1, 1]`, `ndc_z in [0, 1]`).
pub fn world_to_screen(
    world_pos: [f32; 3],
    width: f32,
    height: f32,
    view_proj: &Matrix,
) -> ([f32; 2], f32, bool) {
    if !vec3_is_finite(world_pos)
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || !mat_is_finite(view_proj)
    {
        return ([0.0, 0.0], 1.0, false);
    }
    let [cx, cy, cz, cw] =
        mul_mat4_vec4(view_proj, [world_pos[0], world_pos[1], world_pos[2], 1.0]);
    if !cw.is_finite() || cw <= 1e-6 {
        return ([0.0, 0.0], 1.0, false);
    }
    let ndc_x = cx / cw;
    let ndc_y = cy / cw;
    let ndc_z = cz / cw;
    if !ndc_x.is_finite() || !ndc_y.is_finite() || !ndc_z.is_finite() {
        return ([0.0, 0.0], 1.0, false);
    }
    let sx = (ndc_x * 0.5 + 0.5) * width;
    let sy = (0.5 - ndc_y * 0.5) * height;
    let visible = (-1.0..=1.0).contains(&ndc_x)
        && (-1.0..=1.0).contains(&ndc_y)
        && (0.0..=1.0).contains(&ndc_z);
    ([sx, sy], ndc_z, visible)
}

/// Transforms a local axis-aligned bounding box by an affine `world` matrix
/// into its tightest world-space AABB `(world_min, world_max)`.
pub fn transform_aabb(
    local_min: [f32; 3],
    local_max: [f32; 3],
    world: &Matrix,
) -> ([f32; 3], [f32; 3]) {
    if !vec3_is_finite(local_min) || !vec3_is_finite(local_max) || !mat_is_finite(world) {
        return ([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
    }
    let lo = [
        local_min[0].min(local_max[0]),
        local_min[1].min(local_max[1]),
        local_min[2].min(local_max[2]),
    ];
    let hi = [
        local_min[0].max(local_max[0]),
        local_min[1].max(local_max[1]),
        local_min[2].max(local_max[2]),
    ];

    let mut out_min = [world[12], world[13], world[14]];
    let mut out_max = [world[12], world[13], world[14]];

    // Column 0
    let a = world[0] * lo[0];
    let b = world[0] * hi[0];
    out_min[0] += a.min(b);
    out_max[0] += a.max(b);
    let a = world[1] * lo[0];
    let b = world[1] * hi[0];
    out_min[1] += a.min(b);
    out_max[1] += a.max(b);
    let a = world[2] * lo[0];
    let b = world[2] * hi[0];
    out_min[2] += a.min(b);
    out_max[2] += a.max(b);

    // Column 1
    let a = world[4] * lo[1];
    let b = world[4] * hi[1];
    out_min[0] += a.min(b);
    out_max[0] += a.max(b);
    let a = world[5] * lo[1];
    let b = world[5] * hi[1];
    out_min[1] += a.min(b);
    out_max[1] += a.max(b);
    let a = world[6] * lo[1];
    let b = world[6] * hi[1];
    out_min[2] += a.min(b);
    out_max[2] += a.max(b);

    // Column 2
    let a = world[8] * lo[2];
    let b = world[8] * hi[2];
    out_min[0] += a.min(b);
    out_max[0] += a.max(b);
    let a = world[9] * lo[2];
    let b = world[9] * hi[2];
    out_min[1] += a.min(b);
    out_max[1] += a.max(b);
    let a = world[10] * lo[2];
    let b = world[10] * hi[2];
    out_min[2] += a.min(b);
    out_max[2] += a.max(b);

    (out_min, out_max)
}

/// Tests a ray `(origin, dir)` against an axis-aligned box `[min, max]` up to
/// `max_dist`. Returns `Some((distance, outward_normal))` for the closest hit.
/// `dir` is normalized internally.
pub fn ray_aabb(
    origin: [f32; 3],
    dir: [f32; 3],
    min: [f32; 3],
    max: [f32; 3],
    max_dist: f32,
) -> Option<(f32, [f32; 3])> {
    if !vec3_is_finite(origin)
        || !vec3_is_finite(min)
        || !vec3_is_finite(max)
        || !max_dist.is_finite()
        || max_dist < 0.0
    {
        return None;
    }
    if min[0] > max[0] || min[1] > max[1] || min[2] > max[2] {
        return None;
    }
    let d = normalize3(dir)?;

    let mut t_min = f32::NEG_INFINITY;
    let mut t_max = max_dist;
    let mut hit_normal = [0.0, 0.0, 0.0];

    let axes = [
        (
            origin[0],
            d[0],
            min[0],
            max[0],
            [-1.0_f32, 0.0, 0.0],
            [1.0_f32, 0.0, 0.0],
        ),
        (
            origin[1],
            d[1],
            min[1],
            max[1],
            [0.0, -1.0, 0.0],
            [0.0, 1.0, 0.0],
        ),
        (
            origin[2],
            d[2],
            min[2],
            max[2],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0],
        ),
    ];

    for (o, da, lo, hi, neg_n, pos_n) in axes {
        if da.abs() < 1e-12 {
            if o < lo || o > hi {
                return None;
            }
            continue;
        }
        let inv_d = 1.0 / da;
        let t1 = (lo - o) * inv_d;
        let t2 = (hi - o) * inv_d;
        // Choose entry/exit by ray direction sign so zero-thickness slabs (lo == hi,
        // e.g. `Mesh3D.plane`) report the outward normal facing the incoming ray.
        let (t_enter, t_exit, enter_n) = if da >= 0.0 {
            (t1, t2, neg_n)
        } else {
            (t2, t1, pos_n)
        };
        if t_enter > t_min {
            t_min = t_enter;
            hit_normal = enter_n;
        }
        if t_exit < t_max {
            t_max = t_exit;
        }
        if t_min > t_max {
            return None;
        }
    }

    if t_max < 0.0 || t_min > max_dist {
        return None;
    }

    if t_min >= 0.0 {
        Some((t_min, hit_normal))
    } else {
        // Ray origin is inside the AABB: return distance 0 with nearest face outward normal.
        let candidates = [
            ((origin[0] - min[0]).abs(), [-1.0, 0.0, 0.0]),
            ((max[0] - origin[0]).abs(), [1.0, 0.0, 0.0]),
            ((origin[1] - min[1]).abs(), [0.0, -1.0, 0.0]),
            ((max[1] - origin[1]).abs(), [0.0, 1.0, 0.0]),
            ((origin[2] - min[2]).abs(), [0.0, 0.0, -1.0]),
            ((max[2] - origin[2]).abs(), [0.0, 0.0, 1.0]),
        ];
        let mut best_dist = f32::INFINITY;
        let mut best_n = [-d[0], -d[1], -d[2]];
        for (dist, n) in candidates {
            if dist < best_dist {
                best_dist = dist;
                best_n = n;
            }
        }
        Some((0.0, best_n))
    }
}

/// Tests a world-space ray `(origin, dir)` against an oriented bounding box
/// defined by `[local_min, local_max]` in an entity's local space, transformed
/// by `world` (with precomputed inverse `inv_world`).
///
/// Returns `Some((world_distance, world_outward_normal))`.
pub fn ray_obb_local(
    origin: [f32; 3],
    dir: [f32; 3],
    local_min: [f32; 3],
    local_max: [f32; 3],
    world: &Matrix,
    inv_world: &Matrix,
    max_dist: f32,
) -> Option<(f32, [f32; 3])> {
    if !vec3_is_finite(origin)
        || !vec3_is_finite(local_min)
        || !vec3_is_finite(local_max)
        || !mat_is_finite(world)
        || !mat_is_finite(inv_world)
        || !max_dist.is_finite()
        || max_dist < 0.0
    {
        return None;
    }
    let d_world = normalize3(dir)?;
    let o_local = math::transform_point(inv_world, origin);
    let d_local_raw = [
        inv_world[0] * d_world[0] + inv_world[4] * d_world[1] + inv_world[8] * d_world[2],
        inv_world[1] * d_world[0] + inv_world[5] * d_world[1] + inv_world[9] * d_world[2],
        inv_world[2] * d_world[0] + inv_world[6] * d_world[1] + inv_world[10] * d_world[2],
    ];
    if !vec3_is_finite(o_local) || !vec3_is_finite(d_local_raw) {
        return None;
    }
    let local_speed = (d_local_raw[0] * d_local_raw[0]
        + d_local_raw[1] * d_local_raw[1]
        + d_local_raw[2] * d_local_raw[2])
        .sqrt();
    if !local_speed.is_finite() || local_speed <= 1e-12 {
        return None;
    }
    let d_local = [
        d_local_raw[0] / local_speed,
        d_local_raw[1] / local_speed,
        d_local_raw[2] / local_speed,
    ];
    let local_max_dist = max_dist * local_speed;
    if !local_max_dist.is_finite() {
        return None;
    }
    let (t_local, n_local) = ray_aabb(o_local, d_local, local_min, local_max, local_max_dist)?;
    let t_world = t_local / local_speed;
    if !t_world.is_finite() || t_world > max_dist {
        return None;
    }
    // Transform local outward normal by (world^{-1})^T = inv_world^T.
    let n_world_raw = [
        inv_world[0] * n_local[0] + inv_world[1] * n_local[1] + inv_world[2] * n_local[2],
        inv_world[4] * n_local[0] + inv_world[5] * n_local[1] + inv_world[6] * n_local[2],
        inv_world[8] * n_local[0] + inv_world[9] * n_local[1] + inv_world[10] * n_local[2],
    ];
    let n_world = normalize3(n_world_raw).unwrap_or([-d_world[0], -d_world[1], -d_world[2]]);
    Some((t_world, n_world))
}

/// Tests a ray `(origin, dir)` against a sphere `(center, radius)` up to
/// `max_dist`. Returns `Some((distance, outward_normal))`.
pub fn ray_sphere(
    origin: [f32; 3],
    dir: [f32; 3],
    center: [f32; 3],
    radius: f32,
    max_dist: f32,
) -> Option<(f32, [f32; 3])> {
    if !vec3_is_finite(origin)
        || !vec3_is_finite(center)
        || !radius.is_finite()
        || radius < 0.0
        || !max_dist.is_finite()
        || max_dist < 0.0
    {
        return None;
    }
    let d_raw = [f64::from(dir[0]), f64::from(dir[1]), f64::from(dir[2])];
    let d_len2 = d_raw[0] * d_raw[0] + d_raw[1] * d_raw[1] + d_raw[2] * d_raw[2];
    if !d_len2.is_finite() || d_len2 <= 1e-24 {
        return None;
    }
    let d_inv = 1.0 / d_len2.sqrt();
    let d = [d_raw[0] * d_inv, d_raw[1] * d_inv, d_raw[2] * d_inv];
    let oc = [
        f64::from(origin[0]) - f64::from(center[0]),
        f64::from(origin[1]) - f64::from(center[1]),
        f64::from(origin[2]) - f64::from(center[2]),
    ];
    let r = f64::from(radius);
    let r2 = r * r;
    let oc_len2 = oc[0] * oc[0] + oc[1] * oc[1] + oc[2] * oc[2];
    if oc_len2 <= r2 {
        // Ray origin is inside (or on) the sphere.
        let normal = normalize3([oc[0] as f32, oc[1] as f32, oc[2] as f32]).unwrap_or([
            (-d[0]) as f32,
            (-d[1]) as f32,
            (-d[2]) as f32,
        ]);
        return Some((0.0, normal));
    }
    // Closest-approach formulation in f64 avoids catastrophic `b^2 - c` cancellation
    // when testing small spheres far from the ray origin.
    let t_ca = -(oc[0] * d[0] + oc[1] * d[1] + oc[2] * d[2]);
    if !t_ca.is_finite() || t_ca < 0.0 {
        return None;
    }
    let perp = [
        oc[0] + d[0] * t_ca,
        oc[1] + d[1] * t_ca,
        oc[2] + d[2] * t_ca,
    ];
    let perp_len2 = perp[0] * perp[0] + perp[1] * perp[1] + perp[2] * perp[2];
    if !perp_len2.is_finite() || perp_len2 > r2 {
        return None;
    }
    let thc = (r2 - perp_len2).max(0.0).sqrt();
    let t0 = (t_ca - thc).max(0.0);
    if !t0.is_finite() || t0 > f64::from(max_dist) {
        return None;
    }
    let hit = [
        f64::from(origin[0]) + d[0] * t0,
        f64::from(origin[1]) + d[1] * t0,
        f64::from(origin[2]) + d[2] * t0,
    ];
    let nh = [
        hit[0] - f64::from(center[0]),
        hit[1] - f64::from(center[1]),
        hit[2] - f64::from(center[2]),
    ];
    let nh_len2 = nh[0] * nh[0] + nh[1] * nh[1] + nh[2] * nh[2];
    let normal = if nh_len2.is_finite() && nh_len2 > 1e-30 {
        let inv = 1.0 / nh_len2.sqrt();
        [
            (nh[0] * inv) as f32,
            (nh[1] * inv) as f32,
            (nh[2] * inv) as f32,
        ]
    } else {
        [(-d[0]) as f32, (-d[1]) as f32, (-d[2]) as f32]
    };
    Some((t0 as f32, normal))
}

/// Two-sided Möller–Trumbore ray-triangle intersection up to `max_dist`.
/// Returns `Some((distance, normal_facing_ray))`.
pub fn ray_triangle_mt(
    origin: [f32; 3],
    dir: [f32; 3],
    v0: [f32; 3],
    v1: [f32; 3],
    v2: [f32; 3],
    max_dist: f32,
) -> Option<(f32, [f32; 3])> {
    if !vec3_is_finite(origin)
        || !vec3_is_finite(v0)
        || !vec3_is_finite(v1)
        || !vec3_is_finite(v2)
        || !max_dist.is_finite()
        || max_dist < 0.0
    {
        return None;
    }
    let d_raw = [f64::from(dir[0]), f64::from(dir[1]), f64::from(dir[2])];
    let d_len2 = d_raw[0] * d_raw[0] + d_raw[1] * d_raw[1] + d_raw[2] * d_raw[2];
    if !d_len2.is_finite() || d_len2 <= 1e-24 {
        return None;
    }
    let d_inv = 1.0 / d_len2.sqrt();
    let d = [d_raw[0] * d_inv, d_raw[1] * d_inv, d_raw[2] * d_inv];
    let e1 = [
        f64::from(v1[0]) - f64::from(v0[0]),
        f64::from(v1[1]) - f64::from(v0[1]),
        f64::from(v1[2]) - f64::from(v0[2]),
    ];
    let e2 = [
        f64::from(v2[0]) - f64::from(v0[0]),
        f64::from(v2[1]) - f64::from(v0[1]),
        f64::from(v2[2]) - f64::from(v0[2]),
    ];
    let cross64 = |a: [f64; 3], b: [f64; 3]| -> [f64; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    };
    let dot64 = |a: [f64; 3], b: [f64; 3]| -> f64 { a[0] * b[0] + a[1] * b[1] + a[2] * b[2] };
    let tri_n = cross64(e1, e2);
    let area2 = dot64(tri_n, tri_n).sqrt();
    let max_edge = e1[0]
        .abs()
        .max(e1[1].abs())
        .max(e1[2].abs())
        .max(e2[0].abs())
        .max(e2[1].abs())
        .max(e2[2].abs());
    // Reject degenerate triangles and rays parallel to the triangle plane using a
    // scale-relative tolerance (`|det| = |area2 * cos(theta)|`).
    if !area2.is_finite()
        || !max_edge.is_finite()
        || max_edge <= 0.0
        || area2 <= max_edge * max_edge * 1e-12
    {
        return None;
    }
    let pvec = cross64(d, e2);
    let det = dot64(e1, pvec);
    if !det.is_finite() || det.abs() <= area2 * 1e-7 {
        return None;
    }
    let inv_det = 1.0 / det;
    let tvec = [
        f64::from(origin[0]) - f64::from(v0[0]),
        f64::from(origin[1]) - f64::from(v0[1]),
        f64::from(origin[2]) - f64::from(v0[2]),
    ];
    let u = dot64(tvec, pvec) * inv_det;
    const BARY_EPS: f64 = 1e-6;
    if !u.is_finite() || u < -BARY_EPS || u > 1.0 + BARY_EPS {
        return None;
    }
    let qvec = cross64(tvec, e1);
    let v = dot64(d, qvec) * inv_det;
    if !v.is_finite() || v < -BARY_EPS || u + v > 1.0 + BARY_EPS {
        return None;
    }
    let t = dot64(e2, qvec) * inv_det;
    if !t.is_finite() || t < 0.0 || t > f64::from(max_dist) {
        return None;
    }
    let inv_area = 1.0 / area2;
    let mut normal = [
        (tri_n[0] * inv_area) as f32,
        (tri_n[1] * inv_area) as f32,
        (tri_n[2] * inv_area) as f32,
    ];
    if !vec3_is_finite(normal) {
        normal = [(-d[0]) as f32, (-d[1]) as f32, (-d[2]) as f32];
    }
    if dot64(
        [
            f64::from(normal[0]),
            f64::from(normal[1]),
            f64::from(normal[2]),
        ],
        d,
    ) > 0.0
    {
        normal = [-normal[0], -normal[1], -normal[2]];
    }
    Some((t as f32, normal))
}

/// Returns `true` iff the solid sphere `(center, radius)` intersects the solid
/// AABB `[min, max]`.
pub fn sphere_aabb_overlap(center: [f32; 3], radius: f32, min: [f32; 3], max: [f32; 3]) -> bool {
    if !vec3_is_finite(center)
        || !vec3_is_finite(min)
        || !vec3_is_finite(max)
        || !radius.is_finite()
        || radius < 0.0
    {
        return false;
    }
    if min[0] > max[0] || min[1] > max[1] || min[2] > max[2] {
        return false;
    }
    let dx = center[0] - center[0].clamp(min[0], max[0]);
    let dy = center[1] - center[1].clamp(min[1], max[1]);
    let dz = center[2] - center[2].clamp(min[2], max[2]);
    let dist_sq = dx * dx + dy * dy + dz * dz;
    dist_sq.is_finite() && dist_sq <= radius * radius
}

/// Returns `true` iff the two solid AABBs `[min_a, max_a]` and `[min_b, max_b]`
/// overlap (including touching faces/edges).
pub fn aabb_overlap(min_a: [f32; 3], max_a: [f32; 3], min_b: [f32; 3], max_b: [f32; 3]) -> bool {
    if !vec3_is_finite(min_a)
        || !vec3_is_finite(max_a)
        || !vec3_is_finite(min_b)
        || !vec3_is_finite(max_b)
    {
        return false;
    }
    if min_a[0] > max_a[0]
        || min_a[1] > max_a[1]
        || min_a[2] > max_a[2]
        || min_b[0] > max_b[0]
        || min_b[1] > max_b[1]
        || min_b[2] > max_b[2]
    {
        return false;
    }
    min_a[0] <= max_b[0]
        && max_a[0] >= min_b[0]
        && min_a[1] <= max_b[1]
        && max_a[1] >= min_b[1]
        && min_a[2] <= max_b[2]
        && max_a[2] >= min_b[2]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bake::orbit_camera_matrices;
    use crate::quat;
    use std::f32::consts::FRAC_PI_4;

    fn assert_close(a: f32, b: f32, eps: f32) {
        assert!((a - b).abs() <= eps, "expected {b}, got {a}");
    }

    fn assert_vec3_close(a: [f32; 3], b: [f32; 3], eps: f32) {
        for i in 0..3 {
            assert!(
                (a[i] - b[i]).abs() <= eps,
                "vec3 mismatch at axis {i}: {a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn perspective_and_look_at_match_bake_orbit_camera_convention() {
        let (bake_view, bake_vp, eye) = orbit_camera_matrices(30.0, 20.0, 4.0, 45.0, 16.0 / 9.0);
        let view = look_at_matrix(eye, [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let proj = perspective_matrix(
            45.0_f32.to_radians(),
            16.0 / 9.0,
            (4.0_f32 * 0.02).max(0.05),
            (4.0_f32 * 10.0).max(20.0),
        );
        let vp = math::multiply(&proj, &view);
        for i in 0..16 {
            assert_close(view[i], bake_view[i], 1e-5);
            assert_close(vp[i], bake_vp[i], 1e-5);
        }

        // Verify [0, 1] NDC Z clip planes for both perspective and ortho.
        let p_near = mul_mat4_vec4(&proj, [0.0, 0.0, -0.08, 1.0]);
        assert_close(p_near[2] / p_near[3], 0.0, 1e-5);
        let p_far = mul_mat4_vec4(&proj, [0.0, 0.0, -40.0, 1.0]);
        assert_close(p_far[2] / p_far[3], 1.0, 1e-5);

        let ortho = ortho_matrix(4.0, 3.0, 0.5, 50.0);
        let o_near = mul_mat4_vec4(&ortho, [4.0, -3.0, -0.5, 1.0]);
        assert_close(o_near[0], 1.0, 1e-5);
        assert_close(o_near[1], -1.0, 1e-5);
        assert_close(o_near[2], 0.0, 1e-5);
        let o_far = mul_mat4_vec4(&ortho, [0.0, 0.0, -50.0, 1.0]);
        assert_close(o_far[2], 1.0, 1e-5);
    }

    #[test]
    fn invert_mat4_inverts_trs_perspective_and_ortho_and_rejects_singular() {
        let trs = math::trs(
            [3.0, -2.5, 7.25],
            quat::from_euler_yxz(0.4, -0.9, 0.3),
            [2.0, 0.5, 1.5],
        );
        let proj = perspective_matrix(50.0_f32.to_radians(), 1.5, 0.1, 200.0);
        let view = look_at_matrix([2.0, 3.0, 5.0], [0.0, 0.5, 0.0], [0.0, 1.0, 0.0]);
        let vp = math::multiply(&proj, &view);
        let ortho = ortho_matrix(5.0, 5.0, -10.0, 10.0);

        for m in [trs, proj, view, vp, ortho] {
            let inv = invert_mat4(&m).expect("invertible");
            let prod = math::multiply(&m, &inv);
            for i in 0..16 {
                assert_close(prod[i], math::IDENTITY[i], 1e-4);
            }
        }

        assert!(invert_mat4(&[0.0; 16]).is_none());
        let mut bad = math::IDENTITY;
        bad[0] = f32::NAN;
        assert!(invert_mat4(&bad).is_none());
    }

    #[test]
    fn world_to_screen_and_screen_to_ray_round_trip_perspective_and_ortho() {
        let w = 800.0;
        let h = 600.0;
        let view = look_at_matrix([1.0, 2.0, 6.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);

        for proj in [
            perspective_matrix(45.0_f32.to_radians(), w / h, 0.1, 100.0),
            ortho_matrix(4.0, 3.0, 0.1, 100.0),
        ] {
            let vp = math::multiply(&proj, &view);
            let inv_vp = invert_mat4(&vp).expect("inv vp");

            let target_pt = [0.7, -0.4, -0.8];
            let ([sx, sy], depth, visible) = world_to_screen(target_pt, w, h, &vp);
            assert!(visible);
            assert!((0.0..=1.0).contains(&depth));
            assert!((0.0..=w).contains(&sx));
            assert!((0.0..=h).contains(&sy));

            let (origin, dir) = screen_to_ray(sx, sy, w, h, &inv_vp).expect("ray");
            // Compute perpendicular distance from target_pt to ray (origin + t * dir).
            let to_pt = [
                target_pt[0] - origin[0],
                target_pt[1] - origin[1],
                target_pt[2] - origin[2],
            ];
            let t = dot3(to_pt, dir);
            assert!(t > 0.0);
            let closest = [
                origin[0] + dir[0] * t,
                origin[1] + dir[1] * t,
                origin[2] + dir[2] * t,
            ];
            assert_vec3_close(closest, target_pt, 1e-3);
        }

        // Behind camera -> not visible.
        let persp_vp = math::multiply(
            &perspective_matrix(45.0_f32.to_radians(), w / h, 0.1, 100.0),
            &view,
        );
        let (_, _, vis_behind) = world_to_screen([2.0, 4.0, 12.0], w, h, &persp_vp);
        assert!(!vis_behind);

        // Hostile viewport / NaN inputs never panic.
        assert!(screen_to_ray(f32::NAN, 0.0, w, h, &math::IDENTITY).is_none());
        assert!(screen_to_ray(0.0, 0.0, 0.0, h, &math::IDENTITY).is_none());
        assert!(!world_to_screen([f32::NAN, 0.0, 0.0], w, h, &persp_vp).2);
    }

    #[test]
    fn transform_aabb_matches_transformed_corners() {
        let local_min = [-1.0, -0.5, -2.0];
        let local_max = [1.0, 1.5, 0.5];
        let world = math::trs(
            [4.0, -1.0, 2.0],
            quat::from_euler_yxz(0.5, 0.8, -0.3),
            [-2.0, 1.5, 0.75],
        );
        let (wmin, wmax) = transform_aabb(local_min, local_max, &world);
        let local_bounds = crate::model::Bounds {
            min: local_min,
            max: local_max,
        };
        let mut expected = crate::model::Bounds::EMPTY;
        for corner in local_bounds.corners() {
            expected.include(math::transform_point(&world, corner));
        }
        assert_vec3_close(wmin, expected.min, 1e-5);
        assert_vec3_close(wmax, expected.max, 1e-5);
    }

    #[test]
    fn ray_aabb_and_ray_obb_local_compute_exact_hits_and_normals() {
        // Direct hit on +Z face of unit box [-1, 1]^3.
        let (dist, normal) = ray_aabb(
            [0.0, 0.0, 5.0],
            [0.0, 0.0, -2.0], // non-unit dir normalized internally
            [-1.0, -1.0, -1.0],
            [1.0, 1.0, 1.0],
            100.0,
        )
        .expect("hit");
        assert_close(dist, 4.0, 1e-5);
        assert_vec3_close(normal, [0.0, 0.0, 1.0], 1e-5);

        // Max dist cutoff.
        assert!(
            ray_aabb(
                [0.0, 0.0, 5.0],
                [0.0, 0.0, -1.0],
                [-1.0, -1.0, -1.0],
                [1.0, 1.0, 1.0],
                3.5
            )
            .is_none()
        );

        // Inside AABB returns t = 0 with outward normal of nearest face.
        let (d_in, n_in) = ray_aabb(
            [0.8, 0.0, 0.0],
            [0.0, 0.0, -1.0],
            [-1.0, -1.0, -1.0],
            [1.0, 1.0, 1.0],
            10.0,
        )
        .expect("inside hit");
        assert_close(d_in, 0.0, 1e-5);
        assert_vec3_close(n_in, [1.0, 0.0, 0.0], 1e-5);

        // Rotated 45-degree OBB around Y at (2, 0, 0), scaled (2, 1, 0.5):
        // Verify rotated corner hit and exact normal perpendicular to rotated face.
        let rot = quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_4);
        let world = math::trs([2.0, 0.0, 0.0], rot, [2.0, 1.0, 0.5]);
        let inv_world = invert_mat4(&world).expect("inv");
        let (obb_dist, obb_normal) = ray_obb_local(
            [2.0, 0.0, 5.0],
            [0.0, 0.0, -1.0],
            [-1.0, -1.0, -1.0],
            [1.0, 1.0, 1.0],
            &world,
            &inv_world,
            50.0,
        )
        .expect("obb hit");
        // Verify hit point actually sits on the local box boundary!
        let hit_world = [2.0, 0.0, 5.0 - obb_dist];
        let hit_local = math::transform_point(&inv_world, hit_world);
        let max_coord = hit_local[0]
            .abs()
            .max(hit_local[1].abs())
            .max(hit_local[2].abs());
        assert_close(max_coord, 1.0, 1e-4);
        // Normal must face the ray (dot < 0) and have unit length.
        let nlen = dot3(obb_normal, obb_normal).sqrt();
        assert_close(nlen, 1.0, 1e-4);
        assert!(
            obb_normal[2] > 0.0,
            "expected +Z facing normal, got {obb_normal:?}"
        );

        // Ray passing through the world AABB corner (+1.5, *, +1.5) misses the rotated OBB!
        let (wmin, wmax) = transform_aabb([-1.0; 3], [1.0; 3], &world);
        let corner_origin = [2.0 + 1.5, 5.0, 1.5];
        let corner_dir = [0.0, -1.0, 0.0];
        assert!(ray_aabb(corner_origin, corner_dir, wmin, wmax, 50.0).is_some());
        assert!(
            ray_obb_local(
                corner_origin,
                corner_dir,
                [-1.0, -1.0, -1.0],
                [1.0, 1.0, 1.0],
                &world,
                &inv_world,
                50.0,
            )
            .is_none()
        );
    }

    #[test]
    fn ray_sphere_ray_triangle_and_overlaps_work_and_handle_nan() {
        let (sd, sn) = ray_sphere(
            [0.0, 0.0, 5.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 0.0],
            1.5,
            10.0,
        )
        .expect("sphere hit");
        assert_close(sd, 3.5, 1e-5);
        assert_vec3_close(sn, [0.0, 0.0, 1.0], 1e-5);
        assert!(
            ray_sphere(
                [0.0, 3.0, 5.0],
                [0.0, 0.0, -1.0],
                [0.0, 0.0, 0.0],
                1.5,
                10.0
            )
            .is_none()
        );
        assert!(
            ray_sphere(
                [0.0, 0.0, 5.0],
                [0.0, 0.0, -1.0],
                [0.0, 0.0, 0.0],
                -1.0,
                10.0
            )
            .is_none()
        );

        // Triangle front hit and back hit both succeed and orient normal toward ray.
        let v0 = [0.0, 0.0, 0.0];
        let v1 = [2.0, 0.0, 0.0];
        let v2 = [0.0, 2.0, 0.0];
        let (td, tn) =
            ray_triangle_mt([0.5, 0.5, 3.0], [0.0, 0.0, -1.0], v0, v1, v2, 10.0).expect("front");
        assert_close(td, 3.0, 1e-5);
        assert_vec3_close(tn, [0.0, 0.0, 1.0], 1e-5);
        let (bd, bn) =
            ray_triangle_mt([0.5, 0.5, -3.0], [0.0, 0.0, 1.0], v0, v1, v2, 10.0).expect("back");
        assert_close(bd, 3.0, 1e-5);
        assert_vec3_close(bn, [0.0, 0.0, -1.0], 1e-5);
        assert!(ray_triangle_mt([1.5, 1.5, 3.0], [0.0, 0.0, -1.0], v0, v1, v2, 10.0).is_none());
        assert!(
            ray_triangle_mt([f32::NAN, 0.0, 0.0], [0.0, 0.0, -1.0], v0, v1, v2, 10.0).is_none()
        );

        // Sphere-AABB and AABB-AABB overlaps.
        assert!(sphere_aabb_overlap(
            [2.0, 0.0, 0.0],
            1.0,
            [-1.0, -1.0, -1.0],
            [1.0, 1.0, 1.0]
        ));
        assert!(!sphere_aabb_overlap(
            [2.1, 0.0, 0.0],
            1.0,
            [-1.0, -1.0, -1.0],
            [1.0, 1.0, 1.0]
        ));
        assert!(!sphere_aabb_overlap(
            [0.0, 0.0, 0.0],
            f32::NAN,
            [-1.0; 3],
            [1.0; 3]
        ));

        assert!(aabb_overlap([0.0; 3], [2.0; 3], [2.0; 3], [3.0; 3]));
        assert!(!aabb_overlap([0.0; 3], [1.9; 3], [2.0; 3], [3.0; 3]));
        assert!(!aabb_overlap([f32::NAN; 3], [1.0; 3], [0.0; 3], [1.0; 3]));
    }

    #[test]
    fn round12_regressions_tiny_triangles_distant_spheres_and_infinite_far_unprojection() {
        // 1. Scale-relative parallelism tolerance accepts valid tiny triangles.
        let s = 5e-5_f32;
        let hit = ray_triangle_mt(
            [s * 0.25, s * 0.25, 1.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 0.0],
            [s, 0.0, 0.0],
            [0.0, s, 0.0],
            10.0,
        );
        let (t, n) = hit.expect("perpendicular ray must hit 5e-5 scale triangle");
        assert_close(t, 1.0, 1e-4);
        assert_vec3_close(n, [0.0, 0.0, 1.0], 1e-4);

        // 2. Distant small sphere raycast avoids f32 b*b - c cancellation false hits.
        assert!(
            ray_sphere(
                [0.1, 0.0, 1000.0],
                [0.0, 0.0, -1.0],
                [0.0, 0.0, 0.0],
                0.01,
                2000.0,
            )
            .is_none(),
            "offset ray 0.1 away must miss radius-0.01 sphere at distance 1000"
        );
        let (hit_t, _) = ray_sphere(
            [0.005, 0.0, 1000.0],
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 0.0],
            0.01,
            2000.0,
        )
        .expect("on-target ray must still hit small distant sphere");
        assert!((hit_t - 1000.0).abs() < 0.02);

        // 3. Extreme far/near perspective ratio where f32 far-plane W rounds to zero.
        let view = look_at_matrix([0.0, 0.0, 5.0], [0.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let proj = perspective_matrix(60.0_f32.to_radians(), 1.0, 0.0001, 10000.0);
        let vp = crate::math::multiply(&proj, &view);
        let inv_vp = invert_mat4(&vp).expect("invert perspective");
        let (orig_c, dir_c) = screen_to_ray(100.0, 100.0, 200.0, 200.0, &inv_vp)
            .expect("center screen_to_ray must succeed with near=1e-4, far=1e4");
        assert_vec3_close(orig_c, [0.0, 0.0, 5.0 - 0.0001], 1e-3);
        assert_vec3_close(dir_c, [0.0, 0.0, -1.0], 1e-4);
        let (_, dir_r) = screen_to_ray(180.0, 100.0, 200.0, 200.0, &inv_vp)
            .expect("off-center screen_to_ray must succeed with near=1e-4, far=1e4");
        assert!(
            dir_r[0] > 0.2,
            "right pixel ray must tilt +X, got {dir_r:?}"
        );

        // 4. Zero-thickness flat AABB (e.g. `Mesh3D.plane`) reports normal facing the ray.
        let (t_down, n_down) = ray_aabb(
            [0.0, 5.0, 0.0],
            [0.0, -1.0, 0.0],
            [-1.0, 0.0, -1.0],
            [1.0, 0.0, 1.0],
            20.0,
        )
        .expect("downward ray must hit flat XZ plane");
        assert_close(t_down, 5.0, 1e-4);
        assert_vec3_close(n_down, [0.0, 1.0, 0.0], 1e-4);

        let (t_up, n_up) = ray_aabb(
            [0.0, -5.0, 0.0],
            [0.0, 1.0, 0.0],
            [-1.0, 0.0, -1.0],
            [1.0, 0.0, 1.0],
            20.0,
        )
        .expect("upward ray must hit flat XZ plane");
        assert_close(t_up, 5.0, 1e-4);
        assert_vec3_close(n_up, [0.0, -1.0, 0.0], 1e-4);
    }
}
