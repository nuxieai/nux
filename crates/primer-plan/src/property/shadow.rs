//! A shadow under a box, as CSS writes it in `box-shadow`: two to four
//! lengths (horizontal offset, vertical offset, optional blur radius,
//! optional spread radius) and a color, or `none`, read into its parts
//! ([`read`]) and written back in one form ([`text`]).
//!
//! **One reading.** The compiler reads what an author wrote, its color
//! read by its own reader (hex digits, a token of the theme,
//! `light-dark()`), and writes the shadow back with its color as `#` and
//! hex digits, once for light and once for dark. The records are written
//! from that text, and a host's driver reads the same text when the
//! machine writes it, so both reach the same values through this one
//! reader ([`super::ValueKind::written`]).
//!
//! **What the engine draws.** A `Fill` before the box's background fill,
//! holding a `SolidColor`, a local `Feather` (`strength` equal to the CSS
//! blur radius, `offsetX` and `offsetY` equal to the CSS offsets) and a
//! `BoxShadow` (`spread` equal to the CSS spread radius)
//! (`third_party/nux/docs/CSS_LAYOUT.md`, 4.1 and 4.2).

use core::ops::Range;

use super::{Written, look};

/// No shadow, as CSS writes it.
pub const NONE: &str = "none";

/// The CSS keyword for an inner shadow, refused by this reader.
pub const INSET: &str = "inset";

/// Which part of a `box-shadow` a target writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShadowPart {
    Color,
    OffsetX,
    OffsetY,
    Blur,
    Spread,
}

/// One outer box shadow: its offsets, blur radius, spread radius (all in
/// points) and color.
#[derive(Debug, Clone, PartialEq)]
pub struct Shadow<C> {
    pub offset_x: f64,
    pub offset_y: f64,
    pub blur: f64,
    pub spread: f64,
    pub color: C,
}

/// A `box-shadow` read: `none`, or one outer shadow.
#[derive(Debug, Clone, PartialEq)]
pub enum Parsed<C> {
    None,
    Shadow(Shadow<C>),
}

/// Why a text is not a shadow this reader reads, and where in the text:
/// the compiler says each in words for its author.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem<E> {
    pub at: Range<usize>,
    pub wrong: Wrong<E>,
}

/// What is wrong.
#[derive(Debug, Clone, PartialEq)]
pub enum Wrong<E> {
    /// Empty or whitespace only.
    Empty,
    /// An opening `(` is never closed.
    Unclosed,
    /// A comma outside brackets separates a second shadow.
    Layered,
    /// The `inset` keyword.
    Inset,
    /// `none` written beside other parts.
    ExtraWithNone,
    /// Fewer than two lengths (horizontal and vertical offset).
    TooFewLengths,
    /// More than four lengths.
    TooManyLengths,
    /// A blur radius below 0.
    NegativeBlur,
    /// A length written with a unit other than `px`, or no finite number.
    LengthUnit,
    /// A color written between the lengths.
    ColorBetweenLengths,
    /// More than one color.
    TwoColors,
    /// Lengths with no color.
    NoColor,
    /// A color refused by the color reader.
    Color(E),
}

type Read<T, E> = Result<T, Problem<E>>;

/// `text` read as one outer `box-shadow` or `none`, refusing `inset` (used by
/// runtime paths that store the `inset` flag separately via `PROP_SHADOW_INSET`).
pub fn read<C, E>(text: &str, color: impl FnMut(&str, Range<usize>) -> Result<C, E>) -> Read<Parsed<C>, E> {
    let (parsed, _) = read_inner(text, false, color)?;
    Ok(parsed)
}

/// `text` read as one `box-shadow` or `none`, allowing an optional `inset`
/// keyword. Returns `(parsed, inset)`.
pub fn read_allowing_inset<C, E>(text: &str, color: impl FnMut(&str, Range<usize>) -> Result<C, E>) -> Read<(Parsed<C>, bool), E> {
    read_inner(text, true, color)
}

