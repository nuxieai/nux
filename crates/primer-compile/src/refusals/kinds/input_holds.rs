#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 120;

/// Words after an `input`'s tag, or elements beneath it: a field draws only its text.
pub const INPUT_HOLDS: Kind = Kind {
    id: "input.holds",
    unit: Unit::Place,
    rule: "An `input` holds no elements and takes no words after its tag. It shows its `value`, and its `placeholder` while that is empty.",
    fix: "Write the words as `placeholder=\"…\"` or `label=\"…\"` on the `input`, and put any element beside it in the `column` or `row` that holds it.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
    column
      input \"Username\" id=\"name\" value=name change=rename label=\"Username\"
"), "\"Username\"", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state sent = false
  action rename(text: string)
    name = text
  action send
    sent = true
  view
    column
      input id=\"name\" value=name change=rename label=\"Username\" placeholder=\"Username\"
"),
};
