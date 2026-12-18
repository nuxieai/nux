//! CSS `filter` and `backdrop-filter` values, read into their parts
//! ([`read_filter`], [`read_backdrop_filter`]) and written back in canonical
//! CSS form ([`text_filter`], [`text_backdrop_filter`]).
//!
//! **One reading.** The compiler reads what an author wrote, resolves any
//! `drop-shadow(...)` color (hex, theme token, or `light-dark()`) for light and
//! dark schemes, and writes the filter back in canonical CSS form with `#` hex
//! colors. Static records, reactive bindings, keyframes, transitions, and
//! `primer-web-dom` CSS emission all read through this single module
//! ([`super::ValueKind::written`]).
//!
//! **What the engine draws.** A `BoxFilter` (`61006`) child under the box's
//! `LayoutComponent` carrying properties `61120..=61135`. Boxes with identity
//! filters emit zero `BoxFilter` records.

use core::ops::Range;

use super::{Written, look};

/// No filter, as CSS writes it.
pub const NONE: &str = "none";

/// Maximum Gaussian blur radius in points enforced at compile time and runtime.
pub const MAX_BLUR_PT: f64 = 64.0;

/// Which part of a `BoxFilter` (`61006`) a target writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterPart {
    Blur,
    Brightness,
    Contrast,
    Saturate,
    Grayscale,
    HueRotate,
    Sepia,
    Invert,
    DropShadowOffsetX,
    DropShadowOffsetY,
    DropShadowBlur,
    DropShadowColor,
    BackdropBlur,
    BackdropBrightness,
    BackdropContrast,
    BackdropSaturate,
}

impl FilterPart {
    /// All sixteen `BoxFilter` parts in schema property-key order (`61120..=61135`).
    pub const ALL: [FilterPart; 16] = [
        FilterPart::Blur,
        FilterPart::Brightness,
        FilterPart::Contrast,
        FilterPart::Saturate,
        FilterPart::Grayscale,
        FilterPart::HueRotate,
        FilterPart::Sepia,
        FilterPart::Invert,
        FilterPart::DropShadowOffsetX,
        FilterPart::DropShadowOffsetY,
        FilterPart::DropShadowBlur,
        FilterPart::DropShadowColor,
        FilterPart::BackdropBlur,
        FilterPart::BackdropBrightness,
        FilterPart::BackdropContrast,
        FilterPart::BackdropSaturate,
    ];
}

/// One `drop-shadow(<x> <y> [<blur>] <color>)` inside `filter`.
#[derive(Debug, Clone, PartialEq)]
pub struct DropShadow<C> {
    pub offset_x: f64,
    pub offset_y: f64,
    pub blur: f64,
    pub color: C,
}

/// Parsed CSS element `filter:` parameters.
#[derive(Debug, Clone, PartialEq)]
pub struct ElementFilter<C> {
    pub blur: f64,
    pub brightness: f64,
    pub contrast: f64,
    pub saturate: f64,
    pub grayscale: f64,
    pub hue_rotate: f64,
    pub sepia: f64,
    pub invert: f64,
    pub drop_shadow: Option<DropShadow<C>>,
}

impl<C> Default for ElementFilter<C> {
    fn default() -> Self {
        Self {
            blur: 0.0,
            brightness: 1.0,
            contrast: 1.0,
            saturate: 1.0,
            grayscale: 0.0,
            hue_rotate: 0.0,
            sepia: 0.0,
            invert: 0.0,
            drop_shadow: None,
        }
    }
}

impl<C> ElementFilter<C> {
    /// Whether every channel equals its CSS identity value (equivalent to `none`).
    pub fn is_identity(&self) -> bool {
        self.blur == 0.0
            && (self.brightness - 1.0).abs() < 1e-9
            && (self.contrast - 1.0).abs() < 1e-9
            && (self.saturate - 1.0).abs() < 1e-9
            && self.grayscale == 0.0
            && self.hue_rotate == 0.0
            && self.sepia == 0.0
            && self.invert == 0.0
            && self.drop_shadow.is_none()
    }
}

/// Parsed CSS `backdrop-filter:` parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BackdropFilter {
    pub blur: f64,
    pub brightness: f64,
    pub contrast: f64,
    pub saturate: f64,
}

