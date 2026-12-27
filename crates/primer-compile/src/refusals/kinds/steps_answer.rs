#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 260;

/// PROPOSED (UNIV-6819): steps of a send with an answer type that end with
/// no value of that type.
pub const STEPS_ANSWER: Kind = Kind {
    id: "steps.answer",
    unit: Unit::Place,
    rule: "A send with an answer type ends its steps with the value it answers, on a line of its own, of that type: `contact`. A choice of it is a value on that line: `vip ? first : second`.",
    fix: "End the steps with a value of the answer type, on a line of its own.",
    wrong: wrong(main!("\
event client started()

shape Contact
  id: string

send book_call(email: string): Contact  needs server
  email

component App
  mutation booked: Contact
  on started
    book
  action book
    send booked = book_call(email=\"ana@example.com\")
"), "email", 1, Stage::Checking),
    right: main!("\
event client started()

shape Contact
  id: string

send book_call(email: string): Contact  needs server
  Contact(id=email)

component App
  mutation booked: Contact
  on started
    book
  action book
    send booked = book_call(email=\"ana@example.com\")
"),
};
