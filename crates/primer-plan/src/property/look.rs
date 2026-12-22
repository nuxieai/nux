//! The engine's values the one conversion writes ([`super::ValueKind::written`]):
//! the numbers of the engine's enums a property takes, a color, a part of a
//! length and a weight as the engine holds them, and the face of a font
//! that draws a weight and slant ([`nearest`]). The compiler writes values
//! written out with these, and a host's driver the machine's writes, so
//! the two land as the same property value.

use crate::Value;

use super::{Keywords, Measure};
use super::words;

/// `display` of a layout record (`LayoutCssStyle`): 0 block, 1 flex,
/// 3 none, 4 flow-root.
pub const DISPLAY_BLOCK: u32 = 0;
pub const DISPLAY_FLEX: u32 = 1;
pub const DISPLAY_NONE: u32 = 3;
/// A block that holds its children's margins inside it without clipping
/// what overflows: a scroll's content box.
pub const DISPLAY_FLOW_ROOT: u32 = 4;

/// `flexDirection`: 0 row, 1 row-reverse, 2 column, 3 column-reverse.
const DIRECTIONS: &[(&str, u32)] = &[("row", 0), ("row-reverse", 1), ("column", 2), ("column-reverse", 3)];
/// `justifyContent`: 0 normal, 3 flex-start, 4 flex-end, 5 center,
/// 7 space-between, 8 space-evenly, 9 space-around.
const JUSTIFY: &[(&str, u32)] =
    &[("normal", 0), ("flex-start", 3), ("flex-end", 4), ("center", 5), ("space-between", 7), ("space-evenly", 8), ("space-around", 9)];
/// `alignItems`: 0 normal, 4 flex-start, 5 flex-end, 8 center,
/// 9 baseline, 10 stretch.
const ALIGN: &[(&str, u32)] = &[("normal", 0), ("flex-start", 4), ("flex-end", 5), ("center", 8), ("baseline", 9), ("stretch", 10)];
/// `alignSelf`: 0 auto, 4 flex-start, 5 flex-end, 8 center, 9 baseline,
/// 10 stretch.
const ALIGN_SELF: &[(&str, u32)] = &[("auto", 0), ("flex-start", 4), ("flex-end", 5), ("center", 8), ("baseline", 9), ("stretch", 10)];
/// A text's `alignValue`: 0 left, 1 right, 2 center.
const TEXT_ALIGN: &[(&str, u32)] = &[("left", 0), ("right", 1), ("center", 2)];
/// `visibility` of a layout record (`LayoutCssStyle`): 0 visible,
/// 1 hidden.
const VISIBILITY: &[(&str, u32)] = &[("visible", VISIBLE), ("hidden", HIDDEN)];
/// `visibility` 0: drawn, tapped and read.
pub const VISIBLE: u32 = 0;
/// `visibility` 1: the element keeps its place and is not drawn, tapped
/// or read.
pub const HIDDEN: u32 = 1;
/// A border's `style` (`BoxBorder.style`): 0 solid, 1 dashed, 2 dotted.
/// `none` maps to 0 because its side's border width is held at 0.
const BORDER_STYLE: &[(&str, u32)] = &[("solid", 0), ("dashed", 1), ("dotted", 2), ("none", 0)];
/// `overflowX` and `overflowY` of a layout record (`LayoutCssStyle`):
/// 0 visible, 1 clip, 2 hidden, 3 scroll, 4 auto.
const OVERFLOW: &[(&str, u32)] = &[("visible", 0), ("clip", 1), ("hidden", 2), ("scroll", 3), ("auto", 4)];
/// A text's decoration `line` (`TextStyleDecoration.line`): 0 none,
/// 1 underline, 2 line-through.
const TEXT_DECORATION: &[(&str, u32)] = &[("none", 0), ("underline", 1), ("line-through", 2)];
/// A text's `overflowValue` (`Text.overflowValue`): `clip` leaves text overflow
/// at 0 (visible, so the box's `overflow` decides clipping), and `ellipsis` is 3.
const TEXT_OVERFLOW: &[(&str, u32)] = &[("clip", 0), ("ellipsis", 3)];
/// A text's `wrapValue` (`Text.wrapValue`): 0 wrap (`normal`), 1 noWrap (`nowrap`).
const WHITE_SPACE_WRAP: &[(&str, u32)] = &[("normal", 0), ("nowrap", 1)];
/// A text's CSS `whiteSpace` (`TextStyleCssText.whiteSpace`): 0 normal, 4 nowrap.
const WHITE_SPACE: &[(&str, u32)] = &[("normal", 0), ("nowrap", 4)];
/// `textTransform` of a CSS text style (`TextStyleCssText`): 0 none,
/// 1 uppercase, 2 lowercase, 3 capitalize.
const TEXT_TRANSFORM: &[(&str, u32)] = &[("none", 0), ("uppercase", 1), ("lowercase", 2), ("capitalize", 3)];
/// The weights a face's `wght` axis takes, as CSS has them.
pub(crate) const WEIGHTS: (f64, f64) = (1.0, 1000.0);
/// The playback rate bounds a `video`'s `playback-rate=` takes (0.25x..=4.0x).
pub const PLAYBACK_RATE_MIN: f64 = 0.25;
pub const PLAYBACK_RATE_MAX: f64 = 4.0;
/// `Video.audioPolicy` (`60010`) values for Nux's `audio=` attribute:
/// `"ambient"` mixes and obeys the hardware silent switch (`0`, default),
/// `"duck"` ducks (`2`), `"exclusive"` interrupts (`3`) (`1` is legacy `mix`).
pub const AUDIO_POLICY_AMBIENT: u32 = 0;
pub const AUDIO_POLICY_DUCK: u32 = 2;
pub const AUDIO_POLICY_EXCLUSIVE: u32 = 3;
/// A `lineHeight` of -1: the face's own line height, CSS's `normal`.
const LINE_HEIGHT_NORMAL: f32 = -1.0;
/// A flex basis's kind: 0 auto, 7 a percent (CSS's `flex: 1` is a basis
/// of 0%).
const BASIS_AUTO: u32 = 0;
const BASIS_PERCENT: u32 = 7;
/// A width's or height's kind: 0 auto, 1 points, 3 `max-content`, 7 a
/// percent.
const SIZE_AUTO: u32 = 0;
pub const SIZE_POINTS: u32 = 1;
pub const SIZE_MAX_CONTENT: u32 = 3;
pub const SIZE_PERCENT: u32 = 7;
/// A limit's kind, `min-*` or `max-*`: 0 none, 1 points, 2 a percent.
const LIMIT_NONE: u32 = 0;
pub const LIMIT_POINTS: u32 = 1;
const LIMIT_PERCENT: u32 = 2;
/// An inset's kind, a pin's: 0 auto, 1 a length, points or a percent.
const INSET_AUTO: u32 = 0;
pub const INSET_LENGTH: u32 = 1;

