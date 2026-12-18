#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 118;

/// An `input` with no `change=`: the person types and no state changes.
pub const INPUT_CHANGE: Kind = Kind {
    id: "input.change",
    unit: Unit::Place,
    rule: "An `input` runs its `change=` action on every edit, with the text now in it. That action is how typed text reaches a state.",
    fix: "Give it `change=` with an action whose last value is a `string`, and write that value to the state `value=` reads: `change=rename`, with `action rename(text: string)` and `name = text` beneath it.",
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
      input id=\"name\" value=name label=\"Username\"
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
      input id=\"name\" value=name change=rename label=\"Username\"
"),
};
