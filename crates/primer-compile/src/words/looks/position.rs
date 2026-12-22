#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 8;

/// The pins: where a child of a `stack` that floats over the first sits,
/// by the stack's edges. A pin means nothing outside a `stack`.
pub(crate) const PINS: &[&str] = &["top", "right", "bottom", "left"];

pub(crate) const LOOK: &[(&str, Takes)] = &[
    ("top", Takes::Length(Sign::Any)),
    ("right", Takes::Length(Sign::Any)),
    ("bottom", Takes::Length(Sign::Any)),
    ("left", Takes::Length(Sign::Any)),
    ("z-index", Takes::Points(Sign::Any)),
];
