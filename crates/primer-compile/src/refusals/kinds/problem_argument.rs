#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 174;

/// PROPOSED: a `problem` that is not handed one field of a shape value,
/// written as a path, whose field carries a rule.
pub const PROBLEM_ARGUMENT: Kind = Kind {
    id: "problem.argument",
    unit: Unit::Place,
    rule: "`problem` takes one field of a shape value, written as a path, and that field has a rule.",
    fix: "Name the field: `problem(intake.email)`. For the whole value use `valid(intake)`.",
    wrong: wrong(main!("\
shape Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
  derive missing = problem(intake)
"), "problem(intake)", 0, Stage::Checking),
    right: main!("\
shape Intake
  email: string  required

component App
  state intake: Intake = Intake(email=\"\")
  derive missing = problem(intake.email)
"),
};
