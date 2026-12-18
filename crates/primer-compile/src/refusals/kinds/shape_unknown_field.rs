#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 252;
pub(crate) const WRITTEN: &[&str] = &["ProductTrialField"];

/// PROPOSED: a field a shape does not declare, read or written out.
pub const SHAPE_UNKNOWN_FIELD: Kind = Kind {
    id: "shape.unknown_field",
    unit: Unit::Place,
    rule: "A shape has only the fields it declares, whether its value is written out, `Plan(name=\"Pro\")`, or read, `plan.name`.",
    fix: "Use a field the shape declares, or add the field to the shape.",
    wrong: wrong(main!("\
shape Plan
  name: string

component App
  state plan = Plan(name=\"Pro\")
  derive title = plan.title
"), "title", 1, Stage::Checking),
    right: main!("\
shape Plan
  name: string

component App
  state plan = Plan(name=\"Pro\")
  derive title = plan.name
"),
};
