#[allow(unused_imports)]
use primer_plan::property::words::{CHANGE, ITALIC, SUBMIT, VALUE};
#[allow(unused_imports)]
use crate::syntax::{Operator, Side, Unit};
#[allow(unused_imports)]
use super::super::*;
#[allow(unused_imports)]
use super::super::examples::*;

pub(crate) const ORDER: u32 = 21;

/// A length of time: a whole number and one of these straight after it,
/// longest first.
pub(crate) const UNITS: &[(&str, Unit)] = &[
    ("ms", Unit::Milliseconds),
    ("s", Unit::Seconds),
    ("m", Unit::Minutes),
    ("h", Unit::Hours),
    ("d", Unit::Days),
];

pub(crate) const WORDS: &[Word] = &[
    word("ms", Place::Unit, "After a whole number: that many milliseconds.", STREAK),
    word("s", Place::Unit, "After a whole number: that many seconds.", STREAK),
    word("m", Place::Unit, "After a whole number: that many minutes.", STREAK),
    word("h", Place::Unit, "After a whole number: that many hours.", EVENING),
    word("d", Place::Unit, "After a whole number: that many days.", EVENING),
];
