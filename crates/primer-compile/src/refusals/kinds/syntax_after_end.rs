#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 186;
pub(crate) const READER: bool = true;
pub(crate) const WRITTEN: &[&str] = &["SinceBrackets"];

/// PROPOSED: text after the end of a line's form.
pub const SYNTAX_AFTER_END: Kind = Kind {
    id: "syntax.after_end",
    unit: Unit::Place,
    rule: "A line ends where its form ends: nothing follows the last name, value or mark it takes.",
    fix: "Remove what follows, or put it on a line of its own.",
    wrong: wrong(main!("\
component App
  state count = 1 2
"), "2", 0, Stage::Checking),
    right: main!("\
component App
  state count = 1
"),
};
