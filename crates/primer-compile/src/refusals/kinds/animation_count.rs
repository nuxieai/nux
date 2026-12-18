#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 370;

pub const ANIMATION_COUNT: Kind = Kind {
    id: "animation.count",
    unit: Unit::Place,
    rule: "An animation plays once, or forever with `infinite`.",
    fix: "Write `infinite`, or leave the count out to play it once; to play it a few times, write its frames that many times over in one block.",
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
      text \"Saving…\" animation=\"breathe 1.6s 3\"
      button press=close
        text \"Close\"
"), "3", 0, Stage::Checking),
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
