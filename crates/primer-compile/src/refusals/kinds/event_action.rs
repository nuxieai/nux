#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 130;

/// An action an event runs whose last value is not the event's: `change` hands its action the text in the field.
pub const EVENT_ACTION: Kind = Kind {
    id: "event.action",
    unit: Unit::Place,
    rule: "The action an event runs takes the event's value last. `change` gives a `string`. `press` and `submit` give none.",
    fix: "Declare the action's last value as a `string`, such as `action rename(text: string)`, and write any values before it at the event: `change=rename`.",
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
      input id=\"name\" value=name change=send label=\"Username\"
"), "send", 1, Stage::Checking),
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
