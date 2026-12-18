#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 164;

/// PROPOSED: a call of `nuxie/responses`'s `submit`
/// ([`crate::library::SUBMIT`]) that is not handed one value of a
/// declared shape written as a name or a path: a value of another type, a
/// shape written out, more than one value. Judged before what the call
/// hands its parameter with no type, so a `submit` never gives
/// `call.shape_needed`.
pub const SUBMIT_VALUE: Kind = Kind {
    id: "submit.value",
    unit: Unit::Place,
    rule: "`submit` takes one value of a declared shape, written as a name or a path.",
    fix: "Hand it the value by its name: `submit(answers)`. A shape written out goes in a `let` first: `let answers = Intake(…)`.",
    wrong: wrong(main!("\
use app_opened from \"nux/app\"
use submit from \"nuxie/responses\"

shape Intake
  email: string

component App
  state intake: Intake = Intake(email=\"maya@example.com\")

  on app_opened
    finish

  action finish
    submit(intake.email)
"), "intake.email", 0, Stage::Checking),
    right: main!("\
use app_opened from \"nux/app\"
use submit from \"nuxie/responses\"

shape Intake
  email: string

component App
  state intake: Intake = Intake(email=\"maya@example.com\")

  on app_opened
    finish

  action finish
    submit(intake)
"),
};
