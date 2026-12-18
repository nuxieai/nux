#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 169;

/// PROPOSED: a word after a shape's field's type that is not one of its
/// four rules, or anything written on a shape's own line after its name.
pub const SHAPE_ATTRIBUTE: Kind = Kind {
    id: "shape.attribute",
    unit: Unit::Place,
    rule: "After a field's type come its rules: `required`, `min=`, `max=` and `format=`. A shape's own line ends at its name.",
    fix: "Use one of the four rules, or move the word to where it belongs.",
    wrong: wrong(main!("\
shape Intake
  email: string  required  placeholder=\"you@example.com\"

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"), "placeholder=\"you@example.com\"", 0, Stage::Checking),
    right: main!("\
shape Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
  derive ready = valid(intake)
"),
};