fn read_inner<C, E>(text: &str, allow_inset: bool, mut color: impl FnMut(&str, Range<usize>) -> Result<C, E>) -> Read<(Parsed<C>, bool), E> {
    let start = text.len().saturating_sub(text.trim_start().len());
    let trimmed = text.trim();
    let whole = start..start.saturating_add(trimmed.len());
    let fail = |at: Range<usize>, wrong| Err(Problem { at, wrong });
    if trimmed.is_empty() {
        return fail(0..text.len(), Wrong::Empty);
    }

    // Split by top-level whitespace while watching for unclosed `(` and
    // top-level commas (which separate multiple shadows).
    let mut tokens: Vec<(Range<usize>, &str)> = Vec::new();
    let mut depth = 0usize;
    let mut from: Option<usize> = None;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' => {
                if from.is_none() {
                    from = Some(at);
                }
                depth = depth.saturating_add(1);
            }
            ')' => {
                if depth == 0 {
                    return fail(at..whole.end, Wrong::Unclosed);
                }
                depth = depth.saturating_sub(1);
            }
            ',' if depth == 0 => {
                return fail(at..whole.end, Wrong::Layered);
            }
            c if depth == 0 && c.is_whitespace() => {
                if let Some(begin) = from.take() {
                    tokens.push((begin..at, text.get(begin..at).unwrap_or_default()));
                }
            }
            _ => {
                if from.is_none() {
                    from = Some(at);
                }
            }
        }
    }
    if let Some(begin) = from {
        tokens.push((begin..text.len(), text.get(begin..).unwrap_or_default()));
    }
    if depth != 0 {
        return fail(whole, Wrong::Unclosed);
    }

    if let [(_, tok)] = tokens.as_slice()
        && *tok == NONE
    {
        return Ok((Parsed::None, false));
    }
    let mut inset = false;
    let mut filtered: Vec<(Range<usize>, &str)> = Vec::with_capacity(tokens.len());
    for (range, tok) in tokens {
        if tok == NONE {
            return fail(range, Wrong::ExtraWithNone);
        }
        if tok.eq_ignore_ascii_case(INSET) {
            if !allow_inset || inset {
                return fail(range, Wrong::Inset);
            }
            inset = true;
            continue;
        }
        filtered.push((range, tok));
    }

    let mut lengths: Vec<(Range<usize>, f64)> = Vec::new();
    let mut parsed_color: Option<(Range<usize>, C)> = None;
    let mut color_after_lengths = false;

    for (range, tok) in filtered {
        if is_numeric_start(tok) {
            if color_after_lengths {
                if let Some((color_at, _)) = &parsed_color {
                    return fail(color_at.clone(), Wrong::ColorBetweenLengths);
                }
            }
            let Some(value) = parse_length(tok) else {
                return fail(range, Wrong::LengthUnit);
            };
            lengths.push((range, value));
        } else {
            if parsed_color.is_some() {
                return fail(range, Wrong::TwoColors);
            }
            let read_color = match color(tok, range.clone()) {
                Ok(c) => c,
                Err(e) => return fail(range, Wrong::Color(e)),
            };
            if !lengths.is_empty() {
                color_after_lengths = true;
            }
            parsed_color = Some((range, read_color));
        }
    }

    let [(_, offset_x), (_, offset_y), rest @ ..] = lengths.as_slice() else {
        return fail(whole, Wrong::TooFewLengths);
    };
    if let Some((fifth_at, _)) = rest.get(2) {
        return fail(fifth_at.clone(), Wrong::TooManyLengths);
    }
    let blur = match rest.first() {
        Some((blur_at, blur)) if *blur < 0.0 => return fail(blur_at.clone(), Wrong::NegativeBlur),
        Some((_, blur)) => *blur,
        None => 0.0,
    };
    let spread = rest.get(1).map_or(0.0, |(_, v)| *v);
    let Some((_, color_val)) = parsed_color else {
        return fail(whole, Wrong::NoColor);
    };

    Ok((
        Parsed::Shadow(Shadow {
            offset_x: *offset_x,
            offset_y: *offset_y,
            blur,
            spread,
            color: color_val,
        }),
        inset,
    ))
}

