#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 381;

pub const ANIMATION_PLACEMENT: Kind = Kind {
    id: "animation.placement",
    unit: Unit::Place,
    rule: "Where a used component's top element sits among the elements around it is decided where the component is used: an animation on that element keys its look, and not its margins, `flex-grow` or `flex-shrink`.",
    fix: "Play the animation on a `box` around the use of the component, which places it, or key the property on an element inside the component's top element.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes swell
  50% flex-grow=2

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
      Bar()
      button press=close
        text \"Close\"

component Bar
  view
    box height=4 background-color=\"#3366ff\" flex-grow=1 animation=\"swell 1s infinite\"
"), "\"swell 1s infinite\"", 0, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes swell
  50% flex-grow=2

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
      box flex-grow=1 animation=\"swell 1s infinite\"
        Bar()
      button press=close
        text \"Close\"

component Bar
  view
    box height=4 background-color=\"#3366ff\"
"),
};
