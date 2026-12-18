#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 149;

/// PROPOSED: `checked=` anywhere but a radio (UNIV-6845).
pub const CHECKED_NOT_RADIO: Kind = Kind {
    id: "checked.not_radio",
    unit: Unit::Place,
    rule: "A choice of one from a few is radios in a radio group: a container with `role=\"radiogroup\"` and a `label`, holding a `button role=\"radio\"` for each choice, whose `checked=` says whether it is the chosen one. `checked` goes on a `button role=\"radio\"` and nowhere else.",
    fix: "Write the choice as radios in a radio group: `role=\"radio\"` on each `button` with its `checked=`, inside a container with `role=\"radiogroup\"` and a `label`.",
    wrong: wrong(main!("\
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
  state yearly = true
  action pick
    yearly = not yearly
  view
    column
      button checked=yearly press=pick
        text \"Yearly\"
      button press=close
        text \"Close\"
"), "checked", 0, Stage::Checking),
    right: main!("\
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
  state yearly = true
  action pick
    yearly = not yearly
  view
    column
      row role=\"radiogroup\" label=\"Plan\"
        button role=\"radio\" checked=yearly press=pick
          text \"Yearly\"
      button press=close
        text \"Close\"
"),
};
