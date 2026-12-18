#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 170;

/// PROPOSED: a rule on a shape's field whose type it does not fit, as
/// the plan's `rules` table holds them: `required` on a field that always
/// has a value, `format=` off a text, `min=` or `max=` on a type with no
/// value, length or count to measure.
pub const SHAPE_RULE_TYPE: Kind = Kind {
    id: "shape.rule_type",
    unit: Unit::Place,
    rule: "A rule fits its field's type: `min` and `max` a number, a text or a list; `format` a text; `required` a text, a list or an optional field.",
    fix: "Take the rule off, or change the field's type.",
    wrong: wrong(main!("\
shape Intake
  days: number  required

component App
  state intake: Intake = Intake(days=3)
  derive ready = valid(intake)
"), "required", 0, Stage::Checking),
    right: main!("\
shape Intake
  days: option<number>  required

component App
  state intake: Intake = Intake(days=some(3))
  derive ready = valid(intake)
"),
};
