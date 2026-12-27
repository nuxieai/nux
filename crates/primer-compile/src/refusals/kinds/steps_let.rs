#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 261;

/// PROPOSED (UNIV-6819): a send with no answer type in steps, written as
/// a value: in a `let`, an argument or a condition.
pub const STEPS_LET: Kind = Kind {
    id: "steps.let",
    unit: Unit::Place,
    rule: "`let name = call(…)` holds what a send with an answer type answers; a send with none answers nothing, so it gives no value and is called on a line of its own.",
    fix: "Write the call on a line of its own.",
    wrong: wrong(main!("\
event client started()

send post_message(text: string)  needs server

send book_call(email: string)  needs server
  let posted = post_message(text=email)

component App
  on started
    book
  action book
    book_call(email=\"ana@example.com\")
"), "post_message(text=email)", 0, Stage::Checking),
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
