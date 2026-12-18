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

pub(crate) const LOOK: &[(&str, Takes)] = &[
    (VISIBILITY, Takes::Keyword(VISIBILITY_WORDS)),
    (OVERFLOW, Takes::Keyword(OVERFLOW_WORDS)),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["overflow-x", "overflow-y", "scroll-snap-type"];
