//! A model's node transforms and morph weights at one moment of one of its
//! animations. Each moment is sampled on its own, so scrubbing backwards, or
//! jumping, gives exactly what playing to that moment would: a foldable's
//! opening is scrubbed both ways.
//!
//! Translation and scale keys blend linearly, rotations along the shorter
//! arc (glTF's linear interpolation of a rotation is a slerp), step keys hold
//! until the next key, and cubic spline keys follow their Hermite curve.
//! Morph target weights (`AnimationPath::Weights`) are initialized from
//! `node.weights` (falling back to `mesh.weights`) and evaluated across `Step`,
//! `Linear`, and `CubicSpline` channels.
use super::math::{self, Matrix};
use super::model::{
    AnimationPath, Interpolation, MAX_MORPH_TARGETS_PER_PRIMITIVE, Model, Transform,
};

/// Evaluated animation pose for one frame: local node transform matrices and
/// per-node morph target weights.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub locals: Vec<Matrix>,
    pub weights: Vec<Vec<f32>>,
}

/// Decomposed local TRS transform for one model node.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NodeTrs {
    pub translation: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

/// Decomposed animation pose (local TRS parts + per-node morph weights) prior
/// to matrix packing, used for smooth clip crossfading and mid-flight snapshots.
#[derive(Clone, Debug, PartialEq)]
pub struct SampledPose {
    pub parts: Vec<Option<NodeTrs>>,
    pub weights: Vec<Vec<f32>>,
}

/// How a per-bone local rotation override composes with the evaluated clip pose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum BoneOverrideMode {
    /// Replaces the bone's local rotation (blended by `weight` from clip rotation
    /// toward the override rotation; `weight == 1.0` is exact replacement).
    #[default]
    Replace,
    /// Layers `slerp(IDENTITY, rotation, weight)` multiplicatively in the bone's
    /// local frame (`clip_rot * weighted_delta`), preserving underlying clip motion.
    Additive,
}

/// One per-bone local rotation override.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BoneRotationOverride {
    pub node: usize,
    pub rotation: [f32; 4],
    pub mode: BoneOverrideMode,
    /// Blend weight in `[0.0, 1.0]`.
    pub weight: f32,
}

impl BoneRotationOverride {
    #[inline]
    pub const fn replace(node: usize, rotation: [f32; 4]) -> Self {
        Self {
            node,
            rotation,
            mode: BoneOverrideMode::Replace,
            weight: 1.0,
        }
    }

    #[inline]
    pub const fn additive(node: usize, rotation: [f32; 4], weight: f32) -> Self {
        Self {
            node,
            rotation,
            mode: BoneOverrideMode::Additive,
            weight,
        }
    }
}

/// Morph target weight override selector: either a numeric target index or a
/// glTF `mesh.extras.targetNames` name resolved independently on each mesh.
#[derive(Clone, Debug, PartialEq)]
pub enum MorphWeightOverride {
    Index(usize, f32),
    Named(String, f32),
}

/// Evaluates both local node transforms and per-node morph target weights for
/// `animation` at `seconds`, clamped to its keys.
pub fn evaluate(model: &Model, animation: usize, seconds: f32) -> Pose {
    evaluate_with_morph_overrides(model, Some(animation), seconds, &[], &[])
}

/// Evaluates local node transforms and per-node morph target weights, starting
/// from `animation` at `seconds` (or the model's rest pose when `animation` is
/// `None`), then applying explicit bone rotation overrides `(node_index, quat)`
/// and morph target weight overrides `(target_index, weight)`.
///
/// Out-of-bounds indices and non-finite or degenerate override inputs are
/// safely ignored.
pub fn evaluate_with_overrides(
    model: &Model,
    animation: Option<usize>,
    seconds: f32,
    bone_rot_overrides: &[(usize, [f32; 4])],
    morph_overrides: &[(usize, f32)],
) -> Pose {
    let wrapped: Vec<MorphWeightOverride> = morph_overrides
        .iter()
        .map(|&(idx, w)| MorphWeightOverride::Index(idx, w))
        .collect();
    evaluate_with_morph_overrides(model, animation, seconds, bone_rot_overrides, &wrapped)
}

/// Evaluates local node transforms and per-node morph target weights with
/// indexed and/or per-mesh named morph target overrides.
pub fn evaluate_with_morph_overrides(
    model: &Model,
    animation: Option<usize>,
    seconds: f32,
    bone_rot_overrides: &[(usize, [f32; 4])],
    morph_overrides: &[MorphWeightOverride],
) -> Pose {
    let bones: Vec<BoneRotationOverride> = bone_rot_overrides
        .iter()
        .map(|&(node, rot)| BoneRotationOverride::replace(node, rot))
        .collect();
    evaluate_with_bone_overrides(model, animation, seconds, &bones, morph_overrides)
}

/// Evaluates local node transforms and per-node morph target weights with
/// absolute and/or additive bone rotation overrides and morph target overrides.
pub fn evaluate_with_bone_overrides(
    model: &Model,
    animation: Option<usize>,
    seconds: f32,
    bone_overrides: &[BoneRotationOverride],
    morph_overrides: &[MorphWeightOverride],
) -> Pose {
    let sampled = sample_pose(model, animation, seconds);
    apply_overrides_and_finalize(model, sampled, bone_overrides, morph_overrides)
}

/// Samples a model's decomposed node TRS transforms and per-node morph target
/// weights for `animation` at `seconds` (or rest pose when `animation` is `None`)
/// without applying manual bone or morph overrides.
pub fn sample_pose(model: &Model, animation: Option<usize>, seconds: f32) -> SampledPose {
    sample_pose_inner(model, animation, seconds, true)
}

