#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 191;
pub(crate) const READER: bool = true;

/// PROPOSED: a task with no schedule beneath it, or a line beneath it
/// that is not one, or a second.
pub const TASK_SCHEDULE: Kind = Kind {
    id: "task.schedule",
    unit: Unit::Place,
    rule: "A task has one schedule beneath it: `after(…)`, `every(…)` or `change(…)`.",
    fix: "Write one schedule line beneath the task. For two, write two tasks.",
    wrong: wrong(main!("\
component App
  state due = false
  task reminder  when due
  action leave
    exit
"), "reminder", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  task reminder  when due
    after(1d, leave)
  action leave
    exit
"),
};
