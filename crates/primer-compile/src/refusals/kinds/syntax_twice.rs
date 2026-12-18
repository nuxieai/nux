#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 188;
pub(crate) const READER: bool = true;

/// PROPOSED: a line written twice in a block that takes it once.
pub const SYNTAX_TWICE: Kind = Kind {
    id: "syntax.twice",
    unit: Unit::Place,
    rule: "A block takes each of its own lines once: one `props` and `view` in a component, one `:disabled` in a `style`, and one `theme` in a program.",
    fix: "Keep one, and put what both say into it.",
    wrong: wrong(main!("\
style Card
  padding=16
  :disabled
    background-color=#232c30
  :disabled
    color=#8e8e93

component App
"), ":disabled", 1, Stage::Checking),
    right: main!("\
style Card
  padding=16
  :disabled
    background-color=#232c30
    color=#8e8e93

component App
"),
};
