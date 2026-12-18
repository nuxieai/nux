#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 11;

pub const TYPE_RECURSIVE_SHAPE: Kind = Kind {
    id: "type.recursive_shape",
    unit: Unit::Place,
    rule: "A shape never holds itself, through its own fields or another shape's: one record refers to another by holding its id.",
    fix: "Hold an id and look the other record up in a list.",
    wrong: wrong(main!("\
shape Step
  next: option<Step>

component App
"), "next: option<Step>", 0, Stage::Checking),
    right: main!("\
shape Step
  next: option<string>

component App
"),
};
