#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 172;

/// PROPOSED: a shape with rules on its fields that no `valid`, `problem` or `submit`
/// in the Experience reads, itself or through a shape that holds it.
pub const SHAPE_RULES_UNREAD: Kind = Kind {
    id: "shape.rules_unread",
    unit: Unit::Place,
    rule: "A rule on a shape's field is read by `valid`, `problem` or `submit`.",
    fix: "Check a value of the shape with `valid`, or one field with `problem`, or take the rules off.",
    wrong: wrong(main!("\
shape Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
"), "required", 0, Stage::Checking),
    right: main!("\
shape Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"),
};
