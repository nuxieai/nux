//! `env(safe-area-inset-*)` environment lengths — the Rust mirror of the
//! shared TS grammar in `packages/core/src/views/env-length.ts`
//! (specs/safe-area-system-spec.md; grammar v2 2026-07-12).
//!
//! Scene-graph style values that use env() are stored as their CANONICAL
//! source string (the exact output of the TS `formatEnvLength`). The TS
//! authoring parser accepts full env math (var()/rem operands, arbitrary
//! calc nesting) and normalizes everything to
//!
//!   scale * clamp(inset, lo, hi) + offset
//!
//! before the wire, so this parser accepts exactly the canonical set —
//! px-only, whitespace-lenient, ASCII case-insensitive function/inset
//! names — and nothing else:
//!
//! - `env(safe-area-inset-top)`                                bare inset
//! - `calc(env(safe-area-inset-bottom) + 16px)`                inset + offset
//! - `calc(env(safe-area-inset-top) - 4px)`                    inset - offset
//! - `max(env(safe-area-inset-bottom), 24px)`                  at-least
//! - `min(env(safe-area-inset-bottom), 24px)`                  at-most
//! - `clamp(8px, env(safe-area-inset-bottom), 32px)`           both bounds
//! - `calc(K * <bounded-env> + Npx)`                           general form
//!   (K != 1 and/or an offset combined with bounds; K may be negative,
//!   the offset sign rides the +/- operator)
//!
//! No fallback arguments (the TS parser strips them before storage), no
//! var()/rem (resolved before the wire), no nesting beyond the canonical
//! shapes. Anything unrecognized returns `None`, which callers treat as a
//! recorded style drop, the same policy as any other unsupported length
//! value. The shared conformance battery (`env-length-matrix.json`) drives
//! both sides.

/// The safe-area edge an env length reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EnvInsetEdge {
    Top,
    Right,
    Bottom,
    Left,
}

/// A parsed environment-bound length: `scale * clamp(inset, lo, hi) + offset`
/// (lo applied first; `lo < hi` when both are present — the TS normalizer
/// folds degenerate bounds to constants before the wire).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvLength {
    pub edge: EnvInsetEdge,
    /// Multiplier on the bounded inset. 1.0 in every non-general form.
    pub scale: f32,
    /// Lower bound on the raw inset: `max(inset, lo)`.
    pub lo: Option<f32>,
    /// Upper bound on the raw inset: `min(inset, hi)`.
    pub hi: Option<f32>,
    /// Px added after scaling.
    pub offset: f32,
}

impl EnvLength {
    fn bare(edge: EnvInsetEdge) -> Self {
        EnvLength {
            edge,
            scale: 1.0,
            lo: None,
            hi: None,
            offset: 0.0,
        }
    }

    /// Resolve against the edge's inset value (logical pt). The caller picks
    /// the inset for `self.edge` from its environment.
    pub fn resolve(&self, inset: f32) -> f32 {
        let mut bounded = inset;
        if let Some(lo) = self.lo {
            bounded = bounded.max(lo);
        }
        if let Some(hi) = self.hi {
            bounded = bounded.min(hi);
        }
        self.scale * bounded + self.offset
    }
}

