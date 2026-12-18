#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 212;
pub(crate) const READER: bool = true;

/// PROPOSED: a number written straight against a word.
pub const NUMBER_INTO_WORD: Kind = Kind {
    id: "number.into_word",
    unit: Unit::Place,
    rule: "A number stands apart from the words around it. Only a unit of time is written straight after one, `14d`, and, in quotes, `rem` after a length that follows the person's text size, `\"1.5rem\"`. A length in points is a bare number: `24`, not `24px`.",
    fix: "Put a space between the number and the word, write the unit of time it means, or write a length as a bare number of points or, in quotes, in `rem`.",
    wrong: wrong(main!("\
component App
  state count = 3items
"), "3items", 0, Stage::Checking),
    right: main!("\
component App
  state count = 3
"),
};
