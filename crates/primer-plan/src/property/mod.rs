//! The one conversion of a language value into an engine property's value
//! ([`ValueKind::written`]): the kind of value a property holds, and the
//! engine's values it writes ([`look`], [`semantics`]) with the words of
//! the language they read ([`words`]). The compiler writes values written
//! out into the records with it, and a host's driver carries a machine's
//! writes with it, so the two land as the same property value.

use crate::Value;

pub mod app_keys;
pub mod filter;
pub mod gradient;
pub mod look;
pub mod semantics;
pub mod shadow;
pub mod words;

pub use filter::FilterPart;
pub use shadow::ShadowPart;

/// The kind of value a property holds, as the engine's setters take it,
/// and the part of a language value it reads ([`ValueKind::written`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueKind {
    /// A number of any sign (`letter-spacing`).
    Number,
    /// A number at least 0: a value below is 0, as CSS holds a size.
    Size,
    /// A number from 0 to 1: a value below is 0 and one above is 1, as
    /// CSS holds an `opacity`.
    Fraction,
    Unsigned,
    Bool,
    Color,
    /// A color at a third of its own alpha: an `input`'s selection, drawn
    /// in its text's color.
    Faded,
    Text,
    /// A text's role from the words it is read as: a text while they are
    /// not empty, no role while they are, so it is not read
    /// ([`semantics`]).
    TextRole,
    /// A record's role from a `role=` the machine works out, as the
    /// engine's role ([`semantics::role`]).
    Role,
    /// The traits of the record of a `role=` the machine works out: a
    /// button's, which reads its disabled state, while it is `button`, and
    /// none while it is not.
    Enablable,
    /// A radio's check state from its `checked=`: the engine holds it as a
    /// number of its own, 1 checked and 0 not ([`semantics`]).
    CheckState,
    /// An `input`'s focus flags from whether its focus is refused, while
    /// the host places the platform's controls or while it is disabled:
    /// while it is, the field takes no focus, so no typing.
    FocusFlags,
    /// A box's opacity from whether the host places the platform's own
    /// control over it: 0 while it does, so nothing inside draws, and 1
    /// while it does not.
    PlatformOpacity,
    /// A layout record's `display` from whether the host places the
    /// platform's own control over it: none while it does, and flex, as the
    /// record is written, while it does not.
    PlatformDisplay,
    /// A face's `wght`: a number from 1 to 1000, or `normal` or `bold`.
    Weight,
    /// A line height: points, at least 0, or `normal`.
    LineHeight,
    /// A flex share: a number at least 0, or `auto`.
    Share,
    /// A width's or height's kind: auto, points or a percent.
    SizeKind,
    /// A flex basis's kind: auto, or a share's 0%.
    BasisKind,
    /// `flex`'s shrink: 1, for a share and for `auto`.
    FlexShrink,
    /// `flex`'s basis length, in points or in percent: 0, for a share
    /// (from 0%) and for `auto` (whose kind reads none).
    FlexBasisLength,
    /// A limit's kind, `min-*` or `max-*`: none, points or a percent.
    LimitKind,
    /// A pin's kind: at no edge, or a length.
    InsetKind,
    /// The points of a length, of one to four.
    Points(Measure),
    /// The percent of a length, of one to four.
    Percent(Measure),
    /// One of a property's words, as the engine's enum value.
    Keyword(Keywords),
    /// A text's face, by the weight and slant the machine writes: the font
    /// asset name in the string pool from [`crate::Tables::face_asset`].
    Face(u32),
    /// The color of one stop a gradient behind a box draws, read from the
    /// gradient as the compiler writes it ([`gradient::text`]): the
    /// stop's place among those the engine draws ([`gradient::drawn`]),
    /// and whether it is the color of the band after it or of the band
    /// before it.
    GradientStop { stop: u32, after: bool },
    /// One part of a `box-shadow` under a box, read from the shadow text
    /// ([`shadow::read`]).
    Shadow(ShadowPart),
    /// One part of a CSS `filter` or `backdrop-filter` (`BoxFilter` `61006`),
    /// read from canonical CSS filter text ([`filter::part`]).
    Filter(FilterPart),
    /// A runtime image asset name bound directly to `Image.assetId` (or
    /// `Video.posterAssetId`) on the command route: the text value itself
    /// becomes `CommandValue::Asset(name)` (including `""` to clear).
    ImageAsset,
    /// A runtime video asset name bound directly to `Video.assetId` on the
    /// command route: the text value itself becomes `CommandValue::Asset(name)`
    /// (including `""` to render empty without faulting).
    VideoAsset,
    /// A `video`'s playback rate in `0.25..=4.0`: values outside are clamped
    /// into `[0.25, 4.0]`.
    PlaybackRate,
    /// A `shared-element=` text key hashed to a deterministic non-zero `u32`
    /// `LayoutCssStyle::flightKey` (`0` for empty string `""`).
    FlightKey,
}

