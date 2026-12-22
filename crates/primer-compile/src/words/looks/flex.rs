#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 2;

pub(crate) const FLEX_WRAP_WORDS: &[&str] = &["nowrap", "wrap", "wrap-reverse"];

pub(crate) const ALIGN_CONTENT_WORDS: &[&str] = &[
    "normal",
    "flex-start",
    "flex-end",
    "center",
    "stretch",
    "space-between",
    "space-evenly",
    "space-around",
];

pub(crate) const LOOK: &[(&str, Takes)] = &[
    ("flex", Takes::Share),
    ("flex-direction", Takes::Keyword(&["row", "row-reverse", "column", "column-reverse"])),
    ("justify-content", Takes::Keyword(&["flex-start", "flex-end", "center", "space-between", "space-around", "space-evenly"])),
    ("align-items", Takes::Keyword(&["flex-start", "flex-end", "center", "stretch", "baseline"])),
    ("flex-wrap", Takes::Keyword(FLEX_WRAP_WORDS)),
    ("align-content", Takes::Keyword(ALIGN_CONTENT_WORDS)),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["justify-items", "justify-self"];
