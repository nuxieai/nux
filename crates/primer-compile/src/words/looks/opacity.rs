#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 0;

pub(crate) const LOOK: &[(&str, Takes)] = &[
    ("opacity", Takes::Fraction),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["z-index"];
