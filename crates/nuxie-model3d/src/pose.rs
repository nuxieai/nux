//! A model's node transforms at one moment of one of its animations. Each
//! moment is sampled on its own, so scrubbing backwards, or jumping, gives
//! exactly what playing to that moment would: a foldable's opening is
//! scrubbed both ways.
//!
//! Translation and scale keys blend linearly, rotations along the shorter
//! arc (glTF's linear interpolation of a rotation is a slerp), step keys hold
//! until the next key, and cubic spline keys follow their Hermite curve.
//! Morph weights are not posed; the device models have none.
use super::math::{self, Matrix};
use super::model::{AnimationPath, Interpolation, Model, Transform};

/// The model's local node transforms with animation `animation` at
/// `seconds`, clamped to its keys; the rest of the nodes, and any channel
/// on a node written as a matrix, keep their rest transforms.
pub fn animated_locals(model: &Model, animation: usize, seconds: f32) -> Vec<Matrix> {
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
    if let Some(animation) = model.animations.get(animation) {
        let seconds = if seconds.is_finite() { seconds } else { 0.0 };
        for channel in &animation.channels {
            let (Some(sampler), Some(Some(node))) = (
                animation.samplers.get(channel.sampler),
                parts.get_mut(channel.node),
            ) else {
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
    model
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
        .collect()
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
    let per_key = if sampler.interpolation == Interpolation::CubicSpline {
        3 * width
    } else {
        width
    };
    if times.is_empty() || sampler.values.len() < times.len() * per_key {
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
}
