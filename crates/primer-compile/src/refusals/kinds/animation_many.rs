#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 374;

pub const ANIMATION_MANY: Kind = Kind {
    id: "animation.many",
    unit: Unit::Place,
    rule: "An element's `animation=` names one block.",
    fix: "Key every property in one block, or put the second animation on an element around this one.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4

keyframes grow
  50% padding-top=8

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
      text \"Saving…\" animation=\"breathe 1.6s infinite, grow 1.6s infinite\"
      button press=close
        text \"Close\"
"), ",", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4 padding-top=8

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
      text \"Saving…\" animation=\"breathe 1.6s infinite\"
      button press=close
        text \"Close\"
"),
};
