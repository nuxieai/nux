#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 451;

pub const SLOT_ROOT: Kind = Kind {
    id: "slot.root",
    unit: Unit::Place,
    rule: "The root declares no `slot`: nothing uses the root in a view, so nothing can pass children into it.",
    fix: "Remove `slot` from the root, or declare `slot` on a component used in a view.",
    wrong: wrong(main!("\
event client started()

component App
  slot
  on started
    leave
  action leave
    exit
"), "slot", 0, Stage::Checking),
    right: main!("\
event client started()

component App
  on started
    leave
  action leave
    exit
"),
};