/// Cheap scan for an env() term anywhere in a style value, word-boundary
/// guarded so an identifier ending in "env" does not match. Mirrors the TS
/// `containsEnvFunction`.
pub fn value_contains_env_function(value: &str) -> bool {
    let bytes = value.as_bytes();
    let lower = value.to_ascii_lowercase();
    let mut from = 0;
    while let Some(found) = lower[from..].find("env(") {
        let index = from + found;
        let boundary = if index == 0 {
            true
        } else {
            let prev = bytes[index - 1];
            !(prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-')
        };
        if boundary {
            return true;
        }
        from = index + 4;
    }
    false
}

fn parse_inset_edge(raw: &str) -> Option<EnvInsetEdge> {
    let name = raw.trim().to_ascii_lowercase();
    let edge = name.strip_prefix("safe-area-inset-")?;
    match edge {
        "top" => Some(EnvInsetEdge::Top),
        "right" => Some(EnvInsetEdge::Right),
        "bottom" => Some(EnvInsetEdge::Bottom),
        "left" => Some(EnvInsetEdge::Left),
        _ => None,
    }
}

/// A px length (`16px`, `16.5px`, `.5px`, or a bare number), with an
/// optional leading sign for clamp/min/max operands (a negative bound is
/// canonical output for negative-scale expressions).
fn parse_length_px(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    let without_unit =
        if trimmed.len() >= 2 && trimmed[trimmed.len() - 2..].eq_ignore_ascii_case("px") {
            trimmed[..trimmed.len() - 2].trim_end()
        } else {
            trimmed
        };
    if without_unit.is_empty() {
        return None;
    }
    let (sign, digits) = match without_unit.strip_prefix('-') {
        Some(rest) => (-1.0_f32, rest),
        None => (1.0_f32, without_unit),
    };
    if digits.is_empty()
        || !digits
            .chars()
            .all(|char_| char_.is_ascii_digit() || char_ == '.')
    {
        return None;
    }
    digits
        .parse::<f32>()
        .ok()
        .filter(|value| value.is_finite())
        .map(|value| sign * value)
}

/// A bare scale factor (`2`, `0.5`, `-1`) — a plain number with no unit.
fn parse_scale(raw: &str) -> Option<f32> {
    let trimmed = raw.trim();
    if trimmed.to_ascii_lowercase().ends_with("px") {
        return None;
    }
    parse_length_px(trimmed).filter(|value| *value != 0.0)
}

/// Strip a case-insensitive `name(` prefix and trailing `)`, returning the
/// interior. Only matches when the WHOLE trimmed value is one call.
fn function_interior<'a>(raw: &'a str, name: &str) -> Option<&'a str> {
    let trimmed = raw.trim();
    if trimmed.len() < name.len() + 2 || !trimmed.ends_with(')') {
        return None;
    }
    let (head, tail) = trimmed.split_at(name.len());
    if !head.eq_ignore_ascii_case(name) {
        return None;
    }
    let tail = tail.trim_start();
    let interior = tail.strip_prefix('(')?;
    Some(&interior[..interior.len() - 1])
}

/// `env(safe-area-inset-X)` with no fallback (canonical form only).
fn parse_bare_env(raw: &str) -> Option<EnvInsetEdge> {
    let interior = function_interior(raw, "env")?;
    if interior.contains('(') || interior.contains(')') || interior.contains(',') {
        return None;
    }
    parse_inset_edge(interior)
}

/// Split a function interior into top-level comma-separated arguments.
fn split_top_level_commas(interior: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut depth = 0_u32;
    let mut start = 0;
    for (index, char_) in interior.char_indices() {
        match char_ {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&interior[start..index]);
                start = index + 1;
            }
            _ => {}
        }
    }
    parts.push(&interior[start..]);
    parts
}

/// The bounded-env core of a canonical value: `env(X)`, `max(env(X), N)`,
/// `min(env(X), N)`, or `clamp(LO, env(X), HI)` with `LO < HI`.
fn parse_bounded_env(raw: &str) -> Option<EnvLength> {
    if let Some(edge) = parse_bare_env(raw) {
        return Some(EnvLength::bare(edge));
    }
    if let Some(interior) = function_interior(raw, "max") {
        let parts = split_top_level_commas(interior);
        let [env_part, operand] = parts.as_slice() else {
            return None;
        };
        let edge = parse_bare_env(env_part)?;
        let lo = parse_length_px(operand)?;
        return Some(EnvLength {
            lo: Some(lo),
            ..EnvLength::bare(edge)
        });
    }
    if let Some(interior) = function_interior(raw, "min") {
        let parts = split_top_level_commas(interior);
        let [env_part, operand] = parts.as_slice() else {
            return None;
        };
        let edge = parse_bare_env(env_part)?;
        let hi = parse_length_px(operand)?;
        return Some(EnvLength {
            hi: Some(hi),
            ..EnvLength::bare(edge)
        });
    }
    if let Some(interior) = function_interior(raw, "clamp") {
        let parts = split_top_level_commas(interior);
        let [lo_part, env_part, hi_part] = parts.as_slice() else {
            return None;
        };
        let lo = parse_length_px(lo_part)?;
        let edge = parse_bare_env(env_part)?;
        let hi = parse_length_px(hi_part)?;
        if lo >= hi {
            // Degenerate bounds never leave the TS normalizer; a crossed
            // clamp here is a foreign/corrupted value, not canonical.
            return None;
        }
        return Some(EnvLength {
            lo: Some(lo),
            hi: Some(hi),
            ..EnvLength::bare(edge)
        });
    }
    None
}