impl Default for BackdropFilter {
    fn default() -> Self {
        Self {
            blur: 0.0,
            brightness: 1.0,
            contrast: 1.0,
            saturate: 1.0,
        }
    }
}

impl BackdropFilter {
    /// Whether every backdrop channel equals its CSS identity value (`none`).
    pub fn is_identity(&self) -> bool {
        self.blur == 0.0
            && (self.brightness - 1.0).abs() < 1e-9
            && (self.contrast - 1.0).abs() < 1e-9
            && (self.saturate - 1.0).abs() < 1e-9
    }
}

/// Why a filter text was refused, and where in the text.
#[derive(Debug, Clone, PartialEq)]
pub struct Problem<E> {
    pub at: Range<usize>,
    pub wrong: Wrong<E>,
}

/// Specific validation failure in a `filter` or `backdrop-filter` string.
#[derive(Debug, Clone, PartialEq)]
pub enum Wrong<E> {
    /// Empty or whitespace only.
    Empty,
    /// Unbalanced `(` or `)`.
    Unclosed,
    /// `none` combined with other functions.
    ExtraWithNone,
    /// Bare token that is not a function call `name(...)`.
    NotFunction,
    /// Function not supported in `filter:`.
    UnsupportedFunction,
    /// Function not supported in `backdrop-filter:`.
    UnsupportedBackdropFunction,
    /// Same non-composable function written more than once.
    DuplicateFunction,
    /// Wrong argument count or empty argument list for a function.
    BadArguments,
    /// Blur radius below 0.
    NegativeBlur,
    /// Blur radius exceeds `MAX_BLUR_PT` (`64`).
    BlurTooLarge,
    /// Length written with an unsupported unit (must be `px` or plain points).
    LengthUnit,
    /// Percentage/number factor is malformed or negative.
    FactorValue,
    /// Angle in `hue-rotate(...)` is malformed or missing unit (`deg`, `rad`, `turn`, `grad`).
    AngleValue,
    /// `drop-shadow(...)` has fewer than 2 lengths.
    DropShadowTooFewLengths,
    /// `drop-shadow(...)` has more than 3 lengths (CSS `drop-shadow` has no spread radius).
    DropShadowTooManyLengths,
    /// `drop-shadow(...)` has a color placed between lengths.
    DropShadowColorBetweenLengths,
    /// `drop-shadow(...)` has more than one color.
    DropShadowTwoColors,
    /// `drop-shadow(...)` is missing a color.
    DropShadowNoColor,
    /// `drop-shadow(...)` color was refused by the caller's color reader.
    Color(E),
}

type Read<T, E> = Result<T, Problem<E>>;

