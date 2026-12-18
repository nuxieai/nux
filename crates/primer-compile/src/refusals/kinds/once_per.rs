#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 72;
pub(crate) const READER: bool = true;

/// `once(…)` with `per=` written as something that is not a length of
/// time.
pub const ONCE_PER: Kind = Kind {
    id: "once.per",
    unit: Unit::Place,
    rule: "In `once`, `per=` is a length of time.",
    fix: "Write `once(begin, per=7d)`.",
    wrong: wrong(main!("\
event client opened()

component App
  state seen = false
  on opened
    once(begin, per=7)
  action begin
    seen = true
"), "per=7", 0, Stage::Checking),
    right: main!("\
event client opened()

component App
  state seen = false
  on opened
    once(begin, per=7d)
  action begin
    seen = true
"),
};