/// Split `calc(...)`'s interior at the single top-level trailing `+`/`-`
/// offset operator (outside parens, not a number's leading sign). Returns
/// (head, sign, length). The canonical form has at most one.
fn split_calc_offset(interior: &str) -> Option<(&str, char, &str)> {
    let mut depth = 0_u32;
    for (index, char_) in interior.char_indices() {
        match char_ {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '+' | '-' if depth == 0 && index > 0 => {
                // A '-' that directly follows '*' or another operator is a
                // number's sign (e.g. `-1 * env(...)` handled by the scale
                // split); only treat it as the offset operator when the
                // preceding non-space byte closes a term (')' or digit/px).
                let prev = interior[..index].trim_end().bytes().last().unwrap_or(b'\0');
                if prev == b')' || prev.is_ascii_digit() || prev == b'x' || prev == b'X' {
                    return Some((&interior[..index], char_, &interior[index + 1..]));
                }
            }
            _ => {}
        }
    }
    None
}

/// Split `calc(...)`'s interior at the single top-level `*` scale operator.
fn split_calc_scale(interior: &str) -> Option<(&str, &str)> {
    let mut depth = 0_u32;
    for (index, char_) in interior.char_indices() {
        match char_ {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '*' if depth == 0 => {
                return Some((&interior[..index], &interior[index + 1..]));
            }
            _ => {}
        }
    }
    None
}

/// Parse a canonical env-length style value. Returns `None` for anything
/// that is not exactly one accepted form.
pub fn parse_env_length(value: &str) -> Option<EnvLength> {
    let raw = value.trim();

    if let Some(env) = parse_bounded_env(raw) {
        return Some(env);
    }

    let interior = function_interior(raw, "calc")?;

    // calc( [K *] bounded-env [± Npx] )
    let (scaled_part, offset) = match split_calc_offset(interior) {
        Some((head, sign, length)) => {
            let px = parse_length_px(length)?;
            if px < 0.0 {
                // The offset's sign lives in the operator in canonical
                // output; a signed length after ± is not canonical.
                return None;
            }
            (head, if sign == '-' { -px } else { px })
        }
        None => (interior, 0.0),
    };

    let env = match split_calc_scale(scaled_part) {
        Some((scale_part, env_part)) => {
            let scale = parse_scale(scale_part)?;
            let mut env = parse_bounded_env(env_part)?;
            env.scale = scale;
            env
        }
        None => parse_bounded_env(scaled_part)?,
    };

    // `calc(env(X))` with neither scale nor offset is not canonical output,
    // but it resolves identically; accept it (whitespace-lenient policy).
    Some(EnvLength { offset, ..env })
}

use crate::JsonMap;

/// Style keys whose env-resolved values clamp to >= 0, the way CSS clamps
/// calc() into the property's allowed range (`calc(env(X) - N)` under a
/// smaller inset would otherwise go negative). Absolute offsets keep their
/// sign — negative offsets are meaningful.
pub const ENV_LENGTH_CLAMPED_STYLE_KEYS: [&str; 9] = [
    "padding",
    "paddingTop",
    "paddingRight",
    "paddingBottom",
    "paddingLeft",
    "width",
    "height",
    "minWidth",
    "minHeight",
];
pub const ENV_LENGTH_OFFSET_STYLE_KEYS: [&str; 4] = ["top", "right", "bottom", "left"];