/// Reads a CSS element `filter:` value (`none` or space-separated filter functions).
pub fn read_filter<C, E>(
    text: &str,
    mut color: impl FnMut(&str, Range<usize>) -> Result<C, E>,
) -> Read<ElementFilter<C>, E> {
    let tokens = split_top_level(text)?;
    if let [(_, tok)] = tokens.as_slice()
        && tok.eq_ignore_ascii_case(NONE)
    {
        return Ok(ElementFilter::default());
    }
    let mut out = ElementFilter::default();
    let mut seen_blur = false;
    let mut seen_grayscale = false;
    let mut seen_sepia = false;
    let mut seen_invert = false;

    for (range, tok) in tokens {
        if tok.eq_ignore_ascii_case(NONE) {
            return Err(Problem { at: range, wrong: Wrong::ExtraWithNone });
        }
        let Some((name_range, name, arg_range, arg_text)) = split_call(text, range.clone(), tok) else {
            return Err(Problem { at: range, wrong: Wrong::NotFunction });
        };
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "blur" => {
                if seen_blur {
                    return Err(Problem { at: name_range, wrong: Wrong::DuplicateFunction });
                }
                seen_blur = true;
                out.blur = parse_blur_arg(arg_text, arg_range)?;
            }
            "brightness" => {
                let next = out.brightness * parse_nonneg_factor_arg(arg_text, arg_range.clone())?;
                if !next.is_finite() {
                    return Err(Problem { at: arg_range, wrong: Wrong::FactorValue });
                }
                out.brightness = next;
            }
            "contrast" => {
                let next = out.contrast * parse_nonneg_factor_arg(arg_text, arg_range.clone())?;
                if !next.is_finite() {
                    return Err(Problem { at: arg_range, wrong: Wrong::FactorValue });
                }
                out.contrast = next;
            }
            "saturate" => {
                let next = out.saturate * parse_nonneg_factor_arg(arg_text, arg_range.clone())?;
                if !next.is_finite() {
                    return Err(Problem { at: arg_range, wrong: Wrong::FactorValue });
                }
                out.saturate = next;
            }
            "grayscale" => {
                if seen_grayscale {
                    return Err(Problem { at: name_range, wrong: Wrong::DuplicateFunction });
                }
                seen_grayscale = true;
                out.grayscale = parse_nonneg_factor_arg(arg_text, arg_range)?.min(1.0);
            }
            "sepia" => {
                if seen_sepia {
                    return Err(Problem { at: name_range, wrong: Wrong::DuplicateFunction });
                }
                seen_sepia = true;
                out.sepia = parse_nonneg_factor_arg(arg_text, arg_range)?.min(1.0);
            }
            "invert" => {
                if seen_invert {
                    return Err(Problem { at: name_range, wrong: Wrong::DuplicateFunction });
                }
                seen_invert = true;
                out.invert = parse_nonneg_factor_arg(arg_text, arg_range)?.min(1.0);
            }
            "hue-rotate" => {
                let next = out.hue_rotate + parse_angle_arg(arg_text, arg_range.clone())?;
                if !next.is_finite() {
                    return Err(Problem { at: arg_range, wrong: Wrong::AngleValue });
                }
                out.hue_rotate = next;
            }
            "drop-shadow" => {
                if out.drop_shadow.is_some() {
                    return Err(Problem { at: name_range, wrong: Wrong::DuplicateFunction });
                }
                out.drop_shadow = Some(parse_drop_shadow_arg(arg_text, arg_range, &mut color)?);
            }
            _ => {
                return Err(Problem { at: name_range, wrong: Wrong::UnsupportedFunction });
            }
        }
    }
    Ok(out)
}

/// Reads a CSS `backdrop-filter:` value (`none` or space-separated `blur`,
/// `saturate`, `brightness`, `contrast` functions).
pub fn read_backdrop_filter<E>(text: &str) -> Read<BackdropFilter, E> {
    let tokens = split_top_level(text)?;
    if let [(_, tok)] = tokens.as_slice()
        && tok.eq_ignore_ascii_case(NONE)
    {
        return Ok(BackdropFilter::default());
    }
    let mut out = BackdropFilter::default();
    let mut seen_blur = false;

    for (range, tok) in tokens {
        if tok.eq_ignore_ascii_case(NONE) {
            return Err(Problem { at: range, wrong: Wrong::ExtraWithNone });
        }
        let Some((name_range, name, arg_range, arg_text)) = split_call(text, range.clone(), tok) else {
            return Err(Problem { at: range, wrong: Wrong::NotFunction });
        };
        let lower = name.to_ascii_lowercase();
        match lower.as_str() {
            "blur" => {
                if seen_blur {
                    return Err(Problem { at: name_range, wrong: Wrong::DuplicateFunction });
                }
                seen_blur = true;
                out.blur = parse_blur_arg(arg_text, arg_range)?;
            }
            "brightness" => {
                let next = out.brightness * parse_nonneg_factor_arg(arg_text, arg_range.clone())?;
                if !next.is_finite() {
                    return Err(Problem { at: arg_range, wrong: Wrong::FactorValue });
                }
                out.brightness = next;
            }
            "contrast" => {
                let next = out.contrast * parse_nonneg_factor_arg(arg_text, arg_range.clone())?;
                if !next.is_finite() {
                    return Err(Problem { at: arg_range, wrong: Wrong::FactorValue });
                }
                out.contrast = next;
            }
            "saturate" => {
                let next = out.saturate * parse_nonneg_factor_arg(arg_text, arg_range.clone())?;
                if !next.is_finite() {
                    return Err(Problem { at: arg_range, wrong: Wrong::FactorValue });
                }
                out.saturate = next;
            }
            _ => {
                return Err(Problem { at: name_range, wrong: Wrong::UnsupportedBackdropFunction });
            }
        }
    }
    Ok(out)
}

