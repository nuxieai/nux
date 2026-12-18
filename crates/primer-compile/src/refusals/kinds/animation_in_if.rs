#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 378;

pub const ANIMATION_IN_IF: Kind = Kind {
    id: "animation.in_if",
    unit: Unit::Place,
    rule: "An animation starts when its component is shown, so one that plays once goes on an element the component always shows; an element an `if` or a `match` shows plays its animation forever, with `infinite`.",
    fix: "Write `infinite`, or put the animation on an element outside the `if` or `match`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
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
  state busy = true
  view
    column
      if busy
        text \"Saving…\" animation=\"rise 300ms\"
      button press=close
        text \"Close\"
"), "\"rise 300ms\"", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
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
  state busy = true
  view
    column
      if busy
        text \"Saving…\" animation=\"rise 300ms infinite\"
      button press=close
        text \"Close\"
"),
};
