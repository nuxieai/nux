#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 376;
pub(crate) const WRITTEN: &[&str] = &["FollowedZeroDuration"];

pub const ANIMATION_DURATION: Kind = Kind {
    id: "animation.duration",
    unit: Unit::Place,
    rule: "An animation lasts some time: a block in percents takes its length from the first time `animation=` writes, and a block in times has its last frame's.",
    fix: "Write the duration after the block's name, as `animation=\"breathe 1.6s\"`.",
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
  view
    column
      text \"Saving…\" animation=\"breathe infinite\"
      button press=close
        text \"Close\"
"), "\"breathe infinite\"", 0, Stage::Checking),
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
  view
    column
      text \"Saving…\" animation=\"breathe 1.6s infinite\"
      button press=close
        text \"Close\"
"),
};
