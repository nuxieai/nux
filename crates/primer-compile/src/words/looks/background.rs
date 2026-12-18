#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 3;

/// `background-image`: a gradient drawn over a box's `background-color`.
pub(crate) const BACKGROUND_IMAGE: &str = "background-image";

pub(crate) const LOOK: &[(&str, Takes)] = &[
    ("background-color", Takes::Color),
    (BACKGROUND_IMAGE, Takes::Gradient),
];

pub(crate) const EXTRA_STYLE_PROPERTIES: &[&str] = &["background"];