impl Keywords {
    fn table(self) -> &'static [(&'static str, u32)] {
        match self {
            Keywords::Direction => DIRECTIONS,
            Keywords::Justify => JUSTIFY,
            Keywords::Align => ALIGN,
            Keywords::AlignSelf => ALIGN_SELF,
            Keywords::TextAlign => TEXT_ALIGN,
            Keywords::Visibility => VISIBILITY,
            Keywords::BorderStyle => BORDER_STYLE,
            Keywords::Overflow => OVERFLOW,
            Keywords::TextDecoration => TEXT_DECORATION,
            Keywords::TextOverflow => TEXT_OVERFLOW,
            Keywords::WhiteSpaceWrap => WHITE_SPACE_WRAP,
            Keywords::WhiteSpace => WHITE_SPACE,
            Keywords::TextTransform => TEXT_TRANSFORM,
        }
    }

    /// The engine's value for `word`.
    pub fn value(self, word: &str) -> Option<u32> {
        self.table().iter().find(|(known, _)| *known == word).map(|(_, value)| *value)
    }
}

/// A color as written, `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`, as the
/// engine holds it: 0xAARRGGBB.
pub fn color(written: &str) -> Option<u32> {
    let digits = written.strip_prefix('#')?;
    if digits.len() > 8 {
        return None;
    }
    let nibbles: Vec<u8> = digits.chars().map(|c| c.to_digit(16).and_then(|n| u8::try_from(n).ok())).collect::<Option<_>>()?;
    // A short form repeats each digit: `f` is `ff`.
    let channel = |high: u8, low: u8| high.saturating_mul(16).saturating_add(low);
    let channels: Vec<u8> = match nibbles.len() {
        3 | 4 => nibbles.iter().map(|n| channel(*n, *n)).collect(),
        6 | 8 => nibbles.chunks(2).map(|pair| pair.iter().fold(0, |sum, n| channel(sum, *n))).collect(),
        _ => return None,
    };
    let (red, green, blue, alpha) = match channels.as_slice() {
        [red, green, blue] => (*red, *green, *blue, u8::MAX),
        [red, green, blue, alpha] => (*red, *green, *blue, *alpha),
        _ => return None,
    };
    Some(u32::from_be_bytes([alpha, red, green, blue]))
}

