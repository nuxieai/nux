#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 17;

pub(crate) const WORDS: &[Word] = &[
    word(LIGHT_DARK, Place::Value, "A color with a light and a dark value, light first, in quotes in a style, on a tag or as a token: `ink = \"light-dark(#F5F1EA, #0E1416)\"`.", PLANS),
    word(ENV, Place::Value, "A length the phone gives, in quotes: `\"env(safe-area-inset-top)\"`, or `-right`, `-bottom`, `-left`, the room an edge keeps clear.", PLANS),
    word(CALC, Place::Value, "A length worked out, in quotes, in a style or on a tag: `\"calc(env(safe-area-inset-top) + 16)\"`, with `+` and `-`, and `*` or `/` by a number.", PLANS),
    word(REM, Place::Value, "After a number in quotes, a length that follows the person's text size: `\"1rem\"` is their body text size, 17 points at an iPhone's default setting.", PLANS),
];