/// Formats an [`ElementFilter`] into canonical CSS `filter:` syntax (which is
/// also read back losslessly by [`read_filter`] and emitted directly by
/// `primer-web-dom`).
pub fn text_filter(filter: &ElementFilter<String>) -> String {
    if filter.is_identity() {
        return NONE.to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    if filter.blur > 0.0 {
        parts.push(format!("blur({}px)", number_text(filter.blur)));
    }
    if (filter.brightness - 1.0).abs() >= 1e-9 {
        parts.push(format!("brightness({})", number_text(filter.brightness)));
    }
    if (filter.contrast - 1.0).abs() >= 1e-9 {
        parts.push(format!("contrast({})", number_text(filter.contrast)));
    }
    if (filter.saturate - 1.0).abs() >= 1e-9 {
        parts.push(format!("saturate({})", number_text(filter.saturate)));
    }
    if filter.grayscale > 0.0 {
        parts.push(format!("grayscale({})", number_text(filter.grayscale)));
    }
    if filter.hue_rotate != 0.0 {
        parts.push(format!("hue-rotate({}deg)", number_text(filter.hue_rotate)));
    }
    if filter.sepia > 0.0 {
        parts.push(format!("sepia({})", number_text(filter.sepia)));
    }
    if filter.invert > 0.0 {
        parts.push(format!("invert({})", number_text(filter.invert)));
    }
    if let Some(ds) = &filter.drop_shadow {
        parts.push(format!(
            "drop-shadow({}px {}px {}px {})",
            number_text(ds.offset_x),
            number_text(ds.offset_y),
            number_text(ds.blur),
            ds.color
        ));
    }
    if parts.is_empty() { NONE.to_string() } else { parts.join(" ") }
}

/// Formats a [`BackdropFilter`] into canonical CSS `backdrop-filter:` syntax.
pub fn text_backdrop_filter(filter: &BackdropFilter) -> String {
    if filter.is_identity() {
        return NONE.to_string();
    }
    let mut parts: Vec<String> = Vec::new();
    if filter.blur > 0.0 {
        parts.push(format!("blur({}px)", number_text(filter.blur)));
    }
    if (filter.brightness - 1.0).abs() >= 1e-9 {
        parts.push(format!("brightness({})", number_text(filter.brightness)));
    }
    if (filter.contrast - 1.0).abs() >= 1e-9 {
        parts.push(format!("contrast({})", number_text(filter.contrast)));
    }
    if (filter.saturate - 1.0).abs() >= 1e-9 {
        parts.push(format!("saturate({})", number_text(filter.saturate)));
    }
    if parts.is_empty() { NONE.to_string() } else { parts.join(" ") }
}

/// Extracts one [`FilterPart`] from canonical `filter` or `backdrop-filter` text
/// as an engine [`Written`] property value (`ValueKind::Filter`).
pub fn part(written: &str, part: FilterPart) -> Option<Written> {
    match part {
        FilterPart::BackdropBlur
        | FilterPart::BackdropBrightness
        | FilterPart::BackdropContrast
        | FilterPart::BackdropSaturate => {
            let parsed = read_backdrop_filter::<()>(written).ok()?;
            Some(match part {
                FilterPart::BackdropBlur => Written::Number(look::narrow(parsed.blur.clamp(0.0, MAX_BLUR_PT), true)?),
                FilterPart::BackdropBrightness => Written::Number(look::narrow(parsed.brightness, true)?),
                FilterPart::BackdropContrast => Written::Number(look::narrow(parsed.contrast, true)?),
                FilterPart::BackdropSaturate => Written::Number(look::narrow(parsed.saturate, true)?),
                _ => return None,
            })
        }
        _ => {
            let parsed = read_filter(written, |color, _| look::color(color).ok_or(())).ok()?;
            Some(match part {
                FilterPart::Blur => Written::Number(look::narrow(parsed.blur.clamp(0.0, MAX_BLUR_PT), true)?),
                FilterPart::Brightness => Written::Number(look::narrow(parsed.brightness, true)?),
                FilterPart::Contrast => Written::Number(look::narrow(parsed.contrast, true)?),
                FilterPart::Saturate => Written::Number(look::narrow(parsed.saturate, true)?),
                FilterPart::Grayscale => Written::Number(look::narrow(parsed.grayscale.clamp(0.0, 1.0), true)?),
                FilterPart::HueRotate => Written::Number(look::narrow(parsed.hue_rotate, false)?),
                FilterPart::Sepia => Written::Number(look::narrow(parsed.sepia.clamp(0.0, 1.0), true)?),
                FilterPart::Invert => Written::Number(look::narrow(parsed.invert.clamp(0.0, 1.0), true)?),
                FilterPart::DropShadowOffsetX => {
                    let x = parsed.drop_shadow.as_ref().map_or(0.0, |s| s.offset_x);
                    Written::Number(look::narrow(x, false)?)
                }
                FilterPart::DropShadowOffsetY => {
                    let y = parsed.drop_shadow.as_ref().map_or(0.0, |s| s.offset_y);
                    Written::Number(look::narrow(y, false)?)
                }
                FilterPart::DropShadowBlur => {
                    let b = parsed.drop_shadow.as_ref().map_or(0.0, |s| s.blur.clamp(0.0, MAX_BLUR_PT));
                    Written::Number(look::narrow(b, true)?)
                }
                FilterPart::DropShadowColor => {
                    Written::Color(parsed.drop_shadow.as_ref().map_or(0x0000_0000, |s| s.color))
                }
                _ => return None,
            })
        }
    }
}

fn split_top_level<E>(text: &str) -> Read<Vec<(Range<usize>, &str)>, E> {
    let start = text.len().saturating_sub(text.trim_start().len());
    let trimmed = text.trim();
    let whole = start..start.saturating_add(trimmed.len());
    if trimmed.is_empty() {
        return Err(Problem { at: 0..text.len(), wrong: Wrong::Empty });
    }
    let mut tokens = Vec::new();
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
                    return Err(Problem { at: at..whole.end, wrong: Wrong::Unclosed });
                }
                depth = depth.saturating_sub(1);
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
        return Err(Problem { at: whole, wrong: Wrong::Unclosed });
    }
    Ok(tokens)
}

