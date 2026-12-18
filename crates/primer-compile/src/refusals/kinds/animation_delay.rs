#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 373;

pub const ANIMATION_DELAY: Kind = Kind {
    id: "animation.delay",
    unit: Unit::Place,
    rule: "A delay is the time before the first play starts, `0ms` or more.",
    fix: "Write a delay of `0ms` or more; to start partway through, begin the block with the frame to start at.",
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
  view
    column
      text \"Welcome\" animation=\"rise 300ms ease-out -100ms\"
      button press=close
        text \"Close\"
"), "-100ms", 0, Stage::Checking),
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
  view
    column
      text \"Welcome\" animation=\"rise 300ms ease-out 100ms\"
      button press=close
        text \"Close\"
"),
};