/// Whether `tok` starts like a CSS length (and not a CSS custom property
/// like `--shadow`).
fn is_numeric_start(tok: &str) -> bool {
    if tok.starts_with("--") {
        return false;
    }
    tok.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
}

/// A shadow length in points: a number or a number followed by `px`, held
/// within `f32`'s range (with `-0.0` normalized to `0.0`).
fn parse_length(tok: &str) -> Option<f64> {
    let body = tok.strip_suffix("px").unwrap_or(tok);
    if body.is_empty() || body.bytes().any(|b| matches!(b, b'i' | b'I' | b'n' | b'N')) {
        return None;
    }
    let parsed = body.parse::<f64>().ok()?;
    if parsed.is_nan() {
        return None;
    }
    let max = f64::from(f32::MAX);
    let held = parsed.clamp(-max, max);
    Some(if held == 0.0 { 0.0 } else { held })
}

/// `shadow` in the one canonical form [`read`] and [`part`] read back:
/// `"none"`, or `"<x> <y> <blur> <spread> <color>"`.
pub fn text<C: AsRef<str>>(shadow: &Parsed<C>) -> String {
    match shadow {
        Parsed::None => NONE.to_string(),
        Parsed::Shadow(s) => format!("{} {} {} {} {}", s.offset_x, s.offset_y, s.blur, s.spread, s.color.as_ref()),
    }
}

