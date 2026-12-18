#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 168;

/// PROPOSED: a read of `nuxie/responses`'s `response` whose written type
/// is not an optional of a declared shape. The person may not have
/// submitted yet, so the read is `none` until they have. A read with no
/// type is `resource.shape_missing`.
pub const RESPONSE_SHAPE: Kind = Kind {
    id: "response.shape",
    unit: Unit::Place,
    rule: "A read of `response` states the form as its type: an optional of a shape.",
    fix: "Write the read's type as an option of the shape: `resource earlier: option<Intake> = response()`.",
    wrong: wrong(main!("\
use app_opened from \"nux/app\"
use submit, response from \"nuxie/responses\"

shape Intake
  email: string

component App
  state intake: Intake = Intake(email=\"maya@example.com\")
  resource earlier: Intake = response()

  on app_opened
    finish

  action finish
    submit(intake)
"), "Intake", 3, Stage::Checking),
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
