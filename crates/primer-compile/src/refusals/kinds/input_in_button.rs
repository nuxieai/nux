#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 121;

/// A control (`input`, `toggle`, `slider`, or `select`) inside an element that is pressed: two things claim the tap.
pub const INPUT_IN_BUTTON: Kind = Kind {
    id: "input.in_button",
    unit: Unit::Place,
    rule: "An `input`, `toggle`, `slider` or `select` sits outside every element that is pressed.",
    fix: "Put the control beside the `button`, in a `row` or `column` that holds both.",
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
      button press=send label=\"Send\"
        input id=\"name\" value=name change=rename label=\"Username\"
"), "input", 0, Stage::Checking),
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
      row
        input id=\"name\" value=name change=rename label=\"Username\"
        button press=send label=\"Send\"
"),
};