fn split_call<'a>(
    _full: &'a str,
    range: Range<usize>,
    tok: &'a str,
) -> Option<(Range<usize>, &'a str, Range<usize>, &'a str)> {
    let open = tok.find('(')?;
    if !tok.ends_with(')') || open == 0 {
        return None;
    }
    let name = tok.get(..open)?;
    if !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let arg_start = range.start.saturating_add(open).saturating_add(1);
    let arg_end = range.end.saturating_sub(1);
    let arg_text = tok.get(open.saturating_add(1)..tok.len().saturating_sub(1))?;
    Some((range.start..range.start.saturating_add(open), name, arg_start..arg_end, arg_text))
}

fn parse_single_arg<'a, E>(arg_text: &'a str, arg_range: Range<usize>) -> Read<(Range<usize>, &'a str), E> {
    let trimmed = arg_text.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) || trimmed.contains(',') {
        return Err(Problem { at: arg_range, wrong: Wrong::BadArguments });
    }
    let lead = arg_text.len().saturating_sub(arg_text.trim_start().len());
    let start = arg_range.start.saturating_add(lead);
    let end = start.saturating_add(trimmed.len());
    Ok((start..end, trimmed))
}

fn parse_blur_arg<E>(arg_text: &str, arg_range: Range<usize>) -> Read<f64, E> {
    let (range, tok) = parse_single_arg(arg_text, arg_range)?;
    let Some(val) = parse_length(tok) else {
        return Err(Problem { at: range, wrong: Wrong::LengthUnit });
    };
    if val < 0.0 {
        return Err(Problem { at: range, wrong: Wrong::NegativeBlur });
    }
    if val > MAX_BLUR_PT {
        return Err(Problem { at: range, wrong: Wrong::BlurTooLarge });
    }
    Ok(val)
}

fn parse_nonneg_factor_arg<E>(arg_text: &str, arg_range: Range<usize>) -> Read<f64, E> {
    let (range, tok) = parse_single_arg(arg_text, arg_range)?;
    let val = if let Some(num) = tok.strip_suffix('%') {
        if num.is_empty() || num.chars().any(char::is_whitespace) {
            return Err(Problem { at: range, wrong: Wrong::FactorValue });
        }
        let parsed = num.parse::<f64>().ok().filter(|v| v.is_finite());
        let Some(v) = parsed else {
            return Err(Problem { at: range, wrong: Wrong::FactorValue });
        };
        v / 100.0
    } else {
        let parsed = tok.parse::<f64>().ok().filter(|v| v.is_finite());
        let Some(v) = parsed else {
            return Err(Problem { at: range, wrong: Wrong::FactorValue });
        };
        v
    };
    if val < 0.0 {
        return Err(Problem { at: range, wrong: Wrong::FactorValue });
    }
    Ok(val)
}

