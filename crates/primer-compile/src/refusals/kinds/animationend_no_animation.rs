#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 384;

pub const ANIMATIONEND_NO_ANIMATION: Kind = Kind {
    id: "animationend.no_animation",
    unit: Unit::Place,
    rule: "`animationend=` names the action an element runs when the animation it plays ends, so it goes on the element whose `animation=` plays that animation.",
    fix: "Move `animationend=` to the element whose `animation=` plays the animation, or give this element an `animation=` that plays once.",
    wrong: wrong(main!("\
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
    column animation=\"rise 300ms ease-out\"
      text \"Saving…\" animationend=reveal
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
