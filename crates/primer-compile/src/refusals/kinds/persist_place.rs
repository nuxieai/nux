#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 81;
pub(crate) const READER: bool = true;

/// `persist` where a state's line cannot carry it: before the value or
/// the name, or on a state whose value is on the line beneath.
pub const PERSIST_PLACE: Kind = Kind {
    id: "persist.place",
    unit: Unit::Place,
    rule: "`persist` is the last word on a state's line, after its value.",
    fix: "Write the value on the state's line, then `persist`: `state goal = \"\" persist`.",
    wrong: wrong(main!("\
component App
  state goal persist = \"\"
"), "persist", 0, Stage::Checking),
    right: main!("\
component App
  state goal = \"\" persist
"),
};
