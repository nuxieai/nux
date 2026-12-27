#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 200;
pub(crate) const READER: bool = true;

/// PROPOSED: a parameter written `…name`, to take many values. A call
/// takes the parameters its declaration names, and many values go in one
/// value of a shape.
pub const PARAMETER_REST: Kind = Kind {
    id: "parameter.rest",
    unit: Unit::Place,
    rule: "A call takes the parameters its declaration names. Many values go in one shape.",
    fix: "Take one value of a shape.",
    wrong: wrong(main!("\
send log(name: string, …fields)  needs server

component App
"), "…fields", 0, Stage::Checking),
    right: main!("\
send log(name: string, props)  needs server

component App
"),
};
