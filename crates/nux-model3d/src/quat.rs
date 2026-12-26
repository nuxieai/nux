//! Pure-Rust unit quaternion math (`[x, y, z, w]`) for right-handed Y-up 3D
//! scenes. All functions are panic-free and sanitize degenerate or non-finite
//! inputs cleanly rather than propagating `NaN` or `Inf`.

use crate::math::{self, Matrix};

/// Quaternion stored as `[x, y, z, w]`.
pub type Quat = [f32; 4];

/// Identity rotation (`0` radians around any axis).
pub const IDENTITY: Quat = [0.0, 0.0, 0.0, 1.0];

#[inline]
fn vec3_is_finite([x, y, z]: [f32; 3]) -> bool {
    x.is_finite() && y.is_finite() && z.is_finite()
}

#[inline]
fn quat_is_finite([x, y, z, w]: Quat) -> bool {
    x.is_finite() && y.is_finite() && z.is_finite() && w.is_finite()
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

/// Normalizes `q` into a unit quaternion, returning `None` if `q` is
/// zero-length or contains non-finite components.
pub fn try_normalize(q: Quat) -> Option<Quat> {
    if !quat_is_finite(q) {
        return None;
    }
    let [x, y, z, w] = q;
    let len = (x * x + y * y + z * z + w * w).sqrt();
    (len.is_finite() && len > f32::EPSILON).then_some([x / len, y / len, z / len, w / len])
}

/// Normalizes `q` into a unit quaternion, falling back to [`IDENTITY`] if `q`
/// is zero-length or contains non-finite components.
pub fn normalize(q: Quat) -> Quat {
    try_normalize(q).unwrap_or(IDENTITY)
}

/// Builds a unit quaternion from intrinsic YXZ Euler angles in radians:
/// `R = R_y(yaw) * R_x(pitch) * R_z(roll)`.
///
/// Returns [`IDENTITY`] if any angle is non-finite.
pub fn from_euler_yxz(pitch: f32, yaw: f32, roll: f32) -> Quat {
    if !pitch.is_finite() || !yaw.is_finite() || !roll.is_finite() {
        return IDENTITY;
    }
    let (sx, cx) = (0.5 * pitch).sin_cos();
    let (sy, cy) = (0.5 * yaw).sin_cos();
    let (sz, cz) = (0.5 * roll).sin_cos();
    normalize([
        cy * sx * cz + sy * cx * sz,
        sy * cx * cz - cy * sx * sz,
        cy * cx * sz - sy * sx * cz,
        cy * cx * cz + sy * sx * sz,
    ])
}

/// Builds a unit quaternion representing a right-handed rotation of `radians`
/// around `axis`. Returns [`IDENTITY`] if `axis` is zero/non-finite or
/// `radians` is non-finite.
pub fn from_axis_angle(axis: [f32; 3], radians: f32) -> Quat {
    if !radians.is_finite() {
        return IDENTITY;
    }
    let Some([ax, ay, az]) = normalize3(axis) else {
        return IDENTITY;
    };
    let (s, c) = (0.5 * radians).sin_cos();
    normalize([ax * s, ay * s, az * s, c])
}

#[inline]
fn dot3([ax, ay, az]: [f32; 3], [bx, by, bz]: [f32; 3]) -> f32 {
    ax * bx + ay * by + az * bz
}

/// Converts three orthonormal right-handed rotation matrix columns (`+X`, `+Y`, `+Z`)
/// into a unit quaternion using Shepperd's method.
fn from_basis_columns(
    [m00, m10, m20]: [f32; 3],
    [m01, m11, m21]: [f32; 3],
    [m02, m12, m22]: [f32; 3],
) -> Quat {
    let trace = m00 + m11 + m22;
    let raw = if trace > 0.0 {
        let scale = (trace + 1.0).sqrt() * 2.0;
        [
            (m21 - m12) / scale,
            (m02 - m20) / scale,
            (m10 - m01) / scale,
            0.25 * scale,
        ]
    } else if m00 > m11 && m00 > m22 {
        let scale = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [
            0.25 * scale,
            (m01 + m10) / scale,
            (m02 + m20) / scale,
            (m21 - m12) / scale,
        ]
    } else if m11 > m22 {
        let scale = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [
            (m01 + m10) / scale,
            0.25 * scale,
            (m12 + m21) / scale,
            (m02 - m20) / scale,
        ]
    } else {
        let scale = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [
            (m02 + m20) / scale,
            (m12 + m21) / scale,
            0.25 * scale,
            (m10 - m01) / scale,
        ]
    };
    normalize(raw)
}

/// Builds a unit quaternion whose local `-Z` axis points along `forward` and
/// whose local `+Y` axis aligns as closely as possible with `up` (matching
/// right-handed camera/object look-at orientation).
///
/// Falls back to an orthogonal up axis when `forward` and `up` are collinear,
/// and returns [`IDENTITY`] when `forward` is zero or non-finite.
pub fn look_rotation(forward: [f32; 3], up: [f32; 3]) -> Quat {
    let Some(f) = normalize3(forward) else {
        return IDENTITY;
    };
    let up_hint = normalize3(up).unwrap_or([0.0, 1.0, 0.0]);
    let s = normalize3(cross3(f, up_hint)).unwrap_or_else(|| {
        let fallback = if f[1].abs() < 0.9 {
            [0.0, 1.0, 0.0]
        } else {
            [0.0, 0.0, 1.0]
        };
        normalize3(cross3(f, fallback)).unwrap_or([1.0, 0.0, 0.0])
    });
    let u = cross3(s, f);
    // Rotation matrix columns: col0 = s (+X), col1 = u (+Y), col2 = -f (+Z).
    from_basis_columns(s, u, [-f[0], -f[1], -f[2]])
}

#[inline]
fn normalize3_scale_invariant([x, y, z]: [f32; 3]) -> Option<[f32; 3]> {
    if !vec3_is_finite([x, y, z]) {
        return None;
    }
    let max_abs = x.abs().max(y.abs()).max(z.abs());
    if !(max_abs.is_finite() && max_abs > 0.0) {
        return None;
    }
    let (sx, sy, sz) = (x / max_abs, y / max_abs, z / max_abs);
    let len = (sx * sx + sy * sy + sz * sz).sqrt();
    (len.is_finite() && len > 0.0).then_some([sx / len, sy / len, sz / len])
}

/// Extracts a unit rotation quaternion from the upper-left 3x3 of a column-major
/// 4x4 affine matrix, removing scale and any shear via scale-invariant column
/// normalization and Gram-Schmidt orthonormalization.
///
/// Reflected matrices (negative orientation) negate the X basis column before
/// orthonormalization so the result is always a proper right-handed rotation
/// (`det = +1`). Returns `None` if the upper-left 3x3 is singular (zero-scale
/// or linearly dependent columns) or contains non-finite values.
pub fn try_from_matrix(m: &Matrix) -> Option<Quat> {
    let c0 = [m[0], m[1], m[2]];
    let c1 = [m[4], m[5], m[6]];
    let c2 = [m[8], m[9], m[10]];
    // Normalize each column independently of scale first so tiny/huge uniform
    // scales (e.g. 1e-7 or 1e+20) never underflow or trip fixed length cutoffs.
    let u0 = normalize3_scale_invariant(c0)?;
    let u1 = normalize3_scale_invariant(c1)?;
    let u2 = normalize3_scale_invariant(c2)?;
    let det_unit = dot3(u0, cross3(u1, u2));
    if !det_unit.is_finite() || det_unit.abs() <= 1e-6 {
        return None;
    }
    let x = if det_unit < 0.0 {
        [-u0[0], -u0[1], -u0[2]]
    } else {
        u0
    };
    let proj = dot3(u1, x);
    let y_orth = [u1[0] - proj * x[0], u1[1] - proj * x[1], u1[2] - proj * x[2]];
    let y = normalize3(y_orth)?;
    let z = cross3(x, y);
    Some(from_basis_columns(x, y, z))
}

/// Extracts a unit rotation quaternion from the upper-left 3x3 of a column-major
/// 4x4 affine matrix, falling back to [`IDENTITY`] if the matrix is singular or
/// contains non-finite values.
pub fn from_matrix(m: &Matrix) -> Quat {
    try_from_matrix(m).unwrap_or(IDENTITY)
}

/// Spherical linear interpolation along the shortest arc from `a` to `b` for
/// `t` clamped to `[0.0, 1.0]`. Returns `normalize(a)` when `t` is non-finite.
pub fn slerp(a: Quat, b: Quat, t: f32) -> Quat {
    let qa = normalize(a);
    let mut qb = normalize(b);
    if !t.is_finite() {
        return qa;
    }
    let t = t.clamp(0.0, 1.0);
    let mut dot = qa[0] * qb[0] + qa[1] * qb[1] + qa[2] * qb[2] + qa[3] * qb[3];
    if dot < 0.0 {
        qb = [-qb[0], -qb[1], -qb[2], -qb[3]];
        dot = -dot;
    }
    let blended = if dot > 0.9995 {
        [
            qa[0] + (qb[0] - qa[0]) * t,
            qa[1] + (qb[1] - qa[1]) * t,
            qa[2] + (qb[2] - qa[2]) * t,
            qa[3] + (qb[3] - qa[3]) * t,
        ]
    } else {
        let theta = dot.min(1.0).acos();
        let sin_theta = theta.sin();
        if sin_theta.abs() <= 1e-6 {
            qa
        } else {
            let wa = ((1.0 - t) * theta).sin() / sin_theta;
            let wb = (t * theta).sin() / sin_theta;
            [
                qa[0] * wa + qb[0] * wb,
                qa[1] * wa + qb[1] * wb,
                qa[2] * wa + qb[2] * wb,
                qa[3] * wa + qb[3] * wb,
            ]
        }
    };
    normalize(blended)
}

/// Hamilton product `a * b` (applies `b`, then `a`), normalized to avoid drift.
/// Returns [`IDENTITY`] if either quaternion contains non-finite values.
pub fn mul(a: Quat, b: Quat) -> Quat {
    if !quat_is_finite(a) || !quat_is_finite(b) {
        return IDENTITY;
    }
    normalize(math::multiply_quaternions(a, b))
}

/// Inverse (conjugate) of a unit quaternion. Degenerate or non-finite inputs
/// return [`IDENTITY`].
pub fn inverse(q: Quat) -> Quat {
    let Some([x, y, z, w]) = try_normalize(q) else {
        return IDENTITY;
    };
    [-x, -y, -z, w]
}

/// Rotates a 3D vector `v` by unit quaternion `q`.
/// Returns `[0.0, 0.0, 0.0]` if `v` contains non-finite components; treats
/// degenerate/non-finite `q` as [`IDENTITY`].
pub fn rotate_vec(q: Quat, v: [f32; 3]) -> [f32; 3] {
    if !vec3_is_finite(v) {
        return [0.0, 0.0, 0.0];
    }
    let [qx, qy, qz, qw] = normalize(q);
    let q_xyz = [qx, qy, qz];
    let c1 = cross3(q_xyz, v);
    let t = [2.0 * c1[0], 2.0 * c1[1], 2.0 * c1[2]];
    let c2 = cross3(q_xyz, t);
    [
        v[0] + qw * t[0] + c2[0],
        v[1] + qw * t[1] + c2[1],
        v[2] + qw * t[2] + c2[2],
    ]
}

/// Converts `q` into a column-major 4x4 rotation matrix.
pub fn to_matrix(q: Quat) -> Matrix {
    math::rotation(q)
}

/// Extracts intrinsic YXZ Euler angles `[pitch, yaw, roll]` in radians such
/// that `from_euler_yxz(pitch, yaw, roll)` reproduces the same rotation as `q`.
pub fn to_euler_yxz(q: Quat) -> [f32; 3] {
    let m = to_matrix(q);
    // Column-major indices: R_{row,col} = m[col * 4 + row].
    // R12 = -sin(pitch) = m[9]
    let sin_pitch = (-m[9]).clamp(-1.0, 1.0);
    let pitch = sin_pitch.asin();
    if sin_pitch.abs() < 0.999_999 {
        // R02 = sin(yaw)*cos(pitch) = m[8], R22 = cos(yaw)*cos(pitch) = m[10]
        // R10 = cos(pitch)*sin(roll) = m[1], R11 = cos(pitch)*cos(roll) = m[5]
        let yaw = m[8].atan2(m[10]);
        let roll = m[1].atan2(m[5]);
        [pitch, yaw, roll]
    } else {
        // Gimbal lock: fold roll into yaw. R00 = cos(yaw_eff), R20 = -sin(yaw_eff).
        let yaw = (-m[2]).atan2(m[0]);
        [pitch, yaw, 0.0]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, PI};

    fn assert_vec3_close(a: [f32; 3], b: [f32; 3], eps: f32) {
        for i in 0..3 {
            assert!(
                (a[i] - b[i]).abs() <= eps,
                "vec3 mismatch at axis {i}: {a:?} vs {b:?}"
            );
        }
    }

    fn assert_mat_close(a: Matrix, b: Matrix, eps: f32) {
        for i in 0..16 {
            assert!(
                (a[i] - b[i]).abs() <= eps,
                "matrix mismatch at {i}: {a:?} vs {b:?}"
            );
        }
    }

    #[test]
    fn identity_and_normalize_handle_degenerate_and_nan() {
        assert_eq!(normalize(IDENTITY), IDENTITY);
        assert_eq!(normalize([0.0, 0.0, 0.0, 0.0]), IDENTITY);
        assert_eq!(normalize([f32::NAN, 0.0, 0.0, 1.0]), IDENTITY);
        assert_eq!(normalize([f32::INFINITY, 1.0, 0.0, 0.0]), IDENTITY);
        let q = normalize([0.0, 3.0, 0.0, 4.0]);
        assert!((q[1] - 0.6).abs() < 1e-6 && (q[3] - 0.8).abs() < 1e-6);
    }

    #[test]
    fn euler_yxz_round_trips_regular_and_gimbal_lock() {
        let cases = [
            (0.0, 0.0, 0.0),
            (0.4, -0.7, 0.25),
            (-0.85, 1.9, -1.1),
            (FRAC_PI_4, -FRAC_PI_2, 0.5),
            (FRAC_PI_2, 0.75, 0.35),  // +90 deg pitch gimbal lock
            (-FRAC_PI_2, -1.2, 0.45), // -90 deg pitch gimbal lock
        ];
        for (pitch, yaw, roll) in cases {
            let q = from_euler_yxz(pitch, yaw, roll);
            let [p2, y2, r2] = to_euler_yxz(q);
            let q2 = from_euler_yxz(p2, y2, r2);
            assert_mat_close(to_matrix(q), to_matrix(q2), 1e-4);
        }
        // Verify exact YXZ order: R_y(yaw) * R_x(pitch) * R_z(roll).
        let (p, y, r) = (0.3, 0.7, -0.4);
        let q_combined = from_euler_yxz(p, y, r);
        let q_manual = mul(
            mul(
                from_axis_angle([0.0, 1.0, 0.0], y),
                from_axis_angle([1.0, 0.0, 0.0], p),
            ),
            from_axis_angle([0.0, 0.0, 1.0], r),
        );
        assert_mat_close(to_matrix(q_combined), to_matrix(q_manual), 1e-5);
        assert_eq!(from_euler_yxz(f32::NAN, 0.0, 0.0), IDENTITY);
    }

    #[test]
    fn axis_angle_rotate_vec_and_inverse_agree_with_matrix() {
        let q = from_axis_angle([1.0, 2.0, -0.5], 1.1);
        let v = [0.7, -1.3, 2.2];
        let v_quat = rotate_vec(q, v);
        let v_mat = math::transform_point(&to_matrix(q), v);
        assert_vec3_close(v_quat, v_mat, 1e-5);

        let inv = inverse(q);
        let back = rotate_vec(inv, v_quat);
        assert_vec3_close(back, v, 1e-5);
        assert_mat_close(to_matrix(mul(q, inv)), math::IDENTITY, 1e-5);

        assert_eq!(from_axis_angle([0.0, 0.0, 0.0], 1.0), IDENTITY);
        assert_eq!(from_axis_angle([0.0, 1.0, 0.0], f32::INFINITY), IDENTITY);
        assert_eq!(rotate_vec(q, [f32::NAN, 0.0, 0.0]), [0.0, 0.0, 0.0]);
    }

    #[test]
    fn look_rotation_maps_negative_z_to_forward_for_all_directions() {
        let dirs = [
            [0.0, 0.0, -1.0],
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            [-1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0],
            [0.6, 0.5, -0.8],
            [-0.3, -0.9, 0.2],
        ];
        for d in dirs {
            let q = look_rotation(d, [0.0, 1.0, 0.0]);
            let len = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let expected = [d[0] / len, d[1] / len, d[2] / len];
            let actual = rotate_vec(q, [0.0, 0.0, -1.0]);
            assert_vec3_close(actual, expected, 1e-4);
            // Determinant must be +1 (proper rotation, no mirroring).
            assert!((math::determinant3(&to_matrix(q)) - 1.0).abs() < 1e-4);
        }
        assert_eq!(look_rotation([0.0, 0.0, 0.0], [0.0, 1.0, 0.0]), IDENTITY);
        assert_eq!(
            look_rotation([f32::NAN, 0.0, 0.0], [0.0, 1.0, 0.0]),
            IDENTITY
        );
    }

    #[test]
    fn slerp_takes_shortest_arc_and_clamps_non_finite() {
        let a = IDENTITY;
        let b = from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_2);
        let mid = slerp(a, b, 0.5);
        let expected = from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_4);
        assert_mat_close(to_matrix(mid), to_matrix(expected), 1e-5);

        // Negated quaternion represents the same rotation; slerp still takes short arc.
        let b_neg = [-b[0], -b[1], -b[2], -b[3]];
        let mid_neg = slerp(a, b_neg, 0.5);
        assert_mat_close(to_matrix(mid_neg), to_matrix(expected), 1e-5);

        // Endpoints and hostile t.
        assert_mat_close(to_matrix(slerp(a, b, -10.0)), to_matrix(a), 1e-5);
        assert_mat_close(to_matrix(slerp(a, b, 10.0)), to_matrix(b), 1e-5);
        assert_mat_close(to_matrix(slerp(a, b, f32::NAN)), to_matrix(a), 1e-5);

        // Nearly identical quaternions take linear fallback cleanly.
        let near = from_axis_angle([0.0, 1.0, 0.0], 1e-4);
        let mid_near = slerp(a, near, 0.5);
        let expected_near = from_axis_angle([0.0, 1.0, 0.0], 0.5e-4);
        assert_mat_close(to_matrix(mid_near), to_matrix(expected_near), 1e-5);

        // 180-degree opposite rotations stay finite.
        let opp = from_axis_angle([0.0, 1.0, 0.0], PI);
        let half_opp = slerp(a, opp, 0.5);
        assert!(quat_is_finite(half_opp));
    }

    #[test]
    fn from_matrix_round_trips_trs_and_handles_reflections_and_degenerates() {
        let cases = [
            (IDENTITY, [1.0, 1.0, 1.0]),
            (from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_2), [2.0, 3.0, 0.5]),
            (from_axis_angle([1.0, 0.0, 0.0], PI), [1.5, 1.5, 1.5]),
            (from_euler_yxz(0.6, -1.3, 0.8), [0.25, 4.0, 2.0]),
            (from_euler_yxz(-1.1, 2.4, -0.5), [-2.0, 2.0, 2.0]), // reflection
            (from_euler_yxz(0.5, -0.9, 0.3), [1e-7, 1e-7, 1e-7]), // tiny uniform scale
            (from_euler_yxz(-0.4, 1.2, -0.7), [1e-20, 1e-20, 1e-20]), // sub-det3 scale
            (from_euler_yxz(0.3, 0.8, -0.5), [1e20, 1e20, 1e20]), // huge scale
        ];
        for (expected, scale) in cases {
            let m = math::trs([5.0, -3.0, 2.0], expected, scale);
            let extracted = from_matrix(&m);
            assert!(quat_is_finite(extracted));
            assert_mat_close(to_matrix(extracted), to_matrix(expected), 1e-4);
        }

        // Degenerate zero-scale, rank-deficient (coplanar), and NaN matrices fall back cleanly to IDENTITY.
        let zero_scale = math::trs([1.0, 2.0, 3.0], IDENTITY, [0.0, 1.0, 1.0]);
        assert_eq!(try_from_matrix(&zero_scale), None);
        assert_eq!(from_matrix(&zero_scale), IDENTITY);
        let singular_coplanar: Matrix = [
            0.0, 1.0, 0.0, 0.0, // col 0 = (0, 1, 0)
            -1.0, 0.0, 0.0, 0.0, // col 1 = (-1, 0, 0)
            0.0, 1.0, 0.0, 0.0, // col 2 = (0, 1, 0) (dependent on col 0!)
            0.0, 0.0, 0.0, 1.0,
        ];
        assert_eq!(try_from_matrix(&singular_coplanar), None);
        assert_eq!(from_matrix(&singular_coplanar), IDENTITY);
        let mut nan_mat = math::IDENTITY;
        nan_mat[5] = f32::NAN;
        assert_eq!(try_from_matrix(&nan_mat), None);
        assert_eq!(from_matrix(&nan_mat), IDENTITY);
    }
}