/// Samples only decomposed node TRS transforms (`weights` is left empty),
/// avoiding morph channel evaluation when only bone transforms are needed.
pub fn sample_pose_transforms(model: &Model, animation: Option<usize>, seconds: f32) -> SampledPose {
    sample_pose_inner(model, animation, seconds, false)
}

fn sample_pose_inner(
    model: &Model,
    animation: Option<usize>,
    seconds: f32,
    include_morphs: bool,
) -> SampledPose {
    let mut parts: Vec<Option<NodeTrs>> = model
        .nodes
        .iter()
        .map(|node| match node.transform {
            Transform::Trs {
                translation,
                rotation,
                scale,
            } => Some(NodeTrs {
                translation,
                rotation,
                scale,
            }),
            Transform::Matrix(_) => None,
        })
        .collect();
    let mut weights: Vec<Vec<f32>> = if include_morphs {
        (0..model.nodes.len())
            .map(|node_idx| model.rest_morph_weights(node_idx))
            .collect()
    } else {
        Vec::new()
    };

    if let Some(animation) = animation.and_then(|idx| model.animations.get(idx)) {
        let seconds = if seconds.is_finite() { seconds } else { 0.0 };
        for channel in &animation.channels {
            let Some(sampler) = animation.samplers.get(channel.sampler) else {
                continue;
            };
            if channel.path == AnimationPath::Weights {
                if !include_morphs {
                    continue;
                }
                let Some(node_weights) = weights.get_mut(channel.node) else {
                    continue;
                };
                let target_count = node_weights.len();
                let sampler_width = sampler.components;
                if target_count == 0
                    || sampler_width == 0
                    || sampler_width > MAX_MORPH_TARGETS_PER_PRIMITIVE
                {
                    continue;
                }
                if sampler_width == target_count {
                    if sample(sampler, seconds, node_weights, AnimationPath::Weights) {
                        for w in node_weights.iter_mut() {
                            if !w.is_finite() {
                                *w = 0.0;
                            }
                        }
                    }
                } else {
                    let mut scratch = vec![0.0_f32; sampler_width];
                    if sample(sampler, seconds, &mut scratch, AnimationPath::Weights) {
                        for (dst, &src) in node_weights.iter_mut().zip(scratch.iter()) {
                            *dst = if src.is_finite() { src } else { 0.0 };
                        }
                    }
                }
                continue;
            }
            let Some(Some(node)) = parts.get_mut(channel.node) else {
                continue;
            };
            let mut value = [0.0_f32; 4];
            let width = match channel.path {
                AnimationPath::Translation | AnimationPath::Scale => 3,
                AnimationPath::Rotation => 4,
                AnimationPath::Weights => continue,
            };
            if sampler.components != width
                || !sample(sampler, seconds, &mut value[..width], channel.path)
            {
                continue;
            }
            match channel.path {
                AnimationPath::Translation => node.translation = [value[0], value[1], value[2]],
                AnimationPath::Scale => node.scale = [value[0], value[1], value[2]],
                AnimationPath::Rotation => node.rotation = value,
                AnimationPath::Weights => {}
            }
        }
    }

    SampledPose { parts, weights }
}

#[inline]
fn lerp_f32(a: f32, b: f32, t: f32) -> f32 {
    let out = a + (b - a) * t;
    if out.is_finite() {
        out
    } else if b.is_finite() {
        b
    } else {
        0.0
    }
}

#[inline]
fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp_f32(a[0], b[0], t),
        lerp_f32(a[1], b[1], t),
        lerp_f32(a[2], b[2], t),
    ]
}

/// Blends two decomposed poses at `alpha` (clamped to `[0.0, 1.0]`): linear
/// interpolation for translation, scale, and morph weights, and shortest-path
/// quaternion `slerp` for rotations.
pub fn blend_sampled(from: &SampledPose, to: &SampledPose, alpha: f32) -> SampledPose {
    let t = if alpha.is_finite() {
        alpha.clamp(0.0, 1.0)
    } else {
        1.0
    };
    if t >= 1.0 {
        return to.clone();
    }
    let parts = to
        .parts
        .iter()
        .enumerate()
        .map(|(idx, to_part)| match (from.parts.get(idx).copied().flatten(), *to_part) {
            (Some(a), Some(b)) => {
                if t <= 0.0 {
                    Some(a)
                } else {
                    Some(NodeTrs {
                        translation: lerp3(a.translation, b.translation, t),
                        rotation: crate::quat::slerp(a.rotation, b.rotation, t),
                        scale: lerp3(a.scale, b.scale, t),
                    })
                }
            }
            (None, Some(b)) => Some(b),
            (_, None) => None,
        })
        .collect();
    let weights = to
        .weights
        .iter()
        .enumerate()
        .map(|(node_idx, to_w)| {
            let from_w = from.weights.get(node_idx);
            to_w.iter()
                .enumerate()
                .map(|(k, &wb)| {
                    let wa = from_w.and_then(|v| v.get(k)).copied().unwrap_or(0.0);
                    lerp_f32(wa, wb, t)
                })
                .collect()
        })
        .collect();
    SampledPose { parts, weights }
}

#[inline]
fn scale_safe_len3([x, y, z]: [f32; 3]) -> f32 {
    let max_abs = x.abs().max(y.abs()).max(z.abs());
    if !max_abs.is_finite() || max_abs == 0.0 {
        return 0.0;
    }
    let (sx, sy, sz) = (x / max_abs, y / max_abs, z / max_abs);
    let len = max_abs * (sx * sx + sy * sy + sz * sz).sqrt();
    if len.is_finite() { len } else { max_abs }
}

