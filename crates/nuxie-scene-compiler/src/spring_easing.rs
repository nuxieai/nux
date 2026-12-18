//! The markup's `spring(p)` and `bouncy(p)` as the runtime's spring.
//!
//! The runtime's `SpringInterpolator` (nux-runtime defs/nuxie, type 60004)
//! has a duration form with one number, its bounce: 0 never passes the next
//! key, above 0 passes it and settles back, and either way the spring fills
//! the segment and lands on the next key exactly. Bounce `b` gives a damping
//! ratio of `1 − b` for `b ≥ 0` (and `1/(1 + b)` below 0, which the words
//! here never reach).
//!
//! The words keep their strength `p`, 0 to 1, and each maps to the bounce
//! whose curve comes closest to the curve the word drew before the runtime
//! took a bounce, judged by the largest difference over the segment:
//!
//! - `spring(p)` is bounce 0 at every strength. Its old curve was a
//!   critically damped step on smoothstepped time, which starts slower than
//!   any spring can. The bounce that comes closest is 0.03 to 0.04 at every
//!   strength and only barely closer than 0, so `spring` keeps its promise of
//!   never passing the next key and its strength no longer changes the curve.
//! - `bouncy(p)` is `0.37 + 0.40p − 0.13p²`, a fit to the closest bounce at
//!   each tenth of `p` (0.366 at 0, 0.538 at 0.5, 0.645 at 1).
//!
//! [`progress`] is the runtime's duration curve, for crates that sample a
//! spring without the runtime; the editor's tests hold it to the runtime's
//! `duration_ease`.

/// The strength a spring or bouncy easing takes when it names none.
pub const DEFAULT_STRENGTH: f32 = 0.6;

/// The runtime's rest tolerance: from its rest time the spring is within a
/// thousandth of the way of the next key.
const REST_TOLERANCE: f64 = 1e-3;

/// `u_r`, the root of `(1 + u) e^(−u) = REST_TOLERANCE`: the rest time of a
/// critically damped spring at ω₀ = 1.
const CRITICAL_REST: f64 = 9.233_413_476_451_586;

/// The bounce `spring(p)` (`bouncy` false) or `bouncy(p)` (`bouncy` true)
/// stands for. A strength outside 0 to 1 is held there; not a number reads
/// as [`DEFAULT_STRENGTH`].
pub fn bounce(bouncy: bool, strength: f32) -> f32 {
    if !bouncy {
        return 0.0;
    }
    let p = if strength.is_nan() { DEFAULT_STRENGTH } else { strength.clamp(0.0, 1.0) };
    0.37 + 0.40 * p - 0.13 * p * p
}

/// A duration-form spring at ω₀ = 1, for a bounce from 0 to just under 1
/// (the bounces [`bounce`] gives).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DurationSpring {
    /// The damping ratio, `1 − bounce`, held within 0.001 and 1.
    zeta: f64,
    /// Its rest time in seconds at ω₀ = 1.
    rest: f64,
}

impl DurationSpring {
    pub fn new(bounce: f32) -> Self {
        let b = if bounce.is_nan() { 0.0 } else { f64::from(bounce.clamp(0.0, 1.0)) };
        let zeta = (1.0 - b).clamp(1e-3, 1.0);
        let rest = if zeta < 1.0 {
            let reach = 1.0 / (1.0 - zeta * zeta).sqrt();
            CRITICAL_REST.min((reach / REST_TOLERANCE).ln()) / zeta
        } else {
            CRITICAL_REST
        };
        Self { zeta, rest }
    }

    /// The share of the way still to go `t` seconds in.
    fn remaining(&self, t: f64) -> f64 {
        let z = self.zeta;
        if z < 1.0 {
            let wd = (1.0 - z * z).sqrt();
            (-z * t).exp() * ((wd * t).cos() + z * (wd * t).sin() / wd)
        } else {
            (-t).exp() * (1.0 + t)
        }
    }

    /// The share of the way from a key's value to the next at `time`, the
    /// share of the segment gone: 0 at the start and exactly 1 at the end.
    pub fn progress(&self, time: f64) -> f64 {
        let f = if time.is_nan() { 0.0 } else { time.clamp(0.0, 1.0) };
        if f >= 1.0 {
            return 1.0;
        }
        if f <= 0.0 {
            return 0.0;
        }
        let end = 1.0 - self.remaining(self.rest);
        (1.0 - self.remaining(f * self.rest)) / end
    }

    /// The shares of the segment where the spring turns back, furthest
    /// first: every half swing, π/ω_d apart. None when it never passes the
    /// next key.
    pub fn turning_points(&self) -> Vec<f64> {
        if self.zeta >= 1.0 {
            return Vec::new();
        }
        let half_swing = std::f64::consts::PI / (1.0 - self.zeta * self.zeta).sqrt() / self.rest;
        [half_swing, 2.0 * half_swing].into_iter().filter(|t| *t < 1.0).collect()
    }
}

/// The runtime's duration curve at `time` for `bounce`.
pub fn progress(bounce: f32, time: f64) -> f64 {
    DurationSpring::new(bounce).progress(time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_never_passes_its_key_and_bouncy_does() {
        for p in [0.0, 0.3, 0.6, 1.0] {
            assert_eq!(bounce(false, p), 0.0);
            let spring = DurationSpring::new(bounce(false, p));
            assert!(spring.turning_points().is_empty());
            for i in 1..200 {
                assert!(spring.progress(f64::from(i) / 200.0) < 1.0);
            }
            let bouncy = DurationSpring::new(bounce(true, p));
            let turn = bouncy.turning_points()[0];
            assert!(bouncy.progress(turn) > 1.0, "bouncy({p}) passes its key");
            assert_eq!(bouncy.progress(1.0), 1.0);
        }
    }

    #[test]
    fn bouncy_strength_maps_to_the_fitted_bounce() {
        assert!((bounce(true, 0.0) - 0.37).abs() < 1e-6);
        assert!((bounce(true, 0.5) - 0.5375).abs() < 1e-6);
        assert!((bounce(true, 1.0) - 0.64).abs() < 1e-6);
        assert_eq!(bounce(true, 7.0), bounce(true, 1.0));
        assert_eq!(bounce(true, f32::NAN), bounce(true, DEFAULT_STRENGTH));
    }
}