/// One part of a length as written: points, a percent, or a word
/// (`auto`).
#[derive(Debug, Clone, Copy, PartialEq)]
enum Written<'t> {
    Points(f64),
    Percent(f64),
    Word(&'t str),
}

/// The part of `text`, one to four lengths, that `side` reads (0 top,
/// 1 right, 2 bottom, 3 left), as CSS reads one to four sides: one part
/// is every side's, two are the top and bottom's then the sides', three
/// are the top's, the sides' and the bottom's. More than four is none.
fn part(text: &str, side: u8) -> Option<Written<'_>> {
    let mut parts = text.split_whitespace();
    let mut first = [None; 4];
    let mut count = 0usize;
    for slot in &mut first {
        *slot = parts.next();
        count = count.saturating_add(usize::from(slot.is_some()));
    }
    if parts.next().is_some() {
        return None;
    }
    let part = first.get(words::side_of(count, side)?).copied().flatten()?;
    Some(match part.strip_suffix(words::PERCENT) {
        Some(number) => Written::Percent(number.parse().ok().filter(|n: &f64| n.is_finite())?),
        None => match part.parse::<f64>() {
            Ok(number) if number.is_finite() => Written::Points(number),
            _ => Written::Word(part),
        },
    })
}

/// A number as the engine holds it, at least 0 when `floor`, held to an
/// `f32`: a number past what one holds, infinite ones included, is the
/// largest of its sign, as one written out is. `None` only for a value
/// that is no number, `NaN`.
pub fn narrow(number: f64, floor: bool) -> Option<f32> {
    let number = if floor { number.max(0.0) } else { number };
    if number.is_nan() {
        return None;
    }
    // The same clamp as `rive_compiler_svg::held_f32`: f32's own range.
    Some(number.clamp(f64::from(f32::MIN), f64::from(f32::MAX)) as f32)
}

/// `font-weight`'s value as the `wght` axis holds it: a number from 1 to
/// 1000, or one of its words.
pub fn weight(value: &Value) -> Option<f32> {
    narrow(weight_written(value)?, false)
}

/// `font-weight`'s value as it is written, a number from 1 to 1000 or one
/// of its words, before the axis narrows it: what a face is chosen by, so
/// a weight worked out as the view runs picks the file the same weight
/// written out picks.
pub fn weight_written(value: &Value) -> Option<f64> {
    let number = match value {
        Value::Number(number) => number.get(),
        Value::Text(text) => match words::WEIGHT_WORDS.iter().find(|(word, _)| *word == text) {
            Some((_, weight)) => *weight,
            None => text.parse().ok()?,
        },
        _ => return None,
    };
    let number = number.clamp(WEIGHTS.0, WEIGHTS.1);
    number.is_finite().then_some(number)
}

/// `line-height`'s value: points, at least 0, or `normal`.
pub fn line_height(value: &Value) -> Option<f32> {
    match value {
        Value::Number(number) => narrow(number.get(), true),
        Value::Text(text) if text == "normal" => Some(LINE_HEIGHT_NORMAL),
        Value::Text(text) => narrow(text.parse().ok()?, true),
        _ => None,
    }
}

/// A width's or height's kind: auto, points or a percent.
pub fn size_kind(value: &Value) -> Option<u32> {
    match value {
        Value::Number(_) => Some(SIZE_POINTS),
        Value::Text(text) => match part(text, 0)? {
            Written::Points(_) => Some(SIZE_POINTS),
            Written::Percent(_) => Some(SIZE_PERCENT),
            Written::Word("auto") => Some(SIZE_AUTO),
            Written::Word(_) => None,
        },
        _ => None,
    }
}

/// A limit's kind: points, a percent, or `auto`, none.
pub fn limit_kind(value: &Value) -> Option<u32> {
    match value {
        Value::Number(_) => Some(LIMIT_POINTS),
        Value::Text(text) => match part(text, 0)? {
            Written::Points(_) => Some(LIMIT_POINTS),
            Written::Percent(_) => Some(LIMIT_PERCENT),
            Written::Word("auto" | "none") => Some(LIMIT_NONE),
            Written::Word(_) => None,
        },
        _ => None,
    }
}

