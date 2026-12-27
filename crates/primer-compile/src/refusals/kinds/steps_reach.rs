#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 259;

/// PROPOSED (UNIV-6819): a step that reads or changes what belongs to the
/// person, or changes the components they see.
pub const STEPS_REACH: Kind = Kind {
    id: "steps.reach",
    unit: Unit::Place,
    rule: "Steps run on the server, apart from the person: they read only the send's parameters, their own `let`s, and the sends, sources, functions, shapes and enums in reach. They change no state, show no component, read no `derive`, resource, `app.open` or `since`, and make no `needs ui` / `needs client` send or source calls.",
    fix: "Pass what the steps need as a parameter of the send, and do what the person sees in the action that sends it.",
    wrong: wrong(main!("\
event client started()

shape Contact
  id: string

send book_call(email: string): Contact  needs server
  exit
  Contact(id=email)

component App
  mutation booked: Contact
  on started
    book
  action book
    send booked = book_call(email=\"ana@example.com\")
"), "exit", 0, Stage::Checking),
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
    exit
"),
};
