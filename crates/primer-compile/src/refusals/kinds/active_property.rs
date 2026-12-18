#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A property other than `background-color`, `opacity` or `-primer-press-scale`
/// inside a style's `:active` part.
pub const ACTIVE_PROPERTY: Kind = Kind {
    id: "active.property",
    unit: Unit::Place,
    rule: "An `:active` part changes an element's look while pressed using only `background-color`, `opacity` and `-primer-press-scale`.",
    fix: "Change the look while pressed with `background-color`, `opacity` or `-primer-press-scale`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16
  background-color=#204080
  :active
    scale=0.97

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
    column
      box class=Card press=close
        text \"Continue\"
"), "scale", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16
  background-color=#204080
  :active
    -primer-press-scale=0.97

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
    column
      box class=Card press=close
        text \"Continue\"
"),
};