/// Deterministic FNV-1a 32-bit hash of a `shared-element=` key into a `u32`
/// `LayoutCssStyle::flightKey` (`0` for empty string `""`, guaranteed nonzero
/// otherwise).
pub fn flight_key_hash(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let mut hash: u32 = 2166136261;
    for byte in text.as_bytes() {
        hash ^= u32::from(*byte);
        hash = hash.wrapping_mul(16777619);
    }
    if hash == 0 { 1 } else { hash }
}

/// Which part of a length a property reads, and whether it is at least 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Measure {
    /// The side whose part it reads, of one to four: 0 top, 1 right,
    /// 2 bottom, 3 left. One part is every side's.
    pub side: u8,
    /// At least 0: a value below is 0.
    pub floor: bool,
}

/// The words of a property that takes words.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keywords {
    /// `flex-direction`.
    Direction,
    /// `justify-content`.
    Justify,
    /// `align-items`.
    Align,
    /// `align-self`.
    AlignSelf,
    /// `text-align`.
    TextAlign,
    /// `visibility`.
    Visibility,
    /// `border-style` and each side's `border-*-style`.
    BorderStyle,
    /// `overflow`.
    Overflow,
    /// `text-decoration`.
    TextDecoration,
    /// `text-overflow` (`Text.overflowValue`): `clip` 0 visible, `ellipsis` 3.
    TextOverflow,
    /// `white-space` wrapping (`Text.wrapValue`): 0 wrap, 1 noWrap.
    WhiteSpaceWrap,
    /// `white-space` collapsing (`TextStyleCssText.whiteSpace`): 0 normal, 4 nowrap.
    WhiteSpace,
    /// `text-transform`.
    TextTransform,
}

/// A value as the engine's setter of its kind takes it.
#[derive(Debug, Clone, PartialEq)]
pub enum Written {
    Number(f32),
    Unsigned(u32),
    Bool(bool),
    /// 0xAARRGGBB.
    Color(u32),
    Text(String),
}

impl ValueKind {
    /// The least and the greatest number a property of this kind holds,
    /// each `None` where it has none: the bounds [`ValueKind::written`]
    /// holds a number written to it at, as CSS holds the value a property
    /// takes. A size, a share and a length that is at least 0 start at 0,
    /// a fraction runs from 0 to 1, and a weight from 1 to 1000. A number
    /// of any sign has none, as has every kind that holds no plain number:
    /// a color, whose channels the engine holds, and a line height, whose
    /// `normal` is a number below 0.
    pub fn range(self) -> (Option<f64>, Option<f64>) {
        match self {
            ValueKind::Size
            | ValueKind::Share
            | ValueKind::Shadow(ShadowPart::Blur)
            | ValueKind::Filter(
                FilterPart::Brightness
                | FilterPart::Contrast
                | FilterPart::Saturate
                | FilterPart::BackdropBrightness
                | FilterPart::BackdropContrast
                | FilterPart::BackdropSaturate,
            ) => (Some(0.0), None),
            ValueKind::Filter(FilterPart::Blur | FilterPart::DropShadowBlur | FilterPart::BackdropBlur) => {
                (Some(0.0), Some(filter::MAX_BLUR_PT))
            }
            ValueKind::Filter(FilterPart::Grayscale | FilterPart::Sepia | FilterPart::Invert) => (Some(0.0), Some(1.0)),
            ValueKind::Points(measure) | ValueKind::Percent(measure) if measure.floor => (Some(0.0), None),
            ValueKind::Fraction => (Some(0.0), Some(1.0)),
            ValueKind::PlaybackRate => (Some(look::PLAYBACK_RATE_MIN), Some(look::PLAYBACK_RATE_MAX)),
            ValueKind::Weight => (Some(look::WEIGHTS.0), Some(look::WEIGHTS.1)),
            _ => (None, None),
        }
    }