#[inline]
fn normalized_det3(m: &Matrix) -> f32 {
    let norm_col = |[x, y, z]: [f32; 3]| -> Option<[f32; 3]> {
        let max_abs = x.abs().max(y.abs()).max(z.abs());
        if !max_abs.is_finite() || max_abs == 0.0 {
            return None;
        }
        let (sx, sy, sz) = (x / max_abs, y / max_abs, z / max_abs);
        let len = (sx * sx + sy * sy + sz * sz).sqrt();
        (len.is_finite() && len > 0.0).then_some([sx / len, sy / len, sz / len])
    };
    let Some(u0) = norm_col([m[0], m[1], m[2]]) else {
        return 0.0;
    };
    let Some(u1) = norm_col([m[4], m[5], m[6]]) else {
        return 0.0;
    };
    let Some(u2) = norm_col([m[8], m[9], m[10]]) else {
        return 0.0;
    };
    let cx = u1[1] * u2[2] - u1[2] * u2[1];
    let cy = u1[2] * u2[0] - u1[0] * u2[2];
    let cz = u1[0] * u2[1] - u1[1] * u2[0];
    u0[0] * cx + u0[1] * cy + u0[2] * cz
}

fn decompose_matrix_node_translation_scale(m: &Matrix) -> ([f32; 3], [f32; 3]) {
    let translation = [m[12], m[13], m[14]];
    let mut sx = scale_safe_len3([m[0], m[1], m[2]]);
    let sy = scale_safe_len3([m[4], m[5], m[6]]);
    let sz = scale_safe_len3([m[8], m[9], m[10]]);
    // Preserve reflection polarity for matrix-backed nodes using scale-invariant
    // normalized columns so extreme scales (1e-20 / 1e20) never overflow/underflow.
    if normalized_det3(m) < 0.0 {
        sx = -sx;
    }
    let scale = [
        if sx.is_finite() { sx } else { 1.0 },
        if sy.is_finite() { sy } else { 1.0 },
        if sz.is_finite() { sz } else { 1.0 },
    ];
    (translation, scale)
}

fn apply_bone_overrides_to_parts(
    model: &Model,
    parts: &mut [Option<NodeTrs>],
    bone_overrides: &[BoneRotationOverride],
) {
    for ov in bone_overrides {
        if !ov.weight.is_finite() {
            continue;
        }
        let weight = ov.weight.clamp(0.0, 1.0);
        let Some(norm_rot) = crate::quat::try_normalize(ov.rotation) else {
            continue;
        };
        let Some(slot) = parts.get_mut(ov.node) else {
            continue;
        };
        if weight <= 0.0 {
            continue;
        }
        let node_parts = match slot {
            Some(p) => p,
            None => {
                let Some(node) = model.nodes.get(ov.node) else {
                    continue;
                };
                let m = node.transform.matrix();
                let needs_base_rotation =
                    ov.mode == BoneOverrideMode::Additive || weight < 1.0;
                let base_rot = if needs_base_rotation {
                    // Preserve the original matrix intact when a singular/zero-scale
                    // matrix-backed bone cannot have its base rotation reliably recovered.
                    let Some(q) = crate::quat::try_from_matrix(&m) else {
                        continue;
                    };
                    q
                } else {
                    norm_rot
                };
                let (translation, scale) = decompose_matrix_node_translation_scale(&m);
                *slot = Some(NodeTrs {
                    translation,
                    rotation: base_rot,
                    scale,
                });
                match slot.as_mut() {
                    Some(p) => p,
                    None => continue,
                }
            }
        };
        match ov.mode {
            BoneOverrideMode::Replace => {
                if weight >= 1.0 {
                    node_parts.rotation = norm_rot;
                } else {
                    let base = crate::quat::normalize(node_parts.rotation);
                    node_parts.rotation = crate::quat::slerp(base, norm_rot, weight);
                }
            }
            BoneOverrideMode::Additive => {
                let base = crate::quat::normalize(node_parts.rotation);
                let delta = if weight >= 1.0 {
                    norm_rot
                } else {
                    crate::quat::slerp(crate::quat::IDENTITY, norm_rot, weight)
                };
                node_parts.rotation = crate::quat::mul(base, delta);
            }
        }
    }
}

/// Applies bone rotation overrides to a sampled pose and packs the resulting
/// local 4x4 node matrices (without evaluating morph weights).
pub fn apply_bone_overrides_to_locals(
    model: &Model,
    mut sampled: SampledPose,
    bone_overrides: &[BoneRotationOverride],
) -> Vec<Matrix> {
    apply_bone_overrides_to_parts(model, &mut sampled.parts, bone_overrides);
    model
        .nodes
        .iter()
        .zip(sampled.parts)
        .map(|(node, parts)| match parts {
            Some(NodeTrs {
                translation,
                rotation,
                scale,
            }) => math::trs(translation, rotation, scale),
            None => node.transform.matrix(),
        })
        .collect()
}

