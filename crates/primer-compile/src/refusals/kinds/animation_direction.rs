#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 371;

pub const ANIMATION_DIRECTION: Kind = Kind {
    id: "animation.direction",
    unit: Unit::Place,
    rule: "An animation plays forward, and with `alternate` every second play runs backward.",
    fix: "Write the block's frames in the other order and play it forward, or write `alternate`.",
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
      text \"Welcome\" animation=\"rise 300ms reverse\"
      button press=close
        text \"Close\"
"), "reverse", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  0% opacity=1
  100% opacity=0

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
      text \"Welcome\" animation=\"rise 300ms\"
      button press=close
        text \"Close\"
"),
};