fn parse_angle_arg<E>(arg_text: &str, arg_range: Range<usize>) -> Read<f64, E> {
    let (range, tok) = parse_single_arg(arg_text, arg_range)?;
    let lower = tok.to_ascii_lowercase();
    let deg = if let Some(num) = lower.strip_suffix("deg") {
        parse_finite_f64(num)
    } else if let Some(num) = lower.strip_suffix("grad") {
        parse_finite_f64(num).map(|g| g * 0.9).filter(|v| v.is_finite())
    } else if let Some(num) = lower.strip_suffix("rad") {
        parse_finite_f64(num).map(|r| r * (180.0 / core::f64::consts::PI)).filter(|v| v.is_finite())
    } else if let Some(num) = lower.strip_suffix("turn") {
        parse_finite_f64(num).map(|t| t * 360.0).filter(|v| v.is_finite())
    } else {
        // CSS allows unitless `0` for `<angle>`.
        parse_finite_f64(&lower).filter(|v| *v == 0.0)
    };
    let Some(val) = deg else {
        return Err(Problem { at: range, wrong: Wrong::AngleValue });
    };
    Ok(val)
}

fn parse_drop_shadow_arg<C, E>(
    arg_text: &str,
    arg_range: Range<usize>,
    color: &mut impl FnMut(&str, Range<usize>) -> Result<C, E>,
) -> Read<DropShadow<C>, E> {
    let sub_tokens = split_top_level(arg_text).map_err(|p| Problem {
        at: arg_range.start.saturating_add(p.at.start)..arg_range.start.saturating_add(p.at.end),
        wrong: p.wrong,
    })?;
    let mut lengths: Vec<(Range<usize>, f64)> = Vec::new();
    let mut parsed_color: Option<(Range<usize>, C)> = None;
    let mut color_after_lengths = false;

    for (rel_range, tok) in sub_tokens {
        let range = arg_range.start.saturating_add(rel_range.start)..arg_range.start.saturating_add(rel_range.end);
        if is_numeric_start(tok) {
            if color_after_lengths {
                if let Some((color_at, _)) = &parsed_color {
                    return Err(Problem { at: color_at.clone(), wrong: Wrong::DropShadowColorBetweenLengths });
                }
            }
            let Some(val) = parse_length(tok) else {
                return Err(Problem { at: range, wrong: Wrong::LengthUnit });
            };
            lengths.push((range, val));
        } else {
            if parsed_color.is_some() {
                return Err(Problem { at: range, wrong: Wrong::DropShadowTwoColors });
            }
            let read_color = match color(tok, range.clone()) {
                Ok(c) => c,
                Err(e) => return Err(Problem { at: range, wrong: Wrong::Color(e) }),
            };
            if !lengths.is_empty() {
                color_after_lengths = true;
            }
            parsed_color = Some((range, read_color));
        }
    }

    let [(_, offset_x), (_, offset_y), rest @ ..] = lengths.as_slice() else {
        return Err(Problem { at: arg_range, wrong: Wrong::DropShadowTooFewLengths });
    };
    if let Some((fourth_at, _)) = rest.get(1) {
        return Err(Problem { at: fourth_at.clone(), wrong: Wrong::DropShadowTooManyLengths });
    }
    let blur = match rest.first() {
        Some((blur_at, b)) if *b < 0.0 => {
            return Err(Problem { at: blur_at.clone(), wrong: Wrong::NegativeBlur });
        }
        Some((blur_at, b)) if *b > MAX_BLUR_PT => {
            return Err(Problem { at: blur_at.clone(), wrong: Wrong::BlurTooLarge });
        }
        Some((_, b)) => *b,
        None => 0.0,
    };
    let Some((_, color_val)) = parsed_color else {
        return Err(Problem { at: arg_range, wrong: Wrong::DropShadowNoColor });
    };
    Ok(DropShadow { offset_x: *offset_x, offset_y: *offset_y, blur, color: color_val })
}

fn is_numeric_start(tok: &str) -> bool {
    if tok.starts_with("--") {
        return false;
    }
    tok.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '-' | '+' | '.'))
}

