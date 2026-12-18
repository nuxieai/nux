#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 62;

/// PROPOSED: a task's key that reads nothing that changes.
pub const TASK_KEY_FIXED: Kind = Kind {
    id: "task.key_fixed",
    unit: Unit::Place,
    rule: "A task's key is a value that can change: when it does, the task starts again.",
    fix: "Read a state or a derive in `key=`, or leave `key=` out.",
    wrong: wrong(main!("\
component App
  state due = false
  task reminder  when due  key=3
    after(1d, leave)
  action leave
    exit
"), "3", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  task reminder  when due
    after(1d, leave)
  action leave
    exit
"),
};
