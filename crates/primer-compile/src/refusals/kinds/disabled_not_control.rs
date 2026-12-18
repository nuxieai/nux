#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 143;

/// PROPOSED: `disabled` on a tag that takes no press.
pub const DISABLED_NOT_CONTROL: Kind = Kind {
    id: "disabled.not_control",
    unit: Unit::Place,
    rule: "`disabled` goes on a `button`, an `input`, or a container with `role=\"button\"`: while it is true it takes no press.",
    fix: "Put `disabled` on the control it holds back, or leave it out.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 background-color=#151c1f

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
    column class=Card disabled=true
      button press=close
        text \"Close\"
"), "disabled", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16 background-color=#151c1f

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
    column class=Card
      button press=close disabled=false
        text \"Close\"
"),
};
