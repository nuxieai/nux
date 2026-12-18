#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

/// A style with an `:active` part placed on an element that cannot be pressed.
pub const ACTIVE_NOT_PRESSABLE: Kind = Kind {
    id: "active.not_pressable",
    unit: Unit::Place,
    rule: "A style with an `:active` part goes on an element that can be pressed, such as one with `press=`, a `button`, a `scroll`, an `input` or a swipeable element.",
    fix: "Give the element `press=` naming an action, or use a style without `:active`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16
  background-color=#204080
  :active
    opacity=0.85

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
      box class=Card
        text \"Plan\"
      button press=close
        text \"Close\"
"), "class=Card", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

style Card
  padding=16
  background-color=#204080
  :active
    opacity=0.85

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
        text \"Plan\"
      button press=close
        text \"Close\"
"),
};