    /// `value`, a language value, as a property of this kind holds it:
    /// a number in points, a color from the text an author writes
    /// (`#0d1214`), a text as it is, a word as the engine's enum value, a
    /// part of a length as written (`"64 24 34"`, `50%`). `None` for a
    /// value this kind cannot hold.
    ///
    /// **The one conversion.** Both ways a value reaches the engine take
    /// it: the compiler writing a value written out into the records, and
    /// a host's driver carrying a machine's write. A number is held as an
    /// `f32`, and one past its range is the largest of its sign
    /// ([`look::narrow`]). A size, a padding, a gap,
    /// a border's width, a radius, a text's size and a line height worked
    /// out below 0 are 0, as CSS holds them; a margin and
    /// `letter-spacing` go below. A text is held at any length. A face is
    /// none here: it reads the plan's face table ([`crate::Tables::face_asset`]).
    pub fn written(self, value: &Value) -> Option<Written> {
        let number = |number: Option<f32>| number.map(Written::Number);
        match (self, value) {
            (ValueKind::Number, Value::Number(value)) => number(look::narrow(value.get(), false)),
            (ValueKind::Size, Value::Number(value)) => number(look::narrow(value.get(), true)),
            (ValueKind::Fraction, Value::Number(value)) => number(look::narrow(value.get().clamp(0.0, 1.0), false)),
            (ValueKind::PlaybackRate, Value::Number(value)) => {
                number(look::narrow(value.get().clamp(look::PLAYBACK_RATE_MIN, look::PLAYBACK_RATE_MAX), false))
            }
            (ValueKind::Unsigned, Value::Number(value)) => {
                let n = value.get();
                n.is_finite().then(|| Written::Unsigned(n.clamp(0.0, f64::from(u32::MAX)) as u32))
            }
            (ValueKind::Bool, Value::Bool(value)) => Some(Written::Bool(*value)),
            (ValueKind::Text, Value::Text(text)) => Some(Written::Text(text.clone())),
            // A number shown as text reads as the language shows it.
            (ValueKind::Text, Value::Number(value)) => Some(Written::Text(value.text())),
            (ValueKind::TextRole, Value::Text(text)) => Some(Written::Unsigned(if text.is_empty() { 0 } else { semantics::ROLE_TEXT })),
            (ValueKind::TextRole, Value::Number(_)) => Some(Written::Unsigned(semantics::ROLE_TEXT)),
            (ValueKind::Role, Value::Text(word)) => semantics::role_named(word).map(Written::Unsigned),
            (ValueKind::Enablable, Value::Text(word)) => Some(Written::Unsigned(if semantics::pressable_named(word) { semantics::ENABLABLE } else { 0 })),
            (ValueKind::CheckState, Value::Bool(checked)) => Some(Written::Unsigned(u32::from(*checked))),
            (ValueKind::FocusFlags, Value::Bool(refused)) => Some(Written::Unsigned(look::focus_flags(*refused))),
            (ValueKind::PlatformOpacity, Value::Bool(placed)) => Some(Written::Number(if *placed { 0.0 } else { 1.0 })),
            (ValueKind::PlatformDisplay, Value::Bool(placed)) => Some(Written::Unsigned(if *placed { look::DISPLAY_NONE } else { look::DISPLAY_FLEX })),
            (ValueKind::Color, Value::Text(text)) => look::color(text).map(Written::Color),
            (ValueKind::Faded, Value::Text(text)) => look::color(text).map(look::faded).map(Written::Color),
            (ValueKind::Weight, _) => number(look::weight(value)),
            (ValueKind::LineHeight, _) => number(look::line_height(value)),
            (ValueKind::Share, _) => number(look::share(value)),
            (ValueKind::SizeKind, _) => look::size_kind(value).map(Written::Unsigned),
            (ValueKind::BasisKind, _) => look::basis_kind(value).map(Written::Unsigned),
            (ValueKind::FlexShrink, _) => look::basis_kind(value).map(|_| Written::Number(1.0)),
            (ValueKind::FlexBasisLength, _) => look::basis_kind(value).map(|_| Written::Number(0.0)),
            (ValueKind::LimitKind, _) => look::limit_kind(value).map(Written::Unsigned),
            (ValueKind::InsetKind, _) => look::inset_kind(value).map(Written::Unsigned),
            (ValueKind::Points(measure), _) => number(look::length_points(value, measure)),
            (ValueKind::Percent(measure), _) => number(look::length_percent(value, measure)),
            (ValueKind::Keyword(words), Value::Text(word)) => words.value(word).map(Written::Unsigned),
            (ValueKind::GradientStop { stop, after }, Value::Text(text)) => {
                Some(Written::Color(gradient::stop_color(&gradient::drawn_from(text)?, stop, after)?))
            }
            (ValueKind::Shadow(part), Value::Text(text)) => shadow::part(text, part),
            (ValueKind::Filter(part), Value::Text(text)) => filter::part(text, part),
            (ValueKind::FlightKey, Value::Text(text)) => Some(Written::Unsigned(flight_key_hash(text))),
            _ => None,
        }
    }
}
