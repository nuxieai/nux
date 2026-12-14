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

/// Evaluates both local node transforms and per-node morph target weights for
/// `animation` at `seconds`, clamped to its keys.
pub fn evaluate(model: &Model, animation: usize, seconds: f32) -> Pose {
    let mut parts: Vec<Option<Parts>> = model
        .nodes
        .iter()
        .map(|node| match node.transform {
            Transform::Trs {
                translation,
                rotation,
                scale,
            } => Some(Parts {
                translation,
                rotation,
                scale,
            }),
            Transform::Matrix(_) => None,
        })
        .collect();
    let mut weights: Vec<Vec<f32>> = (0..model.nodes.len())
        .map(|node_idx| model.rest_morph_weights(node_idx))
        .collect();

    if let Some(animation) = model.animations.get(animation) {
        let seconds = if seconds.is_finite() { seconds } else { 0.0 };
        for channel in &animation.channels {
            let Some(sampler) = animation.samplers.get(channel.sampler) else {
                continue;
            };
            if channel.path == AnimationPath::Weights {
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
    let locals = model
        .nodes
        .iter()
        .zip(parts)
        .map(|(node, parts)| match parts {
            Some(Parts {
                translation,
                rotation,
                scale,
            }) => math::trs(translation, rotation, scale),
            None => node.transform.matrix(),
        })
        .collect();
    Pose { locals, weights }
}

/// The model's local node transforms with animation `animation` at
/// `seconds`, clamped to its keys; the rest of the nodes, and any channel
/// on a node written as a matrix, keep their rest transforms.
pub fn animated_locals(model: &Model, animation: usize, seconds: f32) -> Vec<Matrix> {
    evaluate(model, animation, seconds).locals
}

struct Parts {
    translation: [f32; 3],
    rotation: [f32; 4],
    scale: [f32; 3],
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
}
