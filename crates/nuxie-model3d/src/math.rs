//! Column-major 4x4 matrices and unit quaternions, laid out as glTF and the
//! runtime's `Mat4` lay them out: element `column * 4 + row`, translation in
//! elements 12 to 14. Quaternions are `[x, y, z, w]`.
//!
//! The product, the Y turn and the camera's projections repeat what `Mat4`
//! does because the editor reaches the runtime crate only through
//! `EditorSession`: the scene projection's architecture test refuses an
//! import of it in any other production module. The camera tests hold the
//! copies to `Mat4`.

pub type Matrix = [f32; 16];

pub const IDENTITY: Matrix = [
    1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 1.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

pub fn multiply(lhs: &Matrix, rhs: &Matrix) -> Matrix {
    let mut output = [0.0; 16];
    for column in 0..4 {
        for row in 0..4 {
            output[column * 4 + row] = (0..4)
                .map(|inner| lhs[inner * 4 + row] * rhs[column * 4 + inner])
                .sum();
        }
    }
    output
}

/// `a` after `b`: the rotation that turns by `b`, then by `a`.
pub fn multiply_quaternions([ax, ay, az, aw]: [f32; 4], [bx, by, bz, bw]: [f32; 4]) -> [f32; 4] {
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// The unit quaternion pointing the same way, or `None` when it has no
/// direction (zero or not finite).
pub fn normalize(quaternion: [f32; 4]) -> Option<[f32; 4]> {
    let length = quaternion
        .iter()
        .map(|value| value * value)
        .sum::<f32>()
        .sqrt();
    (length.is_finite() && length > f32::EPSILON).then(|| quaternion.map(|value| value / length))
}

/// The rotation a quaternion describes; it is normalized first, and one
/// with no direction is no rotation.
pub fn rotation(quaternion: [f32; 4]) -> Matrix {
    let Some([x, y, z, w]) = normalize(quaternion) else {
        return IDENTITY;
    };
    [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y + w * z),
        2.0 * (x * z - w * y),
        0.0,
        2.0 * (x * y - w * z),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z + w * x),
        0.0,
        2.0 * (x * z + w * y),
        2.0 * (y * z - w * x),
        1.0 - 2.0 * (x * x + y * y),
        0.0,
        0.0,
        0.0,
        0.0,
        1.0,
    ]
}

/// Translation, then rotation, then scale: `T * R * S`, glTF's node order.
pub fn trs(translation: [f32; 3], quaternion: [f32; 4], scale: [f32; 3]) -> Matrix {
    let mut matrix = rotation(quaternion);
    for (column, factor) in scale.into_iter().enumerate() {
        for row in 0..3 {
            matrix[column * 4 + row] *= factor;
        }
    }
    matrix[12..15].copy_from_slice(&translation);
    matrix
}

pub fn rotation_y(radians: f32) -> Matrix {
    let (sin, cos) = radians.sin_cos();
    let mut matrix = IDENTITY;
    matrix[0] = cos;
    matrix[2] = -sin;
    matrix[8] = sin;
    matrix[10] = cos;
    matrix
}

/// A point through an affine matrix.
pub fn transform_point(matrix: &Matrix, [x, y, z]: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|row| {
        matrix[row] * x + matrix[4 + row] * y + matrix[8 + row] * z + matrix[12 + row]
    })
}

/// The determinant of the upper 3x3: negative when the matrix mirrors, so
/// counter-clockwise triangles come out clockwise.
pub fn determinant3(matrix: &Matrix) -> f32 {
    let [a, b, c] = [matrix[0], matrix[4], matrix[8]];
    let [d, e, f] = [matrix[1], matrix[5], matrix[9]];
    let [g, h, i] = [matrix[2], matrix[6], matrix[10]];
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
}
