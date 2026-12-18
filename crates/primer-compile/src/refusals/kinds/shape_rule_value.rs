#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 171;

/// PROPOSED: a rule's value that is not written out as the rule takes
/// it, or a field's least above its most.
pub const SHAPE_RULE_VALUE: Kind = Kind {
    id: "shape.rule_value",
    unit: Unit::Place,
    rule: "A rule's value is written out: a number for `min=` and `max=`, whole and at least 1 for a text's length or a list's count; one of `\"email\"`, `\"url\"` or `\"tel\"` for `format=`. A `min` is not above its `max`.",
    fix: "Write the value out.",
    wrong: wrong(main!("\
shape Intake
  days: option<number>  min=8  max=4

component App
  state intake: Intake = Intake(days=none)
  derive ready = valid(intake)
"), "min=8  max=4", 0, Stage::Checking),
    right: main!("\
shape Intake
  days: option<number>  min=4  max=8

component App
  state intake: Intake = Intake(days=none)
  derive ready = valid(intake)
"),
};
