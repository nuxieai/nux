#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 375;

pub const ANIMATION_BOUND: Kind = Kind {
    id: "animation.bound",
    unit: Unit::Place,
    rule: "`animation=` is quoted text written out: the one animation an element plays from when it is shown.",
    fix: "Write it as quoted text; to play an animation that repeats only some of the time, write an `if` with one element that plays it and one that does not.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4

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
  state busy = true
  view
    column
      text \"Saving…\" animation=(busy ? \"breathe 1.6s infinite\" : \"\")
      button press=close
        text \"Close\"
"), "busy ? \"breathe 1.6s infinite\" : \"\"", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4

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
  state busy = true
  view
    column
      if busy
        text \"Saving…\" animation=\"breathe 1.6s infinite\"
      else
        text \"Saving…\"
      button press=close
        text \"Close\"
"),
};
