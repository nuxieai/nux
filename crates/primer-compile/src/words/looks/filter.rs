#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use super::super::*;

pub(crate) const ORDER: u32 = 11;

/// `filter`: CSS element filter chain (`blur`, `drop-shadow`, `brightness`,
/// `contrast`, `saturate`, `grayscale`, `hue-rotate`, `sepia`, `invert`, or `none`).
pub(crate) const FILTER: &str = "filter";

/// `backdrop-filter`: CSS backdrop filter chain (`blur`, `saturate`,
/// `brightness`, `contrast`, or `none`).
pub(crate) const BACKDROP_FILTER: &str = "backdrop-filter";

pub(crate) const LOOK: &[(&str, Takes)] = &[
    (FILTER, Takes::Filter),
    (BACKDROP_FILTER, Takes::BackdropFilter),
];
