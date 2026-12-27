#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 264;

/// PROPOSED (UNIV-6819): a step in the kind of test that does not take it:
/// `call` in a test that plays a person, or a person's step in a test
/// that starts with `call`.
pub const TEST_PLACE: Kind = Kind {
    id: "test.place",
    unit: Unit::Place,
    rule: "A test that plays a person runs the root component, with `event`, `tap`, `expect state` and the rest. A test that starts with `call` runs a send's steps: it names the send, then answers the calls those steps make with `answers` and `fails`, and checks what they send with `expect sent` and `expect not sent`.",
    fix: "Move the step to the kind of test that takes it.",
    wrong: wrong_in(tested!("\
event client started()

send post_message(text: string)  needs server

send book_call(email: string)  needs server
  post_message(text=email)

component App
  on started
    book
  action book
    book_call(email=\"ana@example.com\")
", "\
test \"booking tells sales\"
  call book_call email=\"ana@example.com\"
  event started
"), "main.test", "event started", 0, Stage::Checking),
    right: tested!("\
event client started()

send post_message(text: string)  needs server

send book_call(email: string)  needs server
  post_message(text=email)

component App
  on started
    book
  action book
    book_call(email=\"ana@example.com\")
", "\
test \"booking tells sales\"
  call book_call email=\"ana@example.com\"
  expect sent post_message text=\"ana@example.com\"
"),
};
