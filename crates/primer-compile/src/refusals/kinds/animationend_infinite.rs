#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 383;

pub const ANIMATIONEND_INFINITE: Kind = Kind {
    id: "animationend.infinite",
    unit: Unit::Place,
    rule: "`animationend=` runs its action when the element's animation ends, and an animation with `infinite` plays forever and never ends: the animation an `animationend=` waits for plays once.",
    fix: "Leave `infinite` out of `animation=` so the animation plays once and ends, or leave out `animationend=`.",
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
  state ready = false
  action reveal
    ready = true
  view
    column
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\" animationend=reveal
      if ready
        text \"Your progress is saved.\"
      button press=close
        text \"Close\"
"), "animationend", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  from opacity=0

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
  state ready = false
  action reveal
    ready = true
  view
    column
      text \"Saving…\" animation=\"rise 300ms ease-out\" animationend=reveal
      if ready
        text \"Your progress is saved.\"
      button press=close
        text \"Close\"
"),
};