/// Resolved safe-area environment for one artboard, in logical pt.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EnvSubstitutionInsets {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

pub fn env_inset_for_edge(insets: EnvSubstitutionInsets, edge: EnvInsetEdge) -> f32 {
    match edge {
        EnvInsetEdge::Top => insets.top,
        EnvInsetEdge::Right => insets.right,
        EnvInsetEdge::Bottom => insets.bottom,
        EnvInsetEdge::Left => insets.left,
    }
}

/// Substitute resolved px for canonical `env(safe-area-inset-*)` style values
/// so every downstream reader (layout projection, publish flattening) sees
/// plain numbers resolved against the artboard's environment. Values that
/// scan as env() but fail the canonical grammar are left in place and fall
/// through to the shared reader's style-drop recording — same policy as any
/// other unsupported value. Shared by the editor engine (view_input.rs) and
/// the publish scene compiler so both surfaces resolve identically.
pub fn substitute_env_lengths_in_style(style: &mut JsonMap, insets: EnvSubstitutionInsets) {
    for (key, value) in style.iter_mut() {
        let Some(raw) = value.as_str() else {
            continue;
        };
        if !value_contains_env_function(raw) {
            continue;
        }
        let clamped = ENV_LENGTH_CLAMPED_STYLE_KEYS.contains(&key.as_str());
        if !clamped && !ENV_LENGTH_OFFSET_STYLE_KEYS.contains(&key.as_str()) {
            continue;
        }
        let Some(env) = parse_env_length(raw) else {
            continue;
        };
        let mut resolved = env.resolve(env_inset_for_edge(insets, env.edge));
        if clamped {
            resolved = resolved.max(0.0);
        }
        *value = serde_json::Value::from(resolved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(edge: EnvInsetEdge) -> EnvLength {
        EnvLength::bare(edge)
    }

    // Shared conformance battery: every matrix row's canonical string must
    // parse (strictly) and resolve to the same numbers the TS side asserts;
    // every wireInvalid string must be rejected. The TS half
    // (packages/core/src/views/env-length.test.ts) drives the authored ->
    // canonical normalization against the same fixture.
    #[test]
    fn env_length_matrix_conformance() {
        let matrix: serde_json::Value =
            serde_json::from_str(include_str!("../env-length-matrix.json"))
                .expect("env-length-matrix.json parses");
        let rows = matrix["rows"].as_array().expect("matrix rows");
        assert!(!rows.is_empty());
        let mut canonical_rows = 0;
        for (index, row) in rows.iter().enumerate() {
            let Some(canonical) = row.pointer("/expect/canonical").and_then(|v| v.as_str()) else {
                continue;
            };
            canonical_rows += 1;
            let label = format!("row {index}: {canonical}");
            let parsed = parse_env_length(canonical)
                .unwrap_or_else(|| panic!("{label}: canonical string must parse"));
            for entry in row
                .get("resolve")
                .and_then(|v| v.as_array())
                .into_iter()
                .flatten()
            {
                let inset = entry["inset"].as_f64().expect("inset") as f32;
                let expected = entry["px"].as_f64().expect("px") as f32;
                let resolved = parsed.resolve(inset);
                assert!(
                    (resolved - expected).abs() < 1e-3,
                    "{label}: resolve({inset}) = {resolved}, expected {expected}"
                );
            }
        }
        assert!(canonical_rows > 20, "matrix should carry canonical rows");

        for value in matrix["wireInvalid"].as_array().expect("wireInvalid") {
            let value = value.as_str().expect("wireInvalid string");
            assert_eq!(
                parse_env_length(value),
                None,
                "wire parser must reject {value:?}"
            );
        }
    }

    #[test]
    fn parses_canonical_bare_env_forms() {
        assert_eq!(
            parse_env_length("env(safe-area-inset-top)"),
            Some(env(EnvInsetEdge::Top))
        );
        assert_eq!(
            parse_env_length("env(safe-area-inset-right)"),
            Some(env(EnvInsetEdge::Right))
        );
        assert_eq!(
            parse_env_length("env(safe-area-inset-bottom)"),
            Some(env(EnvInsetEdge::Bottom))
        );
        assert_eq!(
            parse_env_length("env(safe-area-inset-left)"),
            Some(env(EnvInsetEdge::Left))
        );
    }

    #[test]
    fn parses_canonical_calc_forms() {
        assert_eq!(
            parse_env_length("calc(env(safe-area-inset-bottom) + 16px)"),
            Some(EnvLength {
                offset: 16.0,
                ..env(EnvInsetEdge::Bottom)
            })
        );
        assert_eq!(
            parse_env_length("calc(env(safe-area-inset-top) - 4px)"),
            Some(EnvLength {
                offset: -4.0,
                ..env(EnvInsetEdge::Top)
            })
        );
        assert_eq!(
            parse_env_length("calc(env(safe-area-inset-bottom) + 16.5px)"),
            Some(EnvLength {
                offset: 16.5,
                ..env(EnvInsetEdge::Bottom)
            })
        );
        // Legacy v1 output: `- 0px` / `+ 0px` both resolve as the bare inset.
        assert_eq!(
            parse_env_length("calc(env(safe-area-inset-left) + 0px)"),
            Some(env(EnvInsetEdge::Left))
        );
    }

    #[test]
    fn parses_canonical_bounded_forms() {
        assert_eq!(
            parse_env_length("max(env(safe-area-inset-bottom), 24px)"),
            Some(EnvLength {
                lo: Some(24.0),
                ..env(EnvInsetEdge::Bottom)
            })
        );
        assert_eq!(
            parse_env_length("min(env(safe-area-inset-bottom), 24px)"),
            Some(EnvLength {
                hi: Some(24.0),
                ..env(EnvInsetEdge::Bottom)
            })
        );
        assert_eq!(
            parse_env_length("clamp(8px, env(safe-area-inset-bottom), 32px)"),
            Some(EnvLength {
                lo: Some(8.0),
                hi: Some(32.0),
                ..env(EnvInsetEdge::Bottom)
            })
        );
    }

    #[test]
    fn parses_canonical_general_calc_forms() {
        assert_eq!(
            parse_env_length("calc(2 * env(safe-area-inset-top))"),
            Some(EnvLength {
                scale: 2.0,
                ..env(EnvInsetEdge::Top)
            })
        );
        assert_eq!(
            parse_env_length("calc(2 * env(safe-area-inset-top) + 8px)"),
            Some(EnvLength {
                scale: 2.0,
                offset: 8.0,
                ..env(EnvInsetEdge::Top)
            })
        );
        assert_eq!(
            parse_env_length("calc(max(env(safe-area-inset-bottom), 16px) + 8px)"),
            Some(EnvLength {
                lo: Some(16.0),
                offset: 8.0,
                ..env(EnvInsetEdge::Bottom)
            })
        );
        assert_eq!(
            parse_env_length("calc(-1 * min(env(safe-area-inset-top), 20px))"),
            Some(EnvLength {
                scale: -1.0,
                hi: Some(20.0),
                ..env(EnvInsetEdge::Top)
            })
        );
        assert_eq!(
            parse_env_length("calc(0.5 * clamp(8px, env(safe-area-inset-bottom), 32px) - 4px)"),
            Some(EnvLength {
                scale: 0.5,
                lo: Some(8.0),
                hi: Some(32.0),
                offset: -4.0,
                ..env(EnvInsetEdge::Bottom)
            })
        );
    }

    #[test]
    fn is_whitespace_and_case_lenient_but_grammar_strict() {
        assert_eq!(
            parse_env_length("  ENV( SAFE-AREA-INSET-TOP )  "),
            Some(env(EnvInsetEdge::Top))
        );
        assert_eq!(
            parse_env_length("calc( env(safe-area-inset-bottom)+16px )"),
            Some(EnvLength {
                offset: 16.0,
                ..env(EnvInsetEdge::Bottom)
            })
        );
        assert_eq!(
            parse_env_length("CLAMP(8PX, ENV(SAFE-AREA-INSET-BOTTOM), 32PX)"),
            Some(EnvLength {
                lo: Some(8.0),
                hi: Some(32.0),
                ..env(EnvInsetEdge::Bottom)
            })
        );
    }

    #[test]
    fn rejects_everything_outside_the_canonical_grammar() {
        for value in [
            // fallback form is stripped by the TS parser before storage
            "env(safe-area-inset-top, 20px)",
            "env(keyboard-inset-bottom)",
            "env(safe-area-inset-start)",
            "env()",
            // scale rides in front in canonical output
            "calc(env(safe-area-inset-top) * 2)",
            "calc(env(safe-area-inset-top) + 10%)",
            "calc(env(safe-area-inset-top) + 1em)",
            "calc(env(safe-area-inset-top) + 1rem)",
            "calc(env(safe-area-inset-top) + var(--x))",
            "calc(env(safe-area-inset-top) + env(safe-area-inset-bottom))",
            "max(env(safe-area-inset-top), env(safe-area-inset-bottom))",
            "max(env(safe-area-inset-top), 10px, 20px)",
            "max(24px, env(safe-area-inset-bottom))",
            "max(env(safe-area-inset-bottom) + 8px, 24px)",
            "min(env(safe-area-inset-top))",
            "clamp(32px, env(safe-area-inset-top), 8px)",
            "clamp(8px, env(safe-area-inset-top))",
            "calc(100% - env(safe-area-inset-top))",
            // a signed length after the ± operator is not canonical
            "calc(env(safe-area-inset-top) + -4px)",
            "var(--env)",
            "16px",
            "senv(safe-area-inset-top)",
            "",
        ] {
            assert_eq!(parse_env_length(value), None, "should reject {value:?}");
        }
    }

    #[test]
    fn resolve_applies_scale_bounds_and_offset() {
        let bare = env(EnvInsetEdge::Top);
        assert_eq!(bare.resolve(59.0), 59.0);
        let add = EnvLength {
            offset: 16.0,
            ..env(EnvInsetEdge::Bottom)
        };
        assert_eq!(add.resolve(34.0), 50.0);
        let subtract = EnvLength {
            offset: -20.0,
            ..env(EnvInsetEdge::Top)
        };
        assert_eq!(subtract.resolve(59.0), 39.0);
        let at_least = EnvLength {
            lo: Some(24.0),
            ..env(EnvInsetEdge::Bottom)
        };
        assert_eq!(at_least.resolve(0.0), 24.0);
        assert_eq!(at_least.resolve(34.0), 34.0);
        let at_most = EnvLength {
            hi: Some(24.0),
            ..env(EnvInsetEdge::Bottom)
        };
        assert_eq!(at_most.resolve(0.0), 0.0);
        assert_eq!(at_most.resolve(34.0), 24.0);
        let general = EnvLength {
            scale: 2.0,
            lo: Some(8.0),
            hi: Some(32.0),
            offset: -4.0,
            ..env(EnvInsetEdge::Bottom)
        };
        assert_eq!(general.resolve(0.0), 12.0);
        assert_eq!(general.resolve(20.0), 36.0);
        assert_eq!(general.resolve(50.0), 60.0);
    }

    #[test]
    fn scans_for_env_terms_with_word_boundaries() {
        assert!(value_contains_env_function("env(safe-area-inset-top)"));
        assert!(value_contains_env_function(
            "calc(env(safe-area-inset-bottom) + 16px)"
        ));
        assert!(value_contains_env_function("ENV(safe-area-inset-top)"));
        assert!(!value_contains_env_function("senv(safe-area-inset-top)"));
        assert!(!value_contains_env_function("my-env"));
        assert!(!value_contains_env_function("16px"));
    }
}
