#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 193;
pub(crate) const READER: bool = true;

/// PROPOSED: a schedule's length of time of zero.
pub const TASK_LENGTH: Kind = Kind {
    id: "task.length",
    unit: Unit::Place,
    rule: "A schedule's length of time is more than zero.",
    fix: "Write a length such as `300ms` or `6h`. To run as soon as the condition holds, write `change(<action>)`.",
    wrong: wrong(main!("\
component App
  state due = false
  task reminder  when due
    after(0s, leave)
  action leave
    exit
"), "0s", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  task reminder  when due
    after(300ms, leave)
  action leave
    exit
"),
};