/// A pin's kind: a length, points or a percent, or `auto`, at no edge.
pub fn inset_kind(value: &Value) -> Option<u32> {
    match value {
        Value::Number(_) => Some(INSET_LENGTH),
        Value::Text(text) => match part(text, 0)? {
            Written::Points(_) | Written::Percent(_) => Some(INSET_LENGTH),
            Written::Word("auto") => Some(INSET_AUTO),
            Written::Word(_) => None,
        },
        _ => None,
    }
}

/// `flex`'s share: a number, at least 0, or `auto`, which grows by none.
pub fn share(value: &Value) -> Option<f32> {
    match value {
        Value::Number(number) => narrow(number.get(), true),
        Value::Text(text) if text == "auto" => Some(0.0),
        Value::Text(text) => narrow(text.parse().ok()?, true),
        _ => None,
    }
}

/// `flex`'s basis: a share starts from 0%, `auto` from its content.
pub fn basis_kind(value: &Value) -> Option<u32> {
    match value {
        Value::Number(_) => Some(BASIS_PERCENT),
        Value::Text(text) if text == "auto" => Some(BASIS_AUTO),
        Value::Text(text) => text.parse::<f64>().ok().map(|_| BASIS_PERCENT),
        _ => None,
    }
}

/// The points of a length, by `measure`: a number is points, and a part
/// written as a percent or a word holds none.
pub fn length_points(value: &Value, measure: Measure) -> Option<f32> {
    match value {
        Value::Number(number) => narrow(number.get(), measure.floor),
        Value::Text(text) => match part(text, measure.side)? {
            Written::Points(number) => narrow(number, measure.floor),
            Written::Percent(_) | Written::Word(_) => Some(0.0),
        },
        _ => None,
    }
}

/// The percent of a length, by `measure`: only a part written as a
/// percent holds one.
pub fn length_percent(value: &Value, measure: Measure) -> Option<f32> {
    match value {
        Value::Number(_) => Some(0.0),
        Value::Text(text) => match part(text, measure.side)? {
            Written::Percent(number) => narrow(number, measure.floor),
            Written::Points(_) | Written::Word(_) => Some(0.0),
        },
        _ => None,
    }
}

/// A file of a font as a face is matched to it ([`nearest`]): the weights
/// it draws, the lightest first, and whether it draws italic text.
pub trait Weighed {
    fn weights(&self) -> (f64, f64);
    fn italic(&self) -> bool;
}

/// The weight CSS calls `500`, up to which a weight from 400 looks
/// heavier first ([`nearest`]).
const MEDIUM_WEIGHT: f64 = 500.0;

/// The face of `faces`, the upright ones first and then the italic ones,
/// each lightest first and no two of a slant sharing a weight, that draws
/// `weight` at the slant `italic`, as CSS matches a face: the slant first,
/// then the weight among the faces of that slant ([`by_weight`]). A slant
/// with no face of its own draws in the nearest face of the other: italic
/// asked of a font with no italic file draws upright, never slanted by
/// the phone.
pub fn nearest<F: Weighed>(faces: &[F], weight: f64, italic: bool) -> Option<usize> {
    let (start, drawn) = drawn_slant(faces, italic)?;
    by_weight(drawn, weight).map(|at| start.saturating_add(at))
}

/// The faces of `faces`, ordered as [`nearest`] takes them, that a text
/// at the slant `italic` draws in, and the position of the first: those
/// of its slant, or the other's where it has none.
pub fn drawn_slant<F: Weighed>(faces: &[F], italic: bool) -> Option<(usize, &[F])> {
    let split = faces.iter().position(Weighed::italic).unwrap_or(faces.len());
    let (upright, slanted) = (faces.get(..split)?, faces.get(split..)?);
    Some(match (italic, upright.is_empty(), slanted.is_empty()) {
        (true, _, false) | (false, true, _) => (split, slanted),
        _ => (0, upright),
    })
}

/// The face of `faces`, of one slant, the lightest first and no two
/// sharing a weight, that draws `weight`, as CSS matches a face to a
/// weight: one whose weights hold it; else, for a weight from 400 to 500,
/// the lightest heavier up to 500, then the heaviest lighter, then the
/// lightest heavier; below 400, the heaviest lighter, then the lightest
/// heavier; above 500, the lightest heavier, then the heaviest lighter.
fn by_weight<F: Weighed>(faces: &[F], weight: f64) -> Option<usize> {
    if let Some(holds) = faces.iter().position(|face| face.weights().0 <= weight && weight <= face.weights().1) {
        return Some(holds);
    }
    let lighter = faces.iter().rposition(|face| face.weights().1 < weight);
    let heavier = faces.iter().position(|face| face.weights().0 > weight);
    if (words::NORMAL_WEIGHT..=MEDIUM_WEIGHT).contains(&weight) {
        let up_to_medium = heavier.filter(|&heavier| faces.get(heavier).is_some_and(|face| face.weights().0 <= MEDIUM_WEIGHT));
        return up_to_medium.or(lighter).or(heavier);
    }
    if weight < words::NORMAL_WEIGHT { lighter.or(heavier) } else { heavier.or(lighter) }
}

