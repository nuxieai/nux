#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 4;

pub const ROOT_ONLY: Kind = Kind {
    id: "root.only",
    unit: Unit::Place,
    rule: "Only the root, the first component of the root file, holds `task`: the root is the Experience, and every other component is shown by a row of the stack in the root's view.",
    fix: "Move it to the root: the first component of the root file.",
    wrong: wrong(main!("\
component App
  action close
    exit

component Later
  state due = false
  task reminder  when due
    after(1d, close)
"), "\
task reminder  when due
    after(1d, close)", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  action close
    exit
  task reminder  when due
    after(1d, close)

component Later
"),
};