/// One part of a `box-shadow` text, as the engine's property of that part
/// takes it (`ValueKind::Shadow`).
pub fn part(written: &str, part: ShadowPart) -> Option<Written> {
    let parsed = read(written, |color, _| look::color(color).ok_or(())).ok()?;
    Some(match (parsed, part) {
        (Parsed::None, ShadowPart::Color) => Written::Color(0x0000_0000),
        (Parsed::None, ShadowPart::OffsetX | ShadowPart::OffsetY | ShadowPart::Blur | ShadowPart::Spread) => Written::Number(0.0),
        (Parsed::Shadow(s), ShadowPart::Color) => Written::Color(s.color),
        (Parsed::Shadow(s), ShadowPart::OffsetX) => Written::Number(look::narrow(s.offset_x, false)?),
        (Parsed::Shadow(s), ShadowPart::OffsetY) => Written::Number(look::narrow(s.offset_y, false)?),
        (Parsed::Shadow(s), ShadowPart::Blur) => Written::Number(look::narrow(s.blur, true)?),
        (Parsed::Shadow(s), ShadowPart::Spread) => Written::Number(look::narrow(s.spread, false)?),
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]
    use super::*;

    fn ok_color(c: &str, _: Range<usize>) -> Result<String, ()> {
        if c.starts_with('#') || c.starts_with("light-dark(") || c == "ink" {
            Ok(c.to_string())
        } else {
            Err(())
        }
    }

    #[test]
    fn reads_none_and_two_to_four_lengths() {
        assert_eq!(read("none", ok_color), Ok(Parsed::None));
        assert_eq!(
            read("0 4 #00000040", ok_color),
            Ok(Parsed::Shadow(Shadow { offset_x: 0.0, offset_y: 4.0, blur: 0.0, spread: 0.0, color: "#00000040".to_string() }))
        );
        assert_eq!(
            read("0px 4px 12px #6366f159", ok_color),
            Ok(Parsed::Shadow(Shadow { offset_x: 0.0, offset_y: 4.0, blur: 12.0, spread: 0.0, color: "#6366f159".to_string() }))
        );
        assert_eq!(
            read("0 25px 50px -12px #00000026", ok_color),
            Ok(Parsed::Shadow(Shadow { offset_x: 0.0, offset_y: 25.0, blur: 50.0, spread: -12.0, color: "#00000026".to_string() }))
        );
        assert_eq!(
            read("#00000040 -3px 6px 10px", ok_color),
            Ok(Parsed::Shadow(Shadow { offset_x: -3.0, offset_y: 6.0, blur: 10.0, spread: 0.0, color: "#00000040".to_string() }))
        );
        assert_eq!(
            read("0 4 12 light-dark(#00000026, #00000080)", ok_color),
            Ok(Parsed::Shadow(Shadow { offset_x: 0.0, offset_y: 4.0, blur: 12.0, spread: 0.0, color: "light-dark(#00000026, #00000080)".to_string() }))
        );
    }

    #[test]
    fn refuses_every_wrong_form_at_its_place() {
        assert_eq!(read("", ok_color).unwrap_err().wrong, Wrong::Empty);
        assert_eq!(read("0 4 12 light-dark(#000, #fff", ok_color).unwrap_err().wrong, Wrong::Unclosed);
        assert_eq!(read("0 2 4 #000, 0 8 16 #000", ok_color).unwrap_err().wrong, Wrong::Layered);
        assert_eq!(read("inset 0 2 4 #000", ok_color).unwrap_err().wrong, Wrong::Inset);
        assert_eq!(read("0 2 4 #000 inset", ok_color).unwrap_err().wrong, Wrong::Inset);
        assert_eq!(read("none 0 2 #000", ok_color).unwrap_err().wrong, Wrong::ExtraWithNone);
        assert_eq!(read("4 #000", ok_color).unwrap_err().wrong, Wrong::TooFewLengths);
        assert_eq!(read("0 2 4 6 8 #000", ok_color).unwrap_err().wrong, Wrong::TooManyLengths);
        assert_eq!(read("0 2 -4 #000", ok_color).unwrap_err().wrong, Wrong::NegativeBlur);
        assert_eq!(read("0 2 1rem #000", ok_color).unwrap_err().wrong, Wrong::LengthUnit);
        assert_eq!(read("0 2 50% #000", ok_color).unwrap_err().wrong, Wrong::LengthUnit);
        assert_eq!(read("0 #000 4", ok_color).unwrap_err().wrong, Wrong::ColorBetweenLengths);
        assert_eq!(read("0 4 #000 #fff", ok_color).unwrap_err().wrong, Wrong::TwoColors);
        assert_eq!(read("0 4 12", ok_color).unwrap_err().wrong, Wrong::NoColor);
        assert_eq!(read("0 4 12 rgba(0, 0, 0, 0.3)", ok_color).unwrap_err().wrong, Wrong::Color(()));
    }

    #[test]
    fn parts_round_trip_canonical_text() {
        let written = text(&Parsed::Shadow(Shadow { offset_x: 2.0, offset_y: -3.0, blur: 12.0, spread: -4.0, color: "#6366f159" }));
        assert_eq!(written, "2 -3 12 -4 #6366f159");
        assert_eq!(part(&written, ShadowPart::Color), Some(Written::Color(0x5963_66f1)));
        assert_eq!(part(&written, ShadowPart::OffsetX), Some(Written::Number(2.0)));
        assert_eq!(part(&written, ShadowPart::OffsetY), Some(Written::Number(-3.0)));
        assert_eq!(part(&written, ShadowPart::Blur), Some(Written::Number(12.0)));
        assert_eq!(part(&written, ShadowPart::Spread), Some(Written::Number(-4.0)));

        assert_eq!(part("none", ShadowPart::Color), Some(Written::Color(0x0000_0000)));
        assert_eq!(part("none", ShadowPart::OffsetX), Some(Written::Number(0.0)));
        assert_eq!(part("none", ShadowPart::OffsetY), Some(Written::Number(0.0)));
        assert_eq!(part("none", ShadowPart::Blur), Some(Written::Number(0.0)));
        assert_eq!(part("none", ShadowPart::Spread), Some(Written::Number(0.0)));
    }
}
