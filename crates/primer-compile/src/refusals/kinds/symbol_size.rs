#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 28;
pub(crate) const WRITTEN: &[&str] = &["SymbolPadding"];

/// A `symbol`'s `width` or `height` given a size the compiler cannot work
/// out to a number of points: a percent, a length that reads the phone
/// (`env()`, `rem`, a text size), a value worked out as the view runs, or
/// a style chosen as the view runs; or, on a side written, a padding or
/// border it cannot work out. A number written out, a `calc()` of numbers
/// and a style's number are known. Its drawing is scaled into its box
/// when the plan is made, so what the drawing has of a side written is
/// known then (UNIV-7118; a size that changes as the view runs is
/// UNIV-7324).
pub const SYMBOL_SIZE: Kind = Kind {
    id: "symbol.size",
    unit: Unit::Place,
    rule: "A `symbol` is drawn at a number of points the compiler can work out, such as `width=32`. With no side written it is 24 by 24, and with one the other follows the icon's shape.",
    fix: "Write the size as a number, a style's number or a `calc()` of numbers, such as `width=32`; for a size that changes as the view runs, write a `symbol` under each side of an `if`.",
    wrong: wrong_drawn(MAIN_SHARE, &[crate::words::LUCIDE_X], "width=\"50%\"", 0, Stage::Checking),
    right: MAIN_SIZED,
};
