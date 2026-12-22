#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 10;

/// CSS's `visibility`: `visible`, or `hidden`, where an element keeps its
/// place and is not drawn, tapped or read. It is inherited, and an element
/// beneath may give `visible` and show. A key of it holds its value to the
/// next.
pub const VISIBILITY: &str = "visibility";

/// The words `visibility` takes.
pub(crate) const VISIBILITY_WORDS: &[&str] = &["visible", "hidden"];

/// CSS's third `visibility`, which Nux writes as an `if`.
pub(crate) const COLLAPSE: &str = "collapse";

/// CSS's `overflow`: `visible`, or `hidden`, which clips what spills past a
/// box to its padding edge and rounded corners.
pub const OVERFLOW: &str = "overflow";

/// The words `overflow` takes, in quotes.
pub(crate) const OVERFLOW_WORDS: &[&str] = &["visible", "hidden"];

/// CSS `overflow` values that scroll, which Nux writes with a `scroll` element.
pub(crate) const OVERFLOW_SCROLL_WORDS: &[&str] = &["scroll", "auto"];

/// The words `overflow-x` / `overflow-y` take, in quotes.
pub(crate) const OVERFLOW_AXIS_WORDS: &[&str] = &["visible", "clip", "hidden", "scroll", "auto"];

/// The words `cursor` takes, in quotes.
pub(crate) const CURSOR_WORDS: &[&str] = &[
    "default",
    "pointer",
    "text",
    "grab",
    "grabbing",
    "move",
    "crosshair",
    "not-allowed",
    "ew-resize",
    "ns-resize",
    "nwse-resize",
    "nesw-resize",
    "col-resize",
    "row-resize",
];

pub(crate) const LOOK: &[(&str, Takes)] = &[
    (VISIBILITY, Takes::Keyword(VISIBILITY_WORDS)),
    (OVERFLOW, Takes::Keyword(OVERFLOW_WORDS)),
    ("overflow-x", Takes::Keyword(OVERFLOW_AXIS_WORDS)),
    ("overflow-y", Takes::Keyword(OVERFLOW_AXIS_WORDS)),
    ("cursor", Takes::Keyword(CURSOR_WORDS)),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["scroll-snap-type"];
