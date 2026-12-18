#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 60;

/// PROPOSED: a schedule that names something other than an action of the
/// root that takes nothing.
pub const TASK_ACTION: Kind = Kind {
    id: "task.action",
    unit: Unit::Place,
    rule: "A schedule names an action of the root that takes nothing: `after(6h, give_up)`.",
    fix: "Name an action. To leave or to show a component, write `exit` or `nav = push(…)` in that action.",
    wrong: wrong(main!("\
component App
  state due = false
  task reminder  when due
    after(1d, exit)
"), "exit", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  task reminder  when due
    after(1d, leave)
  action leave
    exit
"),
};