/// Applies bone rotation overrides and morph target overrides on top of a
/// sampled (or crossfaded) pose and packs the final local 4x4 node matrices.
pub fn apply_overrides_and_finalize(
    model: &Model,
    mut sampled: SampledPose,
    bone_overrides: &[BoneRotationOverride],
    morph_overrides: &[MorphWeightOverride],
) -> Pose {
    apply_bone_overrides_to_parts(model, &mut sampled.parts, bone_overrides);

    for ov in morph_overrides {
        match ov {
            MorphWeightOverride::Index(target_idx, weight) => {
                if !weight.is_finite() {
                    continue;
                }
                for node_weights in &mut sampled.weights {
                    if let Some(slot) = node_weights.get_mut(*target_idx) {
                        *slot = *weight;
                    }
                }
            }
            MorphWeightOverride::Named(name, weight) => {
                if !weight.is_finite() {
                    continue;
                }
                for (node, node_weights) in model.nodes.iter().zip(sampled.weights.iter_mut()) {
                    let Some(mesh_idx) = node.mesh else {
                        continue;
                    };
                    let Some(mesh) = model.meshes.get(mesh_idx) else {
                        continue;
                    };
                    if let Some(target_idx) = mesh.morph_target_names.iter().position(|n| n == name)
                        && let Some(slot) = node_weights.get_mut(target_idx)
                    {
                        *slot = *weight;
                    }
                }
            }
        }
    }

    let locals = model
        .nodes
        .iter()
        .zip(sampled.parts)
        .map(|(node, parts)| match parts {
            Some(NodeTrs {
                translation,
                rotation,
                scale,
            }) => math::trs(translation, rotation, scale),
            None => node.transform.matrix(),
        })
        .collect();
    Pose {
        locals,
        weights: sampled.weights,
    }
}

/// The model's local node transforms with animation `animation` at
/// `seconds`, clamped to its keys; the rest of the nodes, and any channel
/// on a node written as a matrix, keep their rest transforms.
pub fn animated_locals(model: &Model, animation: usize, seconds: f32) -> Vec<Matrix> {
    evaluate(model, animation, seconds).locals
}

/// Writes the sampler's value at `seconds` into `out` (its components),
/// or returns `false` for a sampler with no keys or too few values.
fn sample(
    sampler: &super::model::AnimationSampler,
    seconds: f32,
    out: &mut [f32],
    path: AnimationPath,
) -> bool {
    let times = &sampler.times;
    let width = out.len();
    if width == 0 || times.is_empty() {
        return false;
    }
    let Some(per_key) = (if sampler.interpolation == Interpolation::CubicSpline {
        width.checked_mul(3)
    } else {
        Some(width)
    }) else {
        return false;
    };
    let Some(needed) = times.len().checked_mul(per_key) else {
        return false;
    };
    if sampler.values.len() < needed {
        return false;
    }
    let value = |key: usize, part: usize| {
        let start = key * per_key + part * width;
        &sampler.values[start..start + width]
    };
    // The value itself sits in the middle of a cubic key's three parts.
    let middle = usize::from(sampler.interpolation == Interpolation::CubicSpline);
    let last = times.len() - 1;
    if seconds <= times[0] || last == 0 {
        out.copy_from_slice(value(0, middle));
        return true;
    }
    if seconds >= times[last] {
        out.copy_from_slice(value(last, middle));
        return true;
    }
    // The last key at or before `seconds`.
    let key = times.partition_point(|time| *time <= seconds) - 1;
    let next = key + 1;
    let span = times[next] - times[key];
    let amount = if span > 0.0 {
        ((seconds - times[key]) / span).clamp(0.0, 1.0)
    } else {
        0.0
    };
    match sampler.interpolation {
        Interpolation::Step => out.copy_from_slice(value(key, 0)),
        Interpolation::Linear if path == AnimationPath::Rotation => {
            let a = [
                value(key, 0)[0],
                value(key, 0)[1],
                value(key, 0)[2],
                value(key, 0)[3],
            ];
            let b = [
                value(next, 0)[0],
                value(next, 0)[1],
                value(next, 0)[2],
                value(next, 0)[3],
            ];
            out.copy_from_slice(&slerp(a, b, amount));
        }
        Interpolation::Linear => {
            for (index, slot) in out.iter_mut().enumerate() {
                let (a, b) = (value(key, 0)[index], value(next, 0)[index]);
                *slot = a + (b - a) * amount;
            }
        }
        Interpolation::CubicSpline => {
            let (t, t2, t3) = (amount, amount * amount, amount * amount * amount);
            let (h00, h10, h01, h11) = (
                2.0 * t3 - 3.0 * t2 + 1.0,
                t3 - 2.0 * t2 + t,
                -2.0 * t3 + 3.0 * t2,
                t3 - t2,
            );
            for (index, slot) in out.iter_mut().enumerate() {
                let start = value(key, 1)[index];
                let out_tangent = value(key, 2)[index] * span;
                let end = value(next, 1)[index];
                let in_tangent = value(next, 0)[index] * span;
                *slot = h00 * start + h10 * out_tangent + h01 * end + h11 * in_tangent;
            }
            if path == AnimationPath::Rotation {
                let normalized = math::normalize([out[0], out[1], out[2], out[3]])
                    .unwrap_or([0.0, 0.0, 0.0, 1.0]);
                out.copy_from_slice(&normalized);
            }
        }
    }
    true
}

