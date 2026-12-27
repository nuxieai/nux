#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 240;
pub(crate) const WRITTEN: &[&str] = &["MapNoAt"];

/// PROPOSED: a map read with `.at`, `prices.at(\"small\")`: a map holds a
/// value for every name of its key's enum, so it is read with `[ ]`.
pub const MAP_NO_AT: Kind = Kind {
    id: "map.no_at",
    unit: Unit::Place,
    rule: "A map holds a value for every key, so a read of it never gives an option. `at` is a list's, where an index can be out of range.",
    fix: "Read it with the key in brackets, as `prices[\"monthly\"]`.",
    wrong: wrong(main!("\
resource prices: map(enum<\"small\", \"large\">, number)  needs device
component App
  derive small = prices.at(\"small\")
"), "prices.at(\"small\")", 0, Stage::Checking),
    right: main!("\
resource prices: map(enum<\"small\", \"large\">, number)  needs device
component App
  derive small = prices[\"small\"]
"),
};
