#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 165;

/// PROPOSED: a `submit` of a value of a shape with rules, its own or a
/// shape's it holds, that is not beneath `if valid(` the same written
/// path `)` in the same action. The server judges the value again and
/// turns away one that breaks a rule.
pub const SUBMIT_UNCHECKED: Kind = Kind {
    id: "submit.unchecked",
    unit: Unit::Place,
    rule: "A value of a shape with rules is submitted beneath `if valid(` the same value `)`, in the same action.",
    fix: "Write `if valid(answers)` on the line above, with `submit(answers)` indented beneath it.",
    wrong: wrong(main!("\
use app_opened from \"nux/app\"
use submit from \"nuxie/responses\"

shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"maya@example.com\")

  on app_opened
    finish

  action finish
    submit(intake)
"), "submit(intake)", 0, Stage::Checking),
    right: main!("\
use app_opened from \"nux/app\"
use submit from \"nuxie/responses\"

shape Intake
  email: string  required  format=\"email\"

component App
  state intake: Intake = Intake(email=\"maya@example.com\")

  on app_opened
    finish

  action finish
    if valid(intake)
      submit(intake)
"),
};
