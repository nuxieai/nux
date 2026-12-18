#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 372;

pub const ANIMATION_FILL: Kind = Kind {
    id: "animation.fill",
    unit: Unit::Place,
    rule: "During its delay an animation holds its first frame, and after a single play the element returns to its own values.",
    fix: "Leave the fill mode out, and give the element as its own the values it holds after the animation finishes.",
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
      text \"Welcome\" animation=\"rise 300ms forwards\"
      button press=close
        text \"Close\"
"), "forwards", 0, Stage::Checking),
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
      text \"Welcome\" opacity=1 animation=\"rise 300ms\"
      button press=close
        text \"Close\"
"),
};
