#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 119;

/// An `input` with no `label=`: a screen reader has nothing to say for it.
pub const INPUT_UNNAMED: Kind = Kind {
    id: "input.unnamed",
    unit: Unit::Place,
    rule: "A screen reader says an `input`'s `label`. The text in it is what the person typed and names nothing.",
    fix: "Give it `label=\"…\"`, the words a screen reader says, such as `label=\"Username\"`.",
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
      input id=\"name\" value=name change=rename placeholder=\"Username\"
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
      input id=\"name\" value=name change=rename placeholder=\"Username\" label=\"Username\"
"),
};