/// An `input`'s focus flags: focus, touch and traverse, or with `disabled`
/// no focus.
pub fn focus_flags(disabled: bool) -> u32 {
    if disabled { FOCUS_FLAGS & !CAN_FOCUS } else { FOCUS_FLAGS }
}

/// A `FocusData`'s flags as the engine starts them: it can take focus, be
/// touched and be reached in order.
const FOCUS_FLAGS: u32 = 7;
/// The flag of [`FOCUS_FLAGS`] that lets it take focus.
const CAN_FOCUS: u32 = 1;

/// `color` with its alpha at a third, as a text input Rive's editor makes
/// draws its selection in its text's black at `0x55`. An `input`'s
/// placeholder with no `::placeholder` draws in its text's color so too.
pub fn faded(color: u32) -> u32 {
    let alpha = color >> 24;
    let third = (alpha * SELECTION_ALPHA + 127) / 255;
    (third << 24) | (color & 0x00FF_FFFF)
}

/// An `input`'s selection's alpha over an opaque text color: a third.
const SELECTION_ALPHA: u32 = 0x55;

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::panic)]
    use super::*;

    #[test]
    fn colors_read_as_the_engine_holds_them() {
        assert_eq!(color("#0d1214"), Some(0xff0d_1214));
        assert_eq!(color("#fff"), Some(0xffff_ffff));
        assert_eq!(color("#1234"), Some(0x4411_2233));
        assert_eq!(color("#11223380"), Some(0x8011_2233));
        assert_eq!(color("#12345"), None);
        assert_eq!(color("0d1214"), None);
    }

    /// A side reads its part of one to four as CSS does.
    #[test]
    fn a_side_reads_its_part_as_css_does() {
        fn sides(text: &str) -> [Option<Written<'_>>; 4] {
            [0, 1, 2, 3].map(|side| part(text, side))
        }
        let p = Written::Points;
        assert_eq!(sides("4"), [Some(p(4.0)); 4]);
        assert_eq!(sides("4 8"), [Some(p(4.0)), Some(p(8.0)), Some(p(4.0)), Some(p(8.0))]);
        assert_eq!(sides("64 24 34"), [Some(p(64.0)), Some(p(24.0)), Some(p(34.0)), Some(p(24.0))]);
        assert_eq!(sides("1 2 3 4"), [Some(p(1.0)), Some(p(2.0)), Some(p(3.0)), Some(p(4.0))]);
        assert_eq!(part("10% auto", 1), Some(Written::Word("auto")));
        assert_eq!(part("10% auto", 2), Some(Written::Percent(10.0)));
        assert_eq!(part("1 2 3 4 5", 0), None);
        assert_eq!(part("", 0), None);
    }

    /// A number past what an `f32` holds, infinite or not, is held to the
    /// largest of its sign, a size to at least 0; one too near 0 is 0; a
    /// value that is no number has none.
    ///
    /// Oracle: the language's rule that values past a kept limit are
    /// held, never refused, and IEEE 754's largest finite `f32`.
    #[test]
    fn a_number_past_an_f32_is_held() {
        assert_eq!(narrow(1e39, false), Some(f32::MAX));
        assert_eq!(narrow(-1e39, false), Some(f32::MIN));
        assert_eq!(narrow(f64::MAX, false), Some(f32::MAX));
        assert_eq!(narrow(f64::INFINITY, false), Some(f32::MAX));
        assert_eq!(narrow(f64::NEG_INFINITY, false), Some(f32::MIN));
        assert_eq!(narrow(1e39, true), Some(f32::MAX));
        assert_eq!(narrow(-1e39, true), Some(0.0), "a size below 0 is 0");
        assert_eq!(narrow(1e-60, false), Some(0.0));
        assert_eq!(narrow(1.5, false), Some(1.5));
        assert_eq!(narrow(f64::NAN, false), None);
    }
}
