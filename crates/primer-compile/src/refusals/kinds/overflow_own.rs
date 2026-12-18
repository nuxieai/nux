#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 364;

/// `overflow` written on a `scroll` or an `input`, which own their overflow.
pub const OVERFLOW_OWN: Kind = Kind {
    id: "overflow.own",
    unit: Unit::Place,
    rule: "A `scroll` and an `input` own their `overflow`: a `scroll` clips and scrolls its content, and an `input` clips its line and scrolls it sideways.",
    fix: "Remove `overflow` from the `scroll` or `input`; clip a surrounding `box` or `column` instead if needed.",
    wrong: wrong(
        main!(svg_home!("", "      scroll height=200 overflow=\"hidden\"\n        column\n          text \"Line\"\n")),
        "overflow=\"hidden\"",
        0,
        Stage::Writing
    ),
    right: main!(svg_home!("", "      scroll height=200\n        column\n          text \"Line\"\n")),
};
