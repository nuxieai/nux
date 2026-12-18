#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const WRITTEN: &[&str] = &["PreviewTestFile"];

/// PROPOSED (UNIV-8102): a `preview` written in a test file (`.test.pr`).
/// A test file holds tests, never previews.
pub const PREVIEW_TEST_FILE: Kind = Kind {
    id: "preview.test_file",
    unit: Unit::Place,
    rule: "A test file holds tests, never previews: a `preview` is written at the top of the file that declares its component.",
    fix: "Move the `preview` out of the test file to the file that declares its component.",
    wrong: wrong_in(&[File { path: "main.pr", text: "\
use Card from \"card\"

routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(name=\"Yearly\")
" }, File { path: "card.pr", text: "\
component Card
  props
    name: string
  view
    text name
" }, File { path: "main.test.pr", text: "\
preview \"Yearly\"
  Card(name=\"Yearly\")
" }], "main.test", "preview \"Yearly\"", 0, Stage::Checking),
    right: &[File { path: "main.pr", text: "\
use Card from \"card\"

routes nav
  card \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"card\"))
  view
    for e in stack(nav) key=e.id
      Card(name=\"Yearly\")
" }, File { path: "card.pr", text: "\
component Card
  props
    name: string
  view
    text name

preview \"Yearly\"
  Card(name=\"Yearly\")
" }, File { path: "main.test.pr", text: "\
test \"opens the card\"
  event opened
  expect route card
" }],
};
