#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 7;

pub(crate) const LOOK: &[(&str, Takes)] = &[
    ("min-width", Takes::Length(Sign::AtLeastZero)),
    ("min-height", Takes::Length(Sign::AtLeastZero)),
    ("max-width", Takes::Length(Sign::AtLeastZero)),
    ("max-height", Takes::Length(Sign::AtLeastZero)),
    ("flex-grow", Takes::Share),
    ("flex-shrink", Takes::Share),
    ("flex-basis", Takes::Length(Sign::AtLeastZero)),
    ("align-self", Takes::Keyword(&["auto", "flex-start", "flex-end", "center", "stretch", "baseline"])),
    ("aspect-ratio", Takes::Share),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["object-fit"];
