#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 262;

/// PROPOSED (UNIV-6819): a call in steps of a send with an answer type or
/// a source whose answer is held in no `let`, or any value on a line of
/// steps of its own.
pub const STEPS_UNUSED: Kind = Kind {
    id: "steps.unused",
    unit: Unit::Place,
    rule: "Steps wait for what a send with an answer type or a source answers, and hold it in a `let`: `let contact = create_contact(email=email)`, then read `contact`. Any other value on a line of its own is held nowhere.",
    fix: "Hold the answer in a `let`, `let answer = call(…)`, and read `answer`; read any other value where it is needed.",
    wrong: wrong(main!("\
event client started()

shape Contact
  id: string

send create_contact(email: string): Contact  needs server

send book_call(email: string)  needs server
  create_contact(email=email)

component App
  on started
    book
  action book
    book_call(email=\"ana@example.com\")
"), "create_contact(email=email)", 0, Stage::Checking),
    right: main!("\
event client started()

shape Contact
  id: string

send create_contact(email: string): Contact  needs server

send book_call(email: string)  needs server
  let contact = create_contact(email=email)

component App
  on started
    book
  action book
    book_call(email=\"ana@example.com\")
"),
};