fn parse_finite_f64(text: &str) -> Option<f64> {
    if text.is_empty() || text.chars().any(char::is_whitespace) {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_length(tok: &str) -> Option<f64> {
    let number = tok.strip_suffix("px").or_else(|| tok.strip_suffix("PX")).unwrap_or(tok);
    parse_finite_f64(number)
}

fn number_text(value: f64) -> String {
    let value = if value == 0.0 { 0.0 } else { value };
    format!("{value}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_element_filter_and_extracts_all_parts() {
        let parsed = read_filter(
            "blur(12px) brightness(110%) contrast(1.05) saturate(180%) grayscale(25%) hue-rotate(45deg) sepia(0.1) invert(0.2) drop-shadow(0 8px 16px #00000040)",
            |c, _| Ok::<_, ()>(c.to_string()),
        )
        .unwrap();
        let canonical = text_filter(&parsed);
        assert_eq!(
            canonical,
            "blur(12px) brightness(1.1) contrast(1.05) saturate(1.8) grayscale(0.25) hue-rotate(45deg) sepia(0.1) invert(0.2) drop-shadow(0px 8px 16px #00000040)"
        );
        assert_eq!(part(&canonical, FilterPart::Blur), Some(Written::Number(12.0)));
        assert_eq!(part(&canonical, FilterPart::Brightness), Some(Written::Number(1.1)));
        assert_eq!(part(&canonical, FilterPart::Contrast), Some(Written::Number(1.05)));
        assert_eq!(part(&canonical, FilterPart::Saturate), Some(Written::Number(1.8)));
        assert_eq!(part(&canonical, FilterPart::Grayscale), Some(Written::Number(0.25)));
        assert_eq!(part(&canonical, FilterPart::HueRotate), Some(Written::Number(45.0)));
        assert_eq!(part(&canonical, FilterPart::Sepia), Some(Written::Number(0.1)));
        assert_eq!(part(&canonical, FilterPart::Invert), Some(Written::Number(0.2)));
        assert_eq!(part(&canonical, FilterPart::DropShadowOffsetX), Some(Written::Number(0.0)));
        assert_eq!(part(&canonical, FilterPart::DropShadowOffsetY), Some(Written::Number(8.0)));
        assert_eq!(part(&canonical, FilterPart::DropShadowBlur), Some(Written::Number(16.0)));
        assert_eq!(part(&canonical, FilterPart::DropShadowColor), Some(Written::Color(0x4000_0000)));
    }

    #[test]
    fn round_trips_backdrop_filter_and_enforces_constraints() {
        let parsed = read_backdrop_filter::<()>("blur(20px) saturate(180%) brightness(1.05) contrast(95%)").unwrap();
        let canonical = text_backdrop_filter(&parsed);
        assert_eq!(canonical, "blur(20px) brightness(1.05) contrast(0.95) saturate(1.8)");
        assert_eq!(part(&canonical, FilterPart::BackdropBlur), Some(Written::Number(20.0)));
        assert_eq!(part(&canonical, FilterPart::BackdropBrightness), Some(Written::Number(1.05)));
        assert_eq!(part(&canonical, FilterPart::BackdropContrast), Some(Written::Number(0.95)));
        assert_eq!(part(&canonical, FilterPart::BackdropSaturate), Some(Written::Number(1.8)));

        assert_eq!(read_backdrop_filter::<()>("blur(65px)").unwrap_err().wrong, Wrong::BlurTooLarge);
        assert_eq!(read_backdrop_filter::<()>("grayscale(1)").unwrap_err().wrong, Wrong::UnsupportedBackdropFunction);
        assert_eq!(read_filter::<String, ()>("url(#f)", |c, _| Ok(c.to_string())).unwrap_err().wrong, Wrong::UnsupportedFunction);
        assert_eq!(
            read_filter::<String, ()>("hue-rotate(100grad)", |c, _| Ok(c.to_string())).unwrap().hue_rotate,
            90.0
        );
        assert_eq!(
            read_filter::<String, ()>("brightness(1e180) brightness(1e180)", |c, _| Ok(c.to_string())).unwrap_err().wrong,
            Wrong::FactorValue
        );
        assert_eq!(part("none", FilterPart::BackdropBlur), Some(Written::Number(0.0)));
        assert_eq!(part("none", FilterPart::BackdropSaturate), Some(Written::Number(1.0)));
    }
}
