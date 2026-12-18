//! The timing curves a key eases along, and the reader of their written
//! forms: CSS's `linear`, `ease`, `ease-in`, `ease-out`, `ease-in-out`,
//! `step-end` and `cubic-bezier()`, the value curve `cubic-value()`,
//! Rive's elastic rings and Nuxie's springs. Every compiler that reads a
//! curve from text reads it here, so one word has one reading.

use crate::step_defaults::{self, CubicBezier};

/// A finite number written without a leading `+`.
fn number(text: &str) -> Option<f64> {
    step_defaults::number(text)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Easing {
    Linear,
    Hold,
    Cubic {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
    /// Normalized time controls and absolute numeric property values.
    CubicValue {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
    },
    /// Rive's `ElasticInterpolator`: the change rings about its end, each
    /// swing smaller, and settles there by the end of the segment
    /// (file format decision 141).
    Elastic {
        ease: ElasticEase,
        /// How far the first swing goes, 1 the plain ring.
        amplitude: f64,
        /// How long one ring takes, as a part of the segment.
        period: f64,
    },
    /// `spring(p)`: a damped spring that settles on the next key by the
    /// end of the segment without passing it. Nuxie's `SpringInterpolator`
    /// at bounce 0 in the runtime (`crate::spring_easing`).
    Spring {
        /// The strength p, 0 to 1. The runtime's spring has no strength
        /// short of a bounce, so it no longer changes the curve.
        strength: f64,
    },
    /// `bouncy(p)`: a spring that passes the next key, swings back and
    /// settles on it by the end of the segment. Nuxie's
    /// `SpringInterpolator` at the bounce `p` stands for in the runtime.
    Bouncy {
        /// The strength p, 0 to 1: higher swings further.
        strength: f64,
    },
}

/// The strength a spring or bouncy easing takes when the file writes none.
pub const SPRING_STRENGTH: f64 = 0.6;

impl Easing {
    /// Whether only a key in a timeline takes this easing: a ring or a
    /// spring is a runtime interpolator, which a Journey transition's or a
    /// flight's cubic curve can't be.
    pub fn keys_only(self) -> bool {
        matches!(self, Easing::Elastic { .. } | Easing::Spring { .. } | Easing::Bouncy { .. })
    }

    /// Whether this easing passes the next key's value inside its segment,
    /// which a color or a switch has no room for.
    pub fn overshoots(self) -> bool {
        matches!(self, Easing::Elastic { .. } | Easing::Bouncy { .. })
    }
}

/// Which end of a segment an elastic easing rings at: Rive's
/// `ElasticInterpolator.easingValue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ElasticEase {
    /// Rings as it leaves, winding up before it goes.
    In,
    /// Rings as it arrives, past its end and back.
    Out,
    /// Both, each over half the segment.
    InOut,
}

/// The amplitude and period an elastic easing takes when the file writes
/// none: Rive's own `ElasticEase` before it reads its fields, and what Rive
/// plays for a period of 0.
pub const ELASTIC_AMPLITUDE: f64 = 1.0;
pub const ELASTIC_PERIOD: f64 = 0.5;

pub fn parse_easing(text: &str) -> Option<Easing> {
    let cubic = |x1, y1, x2, y2| Easing::Cubic { x1, y1, x2, y2 };
    let lower = text.to_ascii_lowercase();
    match lower.as_str() {
        "linear" => Some(Easing::Linear),
        "step-end" => Some(Easing::Hold),
        "ease" => Some(cubic(0.25, 0.1, 0.25, 1.0)),
        "ease-in" => Some(cubic(0.42, 0.0, 1.0, 1.0)),
        "ease-out" => Some(cubic(0.0, 0.0, 0.58, 1.0)),
        "ease-in-out" => Some(cubic(0.42, 0.0, 0.58, 1.0)),
        // Read whole or not at all here; a key's reader warns on a part.
        other if other.starts_with("elastic") => {
            parse_elastic(other).and_then(|(elastic, wrong)| wrong.is_none().then_some(elastic))
        }
        other if other.starts_with("spring") || other.starts_with("bouncy") => {
            parse_spring(other).and_then(|(spring, wrong)| wrong.is_none().then_some(spring))
        }
        // The curve's four numbers are read by the one reader every
        // compiler shares.
        other => other
            .strip_prefix("cubic-bezier(")
            .or_else(|| other.strip_prefix("cubic-value("))
            .and_then(|r| r.strip_suffix(')'))
            .and_then(CubicBezier::from_arguments)
            .map(|CubicBezier { x1, y1, x2, y2 }| {
                if other.starts_with("cubic-value(") {
                    Easing::CubicValue { x1, y1, x2, y2 }
                } else {
                    cubic(x1, y1, x2, y2)
                }
            }),
    }
}

/// A key's elastic easing (file format decision 141): `elastic-out`,
/// `elastic-in` or `elastic-in-out`, each with an optional `(amplitude)` or
/// `(amplitude, period)`. `None` for text that isn't elastic at all. A
/// mistake in it reads as the default for that part, with what was wrong.
pub fn parse_elastic(text: &str) -> Option<(Easing, Option<String>)> {
    let lower = text.trim().to_ascii_lowercase();
    let rest = lower.strip_prefix("elastic")?;
    let (name, args) = match rest.split_once('(') {
        Some((name, args)) => (name.trim(), Some(args)),
        None => (rest.trim(), None),
    };
    let mut wrong = Vec::new();
    let ease = match name {
        "-out" => ElasticEase::Out,
        "-in" => ElasticEase::In,
        "-in-out" => ElasticEase::InOut,
        _ => {
            wrong.push(format!("{} is not an elastic easing, so it rings out", text.trim()));
            ElasticEase::Out
        }
    };
    let (mut amplitude, mut period) = (ELASTIC_AMPLITUDE, ELASTIC_PERIOD);
    if let Some(args) = args {
        match args.trim_end().strip_suffix(')') {
            None => wrong.push("its numbers have no closing )".to_owned()),
            Some(args) => {
                let numbers: Vec<&str> = args.split(',').map(str::trim).collect();
                if numbers.len() > 2 {
                    wrong.push("it takes at most two numbers, amplitude then period".to_owned());
                }
                let fits = |n: f64| (n as f32).is_finite();
                if let Some(text) = numbers.first().filter(|n| !n.is_empty() || numbers.len() > 1) {
                    match number(text).filter(|n| *n >= 0.0 && fits(*n)) {
                        Some(n) => amplitude = n,
                        None => wrong.push(format!(
                            "amplitude {text} is not a number 0 or more, so it is {ELASTIC_AMPLITUDE}"
                        )),
                    }
                }
                if let Some(text) = numbers.get(1) {
                    match number(text).filter(|n| *n > 0.0 && fits(*n)) {
                        Some(n) => period = n,
                        None => wrong.push(format!(
                            "period {text} is not a number above 0, so it is {ELASTIC_PERIOD}"
                        )),
                    }
                }
            }
        }
    }
    let wrong = (!wrong.is_empty()).then(|| wrong.join("; "));
    Some((Easing::Elastic { ease, amplitude, period }, wrong))
}

/// A key's spring easing: `spring` or `bouncy`, each with an optional
/// `(strength)` from 0 to 1. `None` for text that isn't a spring at all. A
/// mistake in it reads as the default for that part, with what was wrong.
pub fn parse_spring(text: &str) -> Option<(Easing, Option<String>)> {
    let lower = text.trim().to_ascii_lowercase();
    let (bouncy, rest) = match (lower.strip_prefix("spring"), lower.strip_prefix("bouncy")) {
        (Some(rest), _) => (false, rest),
        (_, Some(rest)) => (true, rest),
        _ => return None,
    };
    let name = if bouncy { "bouncy" } else { "spring" };
    let (suffix, args) = match rest.split_once('(') {
        Some((suffix, args)) => (suffix.trim(), Some(args)),
        None => (rest.trim(), None),
    };
    let mut wrong = Vec::new();
    if !suffix.is_empty() {
        wrong.push(format!("{} is not spring or bouncy, so it is {name}", text.trim()));
    }
    let mut strength = SPRING_STRENGTH;
    if let Some(args) = args {
        match args.trim_end().strip_suffix(')') {
            None => wrong.push("its strength has no closing )".to_owned()),
            Some(args) => {
                let numbers: Vec<&str> = args.split(',').map(str::trim).collect();
                if numbers.len() > 1 {
                    wrong.push("it takes one number, its strength".to_owned());
                }
                if let Some(text) = numbers.first().filter(|n| !n.is_empty() || numbers.len() > 1) {
                    match number(text).filter(|n| (0.0..=1.0).contains(n)) {
                        Some(n) => strength = n,
                        None => wrong.push(format!(
                            "strength {text} is not a number from 0 to 1, so it is {SPRING_STRENGTH}"
                        )),
                    }
                }
            }
        }
    }
    let wrong = (!wrong.is_empty()).then(|| wrong.join("; "));
    let easing = if bouncy { Easing::Bouncy { strength } } else { Easing::Spring { strength } };
    Some((easing, wrong))
}
