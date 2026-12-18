#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 17;

pub const ACTION_WRITTEN_TWICE: Kind = Kind {
    id: "action.written_twice",
    unit: Unit::Place,
    rule: "An action writes each state at most once on any path through its lines and the actions it runs, since every line reads the values from when the action started and all writes land together.",
    fix: "Write it once. All writes land together, so there is no earlier and later.",
    wrong: wrong(main!("\
component App
  state count = 0
  action reset
    count = 1
    count = 2
"), "count = 2", 0, Stage::Checking),
    right: main!("\
component App
  state count = 0
  action reset
    count = 1
"),
};
