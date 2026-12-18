#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const WRITTEN: &[&str] = &["PersonTestFile"];

/// A `person` written in a test file (`.test.pr`).
/// A test file holds tests, never named people for Play.
pub const PERSON_TEST_FILE: Kind = Kind {
    id: "person.test_file",
    unit: Unit::Place,
    rule: "A test file holds tests, never `person` blocks: a `person` is written at the top of the Experience's root file.",
    fix: "Move the `person` out of the test file to the Experience's root file.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
use access from \"nuxie/person\"

routes nav
  card \"/\"

event client opened()

component App
  resource pro = access(\"pro\")
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(paid=pro)

component Card
  props
    paid: boolean
  view
    if paid
      text \"Pro\"
    else
      text \"Free\"
" }, File { path: "main.test.pr", text: "\
person \"Subscriber\"
  given pro = true
" }], "main.test", "person \"Subscriber\"", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
use access from \"nuxie/person\"

routes nav
  card \"/\"

event client opened()

component App
  resource pro = access(\"pro\")
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(paid=pro)

component Card
  props
    paid: boolean
  view
    if paid
      text \"Pro\"
    else
      text \"Free\"

person \"Subscriber\"
  given pro = true
" }, File { path: "main.test.pr", text: "\
test \"a subscriber sees pro\"
  given pro = true
  event opened
  expect route card
" }],
};
