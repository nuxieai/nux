#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 385;

pub const ANIMATIONEND_SPELLING: Kind = Kind {
    id: "animationend.spelling",
    unit: Unit::Place,
    rule: "An element runs an action when the animation it plays ends with `animationend=`, which names the action, as `animationend=reveal`.",
    fix: "Write `animationend=`.",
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
    column
      text \"Saving…\" animation=\"rise 300ms ease-out\" ended=reveal
      if ready
        text \"Your progress is saved.\"
      button press=close
        text \"Close\"
"), "ended", 0, Stage::Checking),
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
