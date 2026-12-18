#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 198;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["ChoiceColonSpaces"];

/// PROPOSED: a choice's `:` written with no space before it, after a
/// value that is then read as a time of day.
pub const CHOICE_COLON_SPACES: Kind = Kind {
    id: "choice.colon_spaces",
    unit: Unit::Place,
    rule: "A choice's `:` takes a space on each side: `on ? 10 : 20`. Digits, `:` and digits written with no space between them are one time of day, `18:00`.",
    fix: "Write a space on each side of the choice's `:`: `on ? 10 : 20`.",
    wrong: wrong(main!("\
component App
  state on = true
  derive size = on ? 10:20
"), "10:20", 0, Stage::Checking),
    right: main!("\
component App
  state on = true
  derive size = on ? 10 : 20
"),
};
