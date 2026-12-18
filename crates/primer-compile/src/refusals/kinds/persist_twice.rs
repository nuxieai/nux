#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 80;

/// `persist` written twice on one line.
pub const PERSIST_TWICE: Kind = Kind {
    id: "persist.twice",
    unit: Unit::Place,
    rule: "`persist` is written once, last on a state's line.",
    fix: "Remove the second `persist`.",
    wrong: wrong(main!("\
component App
  state goal = \"\"  persist persist
"), "persist", 1, Stage::Checking),
    right: main!("\
component App
  state goal = \"\"  persist
"),
};
