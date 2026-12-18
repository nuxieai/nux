#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 61;

/// PROPOSED: a task's key of a type whose values are not compared.
pub const TASK_KEY_TYPE: Kind = Kind {
    id: "task.key_type",
    unit: Unit::Place,
    rule: "A task's key is a string, a number, a boolean or an enum value.",
    fix: "Give `key=` one such value, such as a state.",
    wrong: wrong(main!("\
component App
  state due = false
  state names = [\"ada\"]
  task reminder  when due  key=names
    after(1d, leave)
  action leave
    exit
"), "names", 1, Stage::Checking),
    right: main!("\
component App
  state due = false
  state name = \"ada\"
  task reminder  when due  key=name
    after(1d, leave)
  action leave
    exit
"),
};
