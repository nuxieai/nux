#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 263;

/// PROPOSED (UNIV-6819): a send whose steps reach the same send again.
pub const STEPS_CYCLE: Kind = Kind {
    id: "steps.cycle",
    unit: Unit::Place,
    rule: "A send's steps never reach the same send again, directly or through the steps of the sends they call.",
    fix: "Call a send whose steps do not lead back to this one, or do the work in place.",
    wrong: wrong(main!("\
event client started()

send post_message(text: string)  needs server

send book_call(email: string)  needs server
  post_message(text=email)
  book_call(email=email)

component App
  on started
    book
  action book
    book_call(email=\"ana@example.com\")
"), "book_call(email=email)", 0, Stage::Checking),
    right: main!("\
event client started()

send post_message(text: string)  needs server

send book_call(email: string)  needs server
  post_message(text=email)

component App
  on started
    book
  action book
    book_call(email=\"ana@example.com\")
"),
};
