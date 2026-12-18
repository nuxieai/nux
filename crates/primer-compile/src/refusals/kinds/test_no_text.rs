#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 57;
pub(crate) const WRITTEN: &[&str] = &["NoText"];

/// PROPOSED: no document has an id for `expect text` on an element that
/// shows no text. An element's text is its own content, or the `text`
/// lines inside it joined with a space; one with neither has none, and a
/// test of its words would never pass (UNIV-6494).
pub const TEST_NO_TEXT: Kind = Kind {
    id: "test.no_text",
    unit: Unit::Place,
    rule: "`expect text` reads the text an element shows: the own words of a `text`, or the words of the `text` lines inside another element, joined with a space, or the text in an `input`.",
    fix: "Name an element that shows text, or check that the element is there with `expect has`.",
    wrong: wrong_in(tested!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    button id=\"close\" press=close label=\"Close\"
", "\
test \"it says close\"
  event started
  expect text \"close\" == \"Close\"
"), "main.test", "\"close\"", 0, Stage::Checking),
    right: tested!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    button id=\"close\" press=close
      text \"Close\"
", "\
test \"it says close\"
  event started
  expect text \"close\" == \"Close\"
"),
};
