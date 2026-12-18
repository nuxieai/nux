#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 194;
pub(crate) const READER: bool = true;

/// PROPOSED: a time of day written in `every`.
pub const TASK_EVERY_TIME: Kind = Kind {
    id: "task.every_time",
    unit: Unit::Place,
    rule: "`every` takes a length of time. A time of day is written in `after`.",
    fix: "Write `every(1d, <action>)`, or `after(next 18:00, <action>)` and arm the task again each day.",
    wrong: wrong(main!("\
component App
  state due = false
  task reminder  when due
    every(next 18:00, leave)
  action leave
    exit
"), "next 18:00", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  task reminder  when due
    every(1d, leave)
  action leave
    exit
"),
};
