#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 265;
pub(crate) const WRITTEN: &[&str] = &["CallParamUnknown", "CallParamTwice", "CallParamMissing"];

/// PROPOSED (UNIV-6819): a `call` that gives a parameter its send does not
/// declare, one twice, or leaves one out.
pub const TEST_CALL: Kind = Kind {
    id: "test.call",
    unit: Unit::Place,
    rule: "`call` names a send with steps beneath it and gives each parameter it takes that is not optional, by its name and once, with a value written out: `call book_call email=\"ana@example.com\"`.",
    fix: "Give each parameter the send declares, by its name and once, with a value written out.",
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
  call book_call email=\"ana@example.com\" address=\"ana@example.com\"
"), "main.test", "address", 0, Stage::Checking),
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
"),
};
