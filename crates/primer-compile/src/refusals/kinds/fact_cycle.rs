#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 94;

pub const FACT_CYCLE: Kind = Kind {
    id: "fact.cycle",
    unit: Unit::Place,
    rule: "A `derive` at the top of a file never reads itself, directly or through others: each is worked out from values that do not lead back to it.",
    fix: "Break the loop.",
    wrong: wrong(main!("\
derive early = late
derive late = early

component App
"), "early", 1, Stage::Checking),
    right: main!("\
derive early = 1
derive late = early

component App
"),
};
