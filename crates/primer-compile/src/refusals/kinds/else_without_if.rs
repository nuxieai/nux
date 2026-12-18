#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 190;
pub(crate) const READER: bool = true;

/// PROPOSED: an `else` that does not follow an `if` block.
pub const ELSE_WITHOUT_IF: Kind = Kind {
    id: "else.without_if",
    unit: Unit::Place,
    rule: "`else` comes straight after an `if` block, at the same indent, and runs when its condition is false.",
    fix: "Put it straight after the `if` block it belongs to, at the same indent.",
    wrong: wrong(main!("\
event client started()

component App
  state lit = false
  action flip
    lit = true
    else
      lit = false
  on started
    leave
  action leave
    exit
"), "else", 0, Stage::Checking),
    right: main!("\
event client started()

component App
  state lit = false
  action flip
    if lit
      lit = false
    else
      lit = true
  on started
    leave
  action leave
    exit
"),
};
