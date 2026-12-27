#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 245;

/// PROPOSED: a value handed to a parameter with no type that is not of a
/// shape the file declares or brings in.
pub const CALL_SHAPE_NEEDED: Kind = Kind {
    id: "call.shape_needed",
    unit: Unit::Place,
    rule: "A parameter with no type takes a value of a shape the file declares or brings in.",
    fix: "Declare a shape for the values and hand one.",
    wrong: wrong(main!("\
event client started()

send log(name: string, props?)  needs server

component App
  on started
    buy
  action buy
    log(\"bought\", props=\"annual\")
    exit
"), "\"annual\"", 0, Stage::Checking),
    right: main!("\
event client started()

send log(name: string, props?)  needs server

shape Bought
  plan: string

component App
  on started
    buy
  action buy
    log(\"bought\", props=Bought(plan=\"annual\"))
    exit
"),
};
