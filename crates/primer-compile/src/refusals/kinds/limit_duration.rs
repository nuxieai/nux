#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 224;
pub(crate) const READER: bool = true;

/// PROPOSED: a length of time that counts more of its unit than a plan holds.
pub const LIMIT_DURATION: Kind = Kind {
    id: "limit.duration",
    unit: Unit::Place,
    rule: "A length of time counts at most 4294967295 of its unit.",
    fix: "Write it in a larger unit, or make it shorter.",
    wrong: wrong(main!("\
component App
  state due = false
  task reminder  when due
    after(4294967296s, leave)
  action leave
    exit
"), "4294967296s", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  task reminder  when due
    after(1d, leave)
  action leave
    exit
"),
};
