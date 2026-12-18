#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 192;
pub(crate) const READER: bool = true;

/// PROPOSED: a task with no `when` after its name.
pub const TASK_WHEN: Kind = Kind {
    id: "task.when",
    unit: Unit::Place,
    rule: "A task says when it is armed: `task remind  when due`.",
    fix: "Add `when` and a condition after the task's name.",
    wrong: wrong(main!("\
component App
  state due = false
  task reminder
    after(1d, leave)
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
