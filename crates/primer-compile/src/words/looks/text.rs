#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 6;

/// `font "Brand" = "assets/brand.ttf"`: a font of the Experience, by the
/// name a text's `font-family` gives, and its files. On a text,
/// `font=title1` is a look: one of the phone's text styles
/// ([`TEXT_STYLES`]), its size and its weight.
pub const FONT: &str = "font";

/// `font-size`: how large a text's letters are, in points or as one of
/// the phone's text styles.
pub(crate) const FONT_SIZE: &str = "font-size";

/// `text-overflow`: whether a long line of text clips (`"clip"`) or cuts
/// with an ellipsis (`"ellipsis"`).
pub const TEXT_OVERFLOW: &str = "text-overflow";

/// The words `text-overflow` takes, in quotes.
pub(crate) const TEXT_OVERFLOW_WORDS: &[&str] = &["clip", "ellipsis"];

/// The phone's text styles a text takes with `font=` or `font-size=`,
/// largest first: the plan's one list of them.
pub(crate) const TEXT_STYLES: &[&str] = &primer_plan::TextStyle::NAMES;

/// `font-family="Brand"`: the font a text draws in, by the name its
/// `font` line gives.
pub const FONT_FAMILY: &str = "font-family";

/// `font-weight=700`: how heavy a text's letters are.
pub(crate) const FONT_WEIGHT: &str = "font-weight";

/// `font-style=italic`: whether a text draws in an italic face.
pub const FONT_STYLE: &str = "font-style";

/// `font-style`'s word for upright text.
pub(crate) const UPRIGHT: &str = "normal";

/// `font-style`'s words: upright, then italic.
pub(crate) const STYLE_WORDS: &[&str] = &[UPRIGHT, ITALIC];

/// `text-decoration`: a line drawn under or through a text's words.
pub(crate) const TEXT_DECORATION: &str = "text-decoration";

/// The words `text-decoration` takes, in quotes.
pub(crate) const TEXT_DECORATIONS: &[&str] = &[NONE, "underline", "line-through"];

/// CSS's longhands of `text-decoration`: Nux writes `text-decoration` alone,
/// in the text's `color` with the font's own metrics.
pub(crate) const TEXT_DECORATION_LONGHANDS: &[&str] = &[
    "text-decoration-line",
    "text-decoration-color",
    "text-decoration-thickness",
    "text-decoration-style",
];

/// `white-space`: whether a text wraps onto more lines (`"normal"`) or
/// stays on one line (`"nowrap"`).
pub(crate) const WHITE_SPACE: &str = "white-space";

/// The words `white-space` takes, in quotes.
pub(crate) const WHITE_SPACE_WORDS: &[&str] = &["normal", "nowrap"];

/// `text-transform`: how a text's letters are cased (`uppercase`, `lowercase`, `capitalize`, `none`).
pub(crate) const TEXT_TRANSFORM: &str = "text-transform";

/// The words `text-transform` takes, in quotes.
pub(crate) const TEXT_TRANSFORMS: &[&str] = &[NONE, "uppercase", "lowercase", "capitalize"];

/// What a font's file is named with, in lower case: a TrueType file, or
/// an OpenType file of PostScript outlines, which the engine draws alike.
/// The one list the checker holds a font's files to.
pub(crate) const FACE_SUFFIXES: &[&str] = &["ttf", "otf"];

/// `font-variant-numeric`: numeric glyph layout (`normal` or `tabular-nums`).
pub(crate) const FONT_VARIANT_NUMERIC: &str = "font-variant-numeric";

/// The words `font-variant-numeric` takes, in quotes.
pub(crate) const FONT_VARIANT_NUMERIC_WORDS: &[&str] = &["normal", "tabular-nums"];

pub(crate) const LOOK: &[(&str, Takes)] = &[
    ("color", Takes::Color),
    (FONT, Takes::TextStyle),
    (FONT_SIZE, Takes::TextSize),
    (FONT_FAMILY, Takes::Family),
    (FONT_WEIGHT, Takes::Weight(&["normal", "bold"])),
    (FONT_STYLE, Takes::Keyword(STYLE_WORDS)),
    ("line-height", Takes::Points(Sign::AtLeastZero)),
    ("letter-spacing", Takes::Points(Sign::Any)),
    ("text-align", Takes::Keyword(&["left", "center", "right"])),
    (TEXT_DECORATION, Takes::Keyword(TEXT_DECORATIONS)),
    (TEXT_OVERFLOW, Takes::Keyword(TEXT_OVERFLOW_WORDS)),
    (WHITE_SPACE, Takes::Keyword(WHITE_SPACE_WORDS)),
    (TEXT_TRANSFORM, Takes::Keyword(TEXT_TRANSFORMS)),
    (FONT_VARIANT_NUMERIC, Takes::Keyword(FONT_VARIANT_NUMERIC_WORDS)),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["text-size-adjust", "text-wrap", "overflow-wrap", "word-break"];