/// The rotation `amount` of the way from `a` to `b` along the shorter arc.
fn slerp(a: [f32; 4], mut b: [f32; 4], amount: f32) -> [f32; 4] {
    let mut dot: f32 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
    if dot < 0.0 {
        b = b.map(|value| -value);
        dot = -dot;
    }
    let blended = if dot > 0.9995 {
        std::array::from_fn(|index| a[index] + (b[index] - a[index]) * amount)
    } else {
        let angle = dot.min(1.0).acos();
        let sin = angle.sin();
        let (wa, wb) = (
            ((1.0 - amount) * angle).sin() / sin,
            (amount * angle).sin() / sin,
        );
        std::array::from_fn(|index| a[index] * wa + b[index] * wb)
    };
    math::normalize(blended).unwrap_or(a)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slerp_turns_along_the_shorter_arc_at_a_steady_rate() {
        let quarter = [
            0.0,
            (std::f32::consts::FRAC_PI_4).sin(),
            0.0,
            (std::f32::consts::FRAC_PI_4).cos(),
        ];
        let half_way = slerp([0.0, 0.0, 0.0, 1.0], quarter, 0.5);
        let eighth = (std::f32::consts::PI / 8.0).sin_cos();
        assert!(
            (half_way[1] - eighth.0).abs() < 1e-5 && (half_way[3] - eighth.1).abs() < 1e-5,
            "{half_way:?}"
        );
        // The same rotation written negated takes the same short way.
        let negated = slerp([0.0, 0.0, 0.0, 1.0], quarter.map(|value| -value), 0.5);
        assert!((negated[1].abs() - eighth.0).abs() < 1e-5, "{negated:?}");
    }

    #[test]
    fn evaluates_morph_weights_step_linear_cubicspline_and_rest_fallback() {
        use std::sync::Arc;

        use crate::model::{
            Animation, AnimationSampler, Bounds, Channel, Mesh, MorphTarget, Node, Primitive,
        };

        let make_model = |interpolation: Interpolation,
                          times: Vec<f32>,
                          values: Vec<f32>,
                          components: usize,
                          node_weights: Option<Vec<f32>>| {
            let prim = Primitive {
                index_in_file: 0,
                positions: Arc::from([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
                normals: None,
                tangents: None,
                tex_coords: Vec::new(),
                colors: None,
                influences: Vec::new(),
                indices: Arc::from([0, 1, 2]),
                material: None,
                bounds: Bounds::EMPTY,
                morph_targets: vec![
                    MorphTarget {
                        positions: Some(Arc::from([[0.0, 1.0, 0.0]; 3])),
                        normals: None,
                        tangents: None,
                    },
                    MorphTarget {
                        positions: Some(Arc::from([[0.0, 0.0, 1.0]; 3])),
                        normals: None,
                        tangents: None,
                    },
                ],
            };
            Model {
                meshes: vec![Mesh {
                    name: None,
                    primitives: vec![prim],
                    weights: vec![0.25, 0.75],
                    morph_target_count: 2,
                    morph_target_names: Vec::new(),
                }],
                materials: Vec::new(),
                textures: Vec::new(),
                images: Vec::new(),
                nodes: vec![
                    Node {
                        name: Some("animated".to_owned()),
                        parent: None,
                        children: Vec::new(),
                        transform: Transform::Trs {
                            translation: [0.0; 3],
                            rotation: [0.0, 0.0, 0.0, 1.0],
                            scale: [1.0; 3],
                        },
                        mesh: Some(0),
                        skin: None,
                        weights: node_weights,
                    },
                    Node {
                        name: Some("static_fallback".to_owned()),
                        parent: None,
                        children: Vec::new(),
                        transform: Transform::Trs {
                            translation: [0.0; 3],
                            rotation: [0.0, 0.0, 0.0, 1.0],
                            scale: [1.0; 3],
                        },
                        mesh: Some(0),
                        skin: None,
                        weights: Some(vec![0.1, 0.9]),
                    },
                ],
                scene: vec![0, 1],
                skins: Vec::new(),
                animations: vec![Animation {
                    name: Some("morph".to_owned()),
                    channels: vec![Channel {
                        sampler: 0,
                        node: 0,
                        path: AnimationPath::Weights,
                    }],
                    samplers: vec![AnimationSampler {
                        times: Arc::from(times),
                        values: Arc::from(values),
                        components,
                        interpolation,
                    }],
                    duration: 1.0,
                }],
                draws: Vec::new(),
                bounds: Bounds::EMPTY,
                skipped: Vec::new(),
                order: vec![0, 1],
            }
        };

        // Linear: t=0 -> [0.0, 1.0], t=1 -> [1.0, 0.2] => t=0.5 -> [0.5, 0.6].
        let linear = make_model(
            Interpolation::Linear,
            vec![0.0, 1.0],
            vec![0.0, 1.0, 1.0, 0.2],
            2,
            None,
        );
        let p_mid = evaluate(&linear, 0, 0.5);
        assert!((p_mid.weights[0][0] - 0.5).abs() < 1e-5);
        assert!((p_mid.weights[0][1] - 0.6).abs() < 1e-5);
        // Unanimated node keeps its `node.weights` override (overriding `mesh.weights`).
        assert_eq!(p_mid.weights[1], vec![0.1, 0.9]);

        // Step: holds key 0 until t=1.0.
        let step = make_model(
            Interpolation::Step,
            vec![0.0, 1.0],
            vec![0.2, 0.8, 0.9, 0.1],
            2,
            None,
        );
        let p_step = evaluate(&step, 0, 0.75);
        assert_eq!(p_step.weights[0], vec![0.2, 0.8]);
        let p_step_end = evaluate(&step, 0, 1.0);
        assert_eq!(p_step_end.weights[0], vec![0.9, 0.1]);

        // CubicSpline: 3 * K scalars per keyframe: [in_tangent(K), value(K), out_tangent(K)].
        // Key 0 (t=0): in=[0,0], val=[0.0, 1.0], out=[0.0, 0.0]
        // Key 1 (t=1): in=[0,0], val=[1.0, 0.0], out=[0.0, 0.0]
        // At t=0.5: h00=0.5, h01=0.5 => [0.5, 0.5].
        // With non-zero out_tangent on key 0 ([2.0, 0.0]), h10(0.5) = 0.125 => [0.5 + 0.25, 0.5] = [0.75, 0.5].
        let cubic = make_model(
            Interpolation::CubicSpline,
            vec![0.0, 1.0],
            vec![
                0.0, 0.0, // key 0 in-tangent
                0.0, 1.0, // key 0 value
                2.0, 0.0, // key 0 out-tangent
                0.0, 0.0, // key 1 in-tangent
                1.0, 0.0, // key 1 value
                0.0, 0.0, // key 1 out-tangent
            ],
            2,
            None,
        );
        let p_c0 = evaluate(&cubic, 0, 0.0);
        assert_eq!(p_c0.weights[0], vec![0.0, 1.0]);
        let p_cmid = evaluate(&cubic, 0, 0.5);
        assert!(
            (p_cmid.weights[0][0] - 0.75).abs() < 1e-5,
            "{:?}",
            p_cmid.weights[0]
        );
        assert!(
            (p_cmid.weights[0][1] - 0.5).abs() < 1e-5,
            "{:?}",
            p_cmid.weights[0]
        );

        // Malformed / truncated sampler never panics and falls back safely to rest weights.
        let malformed = make_model(
            Interpolation::CubicSpline,
            vec![0.0, 1.0],
            vec![1.0],
            2,
            None,
        );
        let p_bad = evaluate(&malformed, 0, 0.5);
        assert_eq!(p_bad.weights[0], vec![0.25, 0.75]);
    }

    #[test]
    fn evaluate_with_overrides_combines_rest_clip_bones_and_morphs_safely() {
        use std::f32::consts::FRAC_PI_2;
        use std::sync::Arc;

        use crate::model::{
            Animation, AnimationSampler, Bounds, Channel, Mesh, MorphTarget, Node, Primitive,
        };
        use crate::quat;

        let prim = Primitive {
            index_in_file: 0,
            positions: Arc::from([[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]]),
            normals: None,
            tangents: None,
            tex_coords: Vec::new(),
            colors: None,
            influences: Vec::new(),
            indices: Arc::from([0, 1, 2]),
            material: None,
            bounds: Bounds::EMPTY,
            morph_targets: vec![
                MorphTarget {
                    positions: Some(Arc::from([[0.0, 1.0, 0.0]; 3])),
                    normals: None,
                    tangents: None,
                },
                MorphTarget {
                    positions: Some(Arc::from([[0.0, 0.0, 1.0]; 3])),
                    normals: None,
                    tangents: None,
                },
            ],
        };
        let model = Model {
            meshes: vec![Mesh {
                name: Some("HeadMesh".to_owned()),
                primitives: vec![prim],
                weights: vec![0.2, 0.3],
                morph_target_count: 2,
                morph_target_names: Vec::new(),
            }],
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![
                Node {
                    name: Some("Head".to_owned()),
                    parent: None,
                    children: Vec::new(),
                    transform: Transform::Trs {
                        translation: [1.0, 2.0, 3.0],
                        rotation: [0.0, 0.0, 0.0, 1.0],
                        scale: [2.0, 2.0, 2.0],
                    },
                    mesh: Some(0),
                    skin: None,
                    weights: None,
                },
                Node {
                    name: Some("Arm".to_owned()),
                    parent: None,
                    children: Vec::new(),
                    transform: Transform::Matrix(math::trs(
                        [0.0, 5.0, 0.0],
                        [0.0, 0.0, 0.0, 1.0],
                        [1.0, 1.0, 1.0],
                    )),
                    mesh: None,
                    skin: None,
                    weights: None,
                },
            ],
            scene: vec![0, 1],
            skins: Vec::new(),
            animations: vec![Animation {
                name: Some("nod".to_owned()),
                channels: vec![
                    Channel {
                        sampler: 0,
                        node: 0,
                        path: AnimationPath::Translation,
                    },
                    Channel {
                        sampler: 1,
                        node: 0,
                        path: AnimationPath::Weights,
                    },
                ],
                samplers: vec![
                    AnimationSampler {
                        times: Arc::from([0.0, 1.0]),
                        values: Arc::from([1.0, 2.0, 3.0, 5.0, 2.0, 3.0]),
                        components: 3,
                        interpolation: Interpolation::Linear,
                    },
                    AnimationSampler {
                        times: Arc::from([0.0, 1.0]),
                        values: Arc::from([0.0, 0.0, 1.0, 1.0]),
                        components: 2,
                        interpolation: Interpolation::Linear,
                    },
                ],
                duration: 1.0,
            }],
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0, 1],
        };

        // Rest pose (animation: None) + bone rotation override + morph override.
        let rot_y = quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_2);
        let rest_pose = evaluate_with_overrides(
            &model,
            None,
            0.5,
            &[
                (0, rot_y),
                (1, rot_y),
                (99, rot_y),                    // out-of-bounds ignored
                (0, [f32::NAN, 0.0, 0.0, 1.0]), // non-finite ignored
            ],
            &[
                (1, 0.85),
                (99, 1.0),     // out-of-bounds ignored
                (0, f32::NAN), // non-finite ignored
            ],
        );
        // Node 0 kept rest translation [1, 2, 3] and scale [2, 2, 2], with rot_y applied.
        let expected_n0 = math::trs([1.0, 2.0, 3.0], rot_y, [2.0, 2.0, 2.0]);
        for i in 0..16 {
            assert!((rest_pose.locals[0][i] - expected_n0[i]).abs() < 1e-5);
        }
        // Matrix node 1 kept translation [0, 5, 0] and got rot_y applied.
        let expected_n1 = math::trs([0.0, 5.0, 0.0], rot_y, [1.0, 1.0, 1.0]);
        for i in 0..16 {
            assert!((rest_pose.locals[1][i] - expected_n1[i]).abs() < 1e-5);
        }
        // Morph target 0 stayed at rest 0.2, target 1 became 0.85.
        assert!((rest_pose.weights[0][0] - 0.2).abs() < 1e-5);
        assert!((rest_pose.weights[0][1] - 0.85).abs() < 1e-5);
        assert!(rest_pose.weights[1].is_empty());

        // Clip playback (t=0.5 -> translation [3,2,3], weights [0.5,0.5]) + bone & morph overrides.
        let clip_pose = evaluate_with_overrides(&model, Some(0), 0.5, &[(0, rot_y)], &[(0, 0.9)]);
        let expected_clip_n0 = math::trs([3.0, 2.0, 3.0], rot_y, [2.0, 2.0, 2.0]);
        for i in 0..16 {
            assert!((clip_pose.locals[0][i] - expected_clip_n0[i]).abs() < 1e-5);
        }
        assert!((clip_pose.weights[0][0] - 0.9).abs() < 1e-5);
        assert!((clip_pose.weights[0][1] - 0.5).abs() < 1e-5);
    }

    #[test]
    fn blend_sampled_interpolates_trs_shortest_path_slerp_and_morph_weights() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4};

        let rot_a = crate::quat::IDENTITY;
        // Negated quaternion for +90 deg around Y (negative dot product with IDENTITY).
        let rot_b_pos = crate::quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_2);
        let rot_b_neg = [-rot_b_pos[0], -rot_b_pos[1], -rot_b_pos[2], -rot_b_pos[3]];

        let from = SampledPose {
            parts: vec![
                Some(NodeTrs {
                    translation: [0.0, 2.0, -4.0],
                    rotation: rot_a,
                    scale: [1.0, 1.0, 1.0],
                }),
                None,
            ],
            weights: vec![vec![0.0, 1.0], Vec::new()],
        };
        let to = SampledPose {
            parts: vec![
                Some(NodeTrs {
                    translation: [4.0, 6.0, 0.0],
                    rotation: rot_b_neg,
                    scale: [3.0, 5.0, 1.0],
                }),
                None,
            ],
            weights: vec![vec![0.8, 0.2], Vec::new()],
        };

        let mid = blend_sampled(&from, &to, 0.5);
        let n0 = mid.parts[0].expect("TRS node");
        assert!((n0.translation[0] - 2.0).abs() < 1e-5);
        assert!((n0.translation[1] - 4.0).abs() < 1e-5);
        assert!((n0.translation[2] - (-2.0)).abs() < 1e-5);
        assert!((n0.scale[0] - 2.0).abs() < 1e-5);
        assert!((n0.scale[1] - 3.0).abs() < 1e-5);
        assert!((n0.scale[2] - 1.0).abs() < 1e-5);
        // Shortest-path midpoint between 0 and 90 deg is +45 deg around Y.
        let expected_mid = crate::quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_4);
        let m_actual = crate::quat::to_matrix(n0.rotation);
        let m_expected = crate::quat::to_matrix(expected_mid);
        for i in 0..16 {
            assert!(
                (m_actual[i] - m_expected[i]).abs() < 1e-5,
                "shortest-path slerp mismatch at {i}: {m_actual:?} vs {m_expected:?}"
            );
        }
        assert!((mid.weights[0][0] - 0.4).abs() < 1e-5);
        assert!((mid.weights[0][1] - 0.6).abs() < 1e-5);
        assert!(mid.parts[1].is_none());

        // Endpoints and non-finite alpha stay clean.
        assert_eq!(blend_sampled(&from, &to, 0.0), from);
        assert_eq!(blend_sampled(&from, &to, 1.0), to);
        assert_eq!(blend_sampled(&from, &to, f32::NAN), to);
    }

    #[test]
    fn additive_bone_override_layers_weighted_delta_over_clip_and_matrix_nodes() {
        use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6};
        use std::sync::Arc;

        use crate::model::{Animation, AnimationSampler, Bounds, Channel, Node};
        use crate::quat;

        let base_rot_clip = quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_4);
        let base_rot_matrix = quat::from_axis_angle([0.0, 0.0, 1.0], FRAC_PI_6);
        let model = Model {
            meshes: Vec::new(),
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![
                Node {
                    name: Some("Head".to_owned()),
                    parent: None,
                    children: Vec::new(),
                    transform: Transform::Trs {
                        translation: [0.0, 1.0, 0.0],
                        rotation: quat::IDENTITY,
                        scale: [1.0; 3],
                    },
                    mesh: None,
                    skin: None,
                    weights: None,
                },
                Node {
                    name: Some("MatrixBone".to_owned()),
                    parent: None,
                    children: Vec::new(),
                    transform: Transform::Matrix(math::trs(
                        [2.0, 0.0, 0.0],
                        base_rot_matrix,
                        [1.0; 3],
                    )),
                    mesh: None,
                    skin: None,
                    weights: None,
                },
            ],
            scene: vec![0, 1],
            skins: Vec::new(),
            animations: vec![Animation {
                name: Some("Idle".to_owned()),
                channels: vec![Channel {
                    sampler: 0,
                    node: 0,
                    path: AnimationPath::Rotation,
                }],
                samplers: vec![AnimationSampler {
                    times: Arc::from([0.0, 1.0]),
                    values: Arc::from([
                        base_rot_clip[0],
                        base_rot_clip[1],
                        base_rot_clip[2],
                        base_rot_clip[3],
                        base_rot_clip[0],
                        base_rot_clip[1],
                        base_rot_clip[2],
                        base_rot_clip[3],
                    ]),
                    components: 4,
                    interpolation: Interpolation::Linear,
                }],
                duration: 1.0,
            }],
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0, 1],
        };

        let delta_pitch = quat::from_axis_angle([1.0, 0.0, 0.0], FRAC_PI_2);

        // weight = 0.0 preserves exact clip pose.
        let p0 = evaluate_with_bone_overrides(
            &model,
            Some(0),
            0.5,
            &[BoneRotationOverride::additive(0, delta_pitch, 0.0)],
            &[],
        );
        let expected_w0 = math::trs([0.0, 1.0, 0.0], base_rot_clip, [1.0; 3]);
        for i in 0..16 {
            assert!((p0.locals[0][i] - expected_w0[i]).abs() < 1e-5);
        }

        // weight = 0.5 composes clip_rot * slerp(IDENTITY, delta_pitch, 0.5) (local +45 deg X).
        let p_half = evaluate_with_bone_overrides(
            &model,
            Some(0),
            0.5,
            &[BoneRotationOverride::additive(0, delta_pitch, 0.5)],
            &[],
        );
        let half_pitch = quat::from_axis_angle([1.0, 0.0, 0.0], FRAC_PI_4);
        let expected_half = math::trs(
            [0.0, 1.0, 0.0],
            quat::mul(base_rot_clip, half_pitch),
            [1.0; 3],
        );
        for i in 0..16 {
            assert!(
                (p_half.locals[0][i] - expected_half[i]).abs() < 1e-5,
                "half-weight additive mismatch at {i}: {:?} vs {:?}",
                p_half.locals[0],
                expected_half
            );
        }

        // weight = 1.0 composes full local delta on both TRS clip bone and Matrix-backed bone.
        let delta_z = quat::from_axis_angle([0.0, 0.0, 1.0], FRAC_PI_6);
        let p1 = evaluate_with_bone_overrides(
            &model,
            Some(0),
            0.5,
            &[
                BoneRotationOverride::additive(0, delta_pitch, 1.0),
                BoneRotationOverride::additive(1, delta_z, 1.0),
            ],
            &[],
        );
        let expected_full = math::trs(
            [0.0, 1.0, 0.0],
            quat::mul(base_rot_clip, delta_pitch),
            [1.0; 3],
        );
        let expected_mat_node = math::trs(
            [2.0, 0.0, 0.0],
            quat::mul(base_rot_matrix, delta_z),
            [1.0; 3],
        );
        for i in 0..16 {
            assert!((p1.locals[0][i] - expected_full[i]).abs() < 1e-5);
            assert!((p1.locals[1][i] - expected_mat_node[i]).abs() < 1e-5);
        }

        // Replace mode discards clip rotation (matches existing behavior).
        let p_rep = evaluate_with_bone_overrides(
            &model,
            Some(0),
            0.5,
            &[BoneRotationOverride::replace(0, delta_pitch)],
            &[],
        );
        let expected_rep = math::trs([0.0, 1.0, 0.0], delta_pitch, [1.0; 3]);
        for i in 0..16 {
            assert!((p_rep.locals[0][i] - expected_rep[i]).abs() < 1e-5);
        }

        // Singular matrix-backed node (rotated with one zero-scale axis): additive identity
        // must preserve the original matrix instead of overwriting orientation with IDENTITY.
        let singular_rot_matrix = math::trs(
            [1.0, 2.0, 3.0],
            quat::from_axis_angle([0.0, 0.0, 1.0], FRAC_PI_2),
            [0.0, 2.0, 1.0],
        );
        let singular_model = Model {
            meshes: Vec::new(),
            materials: Vec::new(),
            textures: Vec::new(),
            images: Vec::new(),
            nodes: vec![Node {
                name: Some("FlatCard".to_owned()),
                parent: None,
                children: Vec::new(),
                transform: Transform::Matrix(singular_rot_matrix),
                mesh: None,
                skin: None,
                weights: None,
            }],
            scene: vec![0],
            skins: Vec::new(),
            animations: Vec::new(),
            draws: Vec::new(),
            bounds: Bounds::EMPTY,
            skipped: Vec::new(),
            order: vec![0],
        };
        let p_sing_add = evaluate_with_bone_overrides(
            &singular_model,
            None,
            0.0,
            &[BoneRotationOverride::additive(0, quat::IDENTITY, 1.0)],
            &[],
        );
        assert_eq!(p_sing_add.locals[0], singular_rot_matrix);

        // Extreme finite scales (1e20 and 1e-20, including reflection) must be preserved
        // under additive identity overrides without squaring overflow/underflow.
        for scale in [
            [1e20_f32, 1e20, 1e20],
            [-1e20_f32, 1e20, 1e20],
            [1e-20_f32, 1e-20, 1e-20],
            [-1e-20_f32, 1e-20, 1e-20],
        ] {
            let extreme_m = math::trs(
                [0.0, 1.0, 0.0],
                quat::from_axis_angle([0.0, 1.0, 0.0], FRAC_PI_4),
                scale,
            );
            let extreme_model = Model {
                meshes: Vec::new(),
                materials: Vec::new(),
                textures: Vec::new(),
                images: Vec::new(),
                nodes: vec![Node {
                    name: Some("Extreme".to_owned()),
                    parent: None,
                    children: Vec::new(),
                    transform: Transform::Matrix(extreme_m),
                    mesh: None,
                    skin: None,
                    weights: None,
                }],
                scene: vec![0],
                skins: Vec::new(),
                animations: Vec::new(),
                draws: Vec::new(),
                bounds: Bounds::EMPTY,
                skipped: Vec::new(),
                order: vec![0],
            };
            let posed = evaluate_with_bone_overrides(
                &extreme_model,
                None,
                0.0,
                &[BoneRotationOverride::additive(0, quat::IDENTITY, 1.0)],
                &[],
            );
            let tol = scale[0].abs() * 1e-4;
            for i in 0..16 {
                assert!(
                    (posed.locals[0][i] - extreme_m[i]).abs() <= tol.max(1e-5),
                    "extreme scale {scale:?} mismatch at {i}: {:?} vs {:?}",
                    posed.locals[0],
                    extreme_m
                );
            }
        }
    }
}
