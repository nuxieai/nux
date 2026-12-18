//! A step's default length and curve, and the reader of a CSS
//! `cubic-bezier` curve. The numbers live in
//! `packages/models/src/schemas/journey-step-defaults.json`, which the
//! editor's step inspector reads too; every compiler reads them through
//! [`step_defaults`], so the defaults have one owner.
use std::sync::LazyLock;

/// The length and curve of a step that sets neither.
#[derive(Clone, Debug, PartialEq)]
pub struct StepDefaults {
    pub duration_ms: u32,
    /// As CSS writes a timing function, `cubic-bezier(x1, y1, x2, y2)`.
    pub curve: String,
}

/// The length and curve of a step that sets neither, read once from the
/// file every reader shares.
pub fn step_defaults() -> &'static StepDefaults {
    static DEFAULTS: LazyLock<StepDefaults> = LazyLock::new(|| {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "camelCase", deny_unknown_fields)]
        struct File {
            duration_ms: u32,
            curve: String,
        }
        let file: File = serde_json::from_str(include_str!(
            "../schemas/journey-step-defaults.json"
        ))
        .expect("the step defaults are a length and a curve");
        StepDefaults {
            duration_ms: file.duration_ms,
            curve: file.curve,
        }
    });
    &DEFAULTS
}

/// The two control points of a cubic Bézier timing curve, as CSS writes
/// them in `cubic-bezier(x1, y1, x2, y2)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CubicBezier {
    pub x1: f64,
    pub y1: f64,
    pub x2: f64,
    pub y2: f64,
}

impl CubicBezier {
    /// A whole `cubic-bezier(x1, y1, x2, y2)`, in any case. None for any
    /// other text.
    pub fn parse(text: &str) -> Option<Self> {
        let lower = text.to_ascii_lowercase();
        Self::from_arguments(lower.strip_prefix("cubic-bezier(")?.strip_suffix(')')?)
    }

    /// The four numbers between a curve's parentheses, separated by commas:
    /// each a plain number with no leading `+`, and each x from 0 to 1, so
    /// time only moves forward. None when any of that fails.
    pub fn from_arguments(arguments: &str) -> Option<Self> {
        let numbers: Vec<f64> = arguments
            .split(',')
            .map(|argument| number(argument.trim()))
            .collect::<Option<_>>()?;
        let [x1, y1, x2, y2] = numbers[..] else {
            return None;
        };
        ((0.0..=1.0).contains(&x1) && (0.0..=1.0).contains(&x2)).then_some(Self { x1, y1, x2, y2 })
    }
}

/// A finite number written as CSS writes one, with no leading `+`.
pub fn number(text: &str) -> Option<f64> {
    (!text.starts_with('+'))
        .then(|| text.parse::<f64>().ok())
        .flatten()
        .filter(|n| n.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_curve_is_a_cubic_bezier() {
        let defaults = step_defaults();
        assert!(defaults.duration_ms > 0);
        assert!(CubicBezier::parse(&defaults.curve).is_some(), "{}", defaults.curve);
    }

    #[test]
    fn a_curve_is_read_whole_or_not_at_all() {
        assert_eq!(
            CubicBezier::parse("Cubic-Bezier(0.4, 0, 0.2, 1)"),
            Some(CubicBezier { x1: 0.4, y1: 0.0, x2: 0.2, y2: 1.0 })
        );
        assert_eq!(CubicBezier::from_arguments("0.1, -2, 0.9, 3"), Some(CubicBezier { x1: 0.1, y1: -2.0, x2: 0.9, y2: 3.0 }));
        for wrong in ["cubic-bezier(0.4, 0, 0.2)", "cubic-bezier(1.5, 0, 0.2, 1)", "cubic-bezier(+0.4, 0, 0.2, 1)", "cubic-bezier(0.4, 0, 0.2, 1", "ease"] {
            assert_eq!(CubicBezier::parse(wrong), None, "{wrong}");
        }
    }
}
