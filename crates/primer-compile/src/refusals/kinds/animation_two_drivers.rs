#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 458;

/// The same `keyframes` block played by both an element and an `animator`.
pub const ANIMATION_TWO_DRIVERS: Kind = Kind {
    id: "animation.two_drivers",
    unit: Unit::Place,
    rule: "A `keyframes` block in a component is driven either by an element (`animation=`) or by the component's `animator`, not both.",
    fix: "Drive the `keyframes` block from either the `animator` or the element, or split into two `keyframes` blocks.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  \"card\"
    0% opacity=0.6
    100% opacity=1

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
  animator
    layer main
      entry
        to idle
      state idle animation=\"pulse 400ms ease-out\"
  view
    column animation=\"pulse 400ms ease-out\"
      box id=\"card\"
        text \"Hi\"
"), "\"pulse 400ms ease-out\"", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes pulse
  \"card\"
    0% opacity=0.6
    100% opacity=1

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
  animator
    layer main
      entry
        to idle
      state idle animation=\"pulse 400ms ease-out\"
  view
    column
      box id=\"card\"
        text \"Hi\"
"),
};
