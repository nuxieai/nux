#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 166;

/// PROPOSED: a `submit` beneath `if valid(…)` of its value, with a line
/// between the two that sets the value, so what is sent is not what was
/// checked.
pub const SUBMIT_CHANGED: Kind = Kind {
    id: "submit.changed",
    unit: Unit::Place,
    rule: "No line between `if valid(answers)` and `submit(answers)` sets `answers`.",
    fix: "Set the value after the `submit`, or check it again on the line above the `submit`.",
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
    if valid(intake)
      intake = Intake(email=\"\")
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
      intake = Intake(email=\"\")
"),
};
