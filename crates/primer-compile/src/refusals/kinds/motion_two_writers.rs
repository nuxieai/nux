#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 457;

/// An element has both a `transition=` and an `animation=` keying the same property.
pub const MOTION_TWO_WRITERS: Kind = Kind {
    id: "motion.two_writers",
    unit: Unit::Place,
    rule: "One property of an element is driven by either `transition=` or `animation=`, not both at once. Writing both on the same property causes two motion writers to compete.",
    fix: "Remove the overlapping property from `transition=` or from the `keyframes` block so each property has one writer.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes fade
  0% opacity=0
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
  state dim = false
  action flip
    dim = not dim
  view
    column
      box opacity=(dim ? 0.5 : 1) transition=\"opacity 200ms ease-out\" animation=\"fade 400ms ease-out\"
        text \"Hi\"
      button press=flip
        text \"Toggle\"
"), "animation=\"fade 400ms ease-out\"", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes fade
  0% opacity=0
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
  state dim = false
  action flip
    dim = not dim
  view
    column
      box opacity=(dim ? 0.5 : 1) transition=\"opacity 200ms ease-out\"
        text \"Hi\"
      button press=flip
        text \"Toggle\"
"),
};
