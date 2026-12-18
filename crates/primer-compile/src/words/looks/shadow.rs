#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 4;

/// `box-shadow`: an outer shadow drawn under a box.
pub(crate) const BOX_SHADOW: &str = "box-shadow";

pub(crate) const LOOK: &[(&str, Takes)] = &[
    (BOX_SHADOW, Takes::Shadow),
];
