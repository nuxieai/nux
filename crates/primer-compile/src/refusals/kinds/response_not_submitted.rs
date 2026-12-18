#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 167;

/// PROPOSED: a read of `nuxie/responses`'s `response`
/// ([`crate::library::RESPONSE`]) that states a shape no `submit` in this
/// Experience hands over, so there is nothing to read back. Judged once
/// nothing else in the program is refused, as a refusal may have left a
/// `submit` unread.
pub const RESPONSE_NOT_SUBMITTED: Kind = Kind {
    id: "response.not_submitted",
    unit: Unit::Place,
    rule: "`response` reads back a form this Experience submits.",
    fix: "Submit the shape in this Experience with `submit`, or state the shape this Experience does submit.",
    wrong: wrong(main!("\
use response from \"nuxie/responses\"

shape Intake
  email: string

component App
  resource earlier: option<Intake> = response()
"), "option<Intake>", 0, Stage::Checking),
    right: main!("\
use app_opened from \"nux/app\"
use submit, response from \"nuxie/responses\"

shape Intake
  email: string

component App
  state intake: Intake = Intake(email=\"maya@example.com\")
  resource earlier: option<Intake> = response()

  on app_opened
    finish

  action finish
    submit(intake)
"),
};
