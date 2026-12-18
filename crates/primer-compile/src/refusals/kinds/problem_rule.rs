#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 175;

/// PROPOSED: `problem(…)` compared with a written text that is not the
/// word of a rule its field carries, which could never be equal.
pub const PROBLEM_RULE: Kind = Kind {
    id: "problem.rule",
    unit: Unit::Place,
    rule: "`problem` gives the rule a field breaks, as an option: `some(\"required\")`, `some(\"format\")`, `some(\"min\")` or `some(\"max\")`, or `none`.",
    fix: "Compare with one of the field's rules.",
    wrong: wrong(main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive mistyped = problem(intake.email) == some(\"fromat\")
"), "\"fromat\"", 0, Stage::Checking),
    right: main!("\
shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"\")
  derive mistyped = problem(intake.email) == some(\"format\")
"),
};
