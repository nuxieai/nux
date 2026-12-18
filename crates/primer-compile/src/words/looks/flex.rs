#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 2;

pub(crate) const LOOK: &[(&str, Takes)] = &[
    ("flex", Takes::Share),
    ("flex-direction", Takes::Keyword(&["row", "row-reverse", "column", "column-reverse"])),
    ("justify-content", Takes::Keyword(&["flex-start", "flex-end", "center", "space-between", "space-around", "space-evenly"])),
    ("align-items", Takes::Keyword(&["flex-start", "flex-end", "center", "stretch", "baseline"])),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["align-content", "justify-items", "justify-self", "flex-wrap"];
