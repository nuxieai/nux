#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 368;

pub const EASING_VALUE: Kind = Kind {
    id: "easing.value",
    unit: Unit::Place,
    rule: "A curve is `ease`, `linear`, `ease-in`, `ease-out`, `ease-in-out`, `step-end` or `cubic-bezier(x1, y1, x2, y2)`, its two x values from 0 to 1.",
    fix: "Write one of those curves; for steps, write a frame for each step and give each `animation-timing-function=\"step-end\"`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes tick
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
      text \"Saving…\" animation=\"tick 1s steps(4) infinite\"
      button press=close
        text \"Close\"
"), "steps(4)", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes tick
  0% opacity=0 animation-timing-function=\"step-end\"
  25% opacity=0.25 animation-timing-function=\"step-end\"
  50% opacity=0.5 animation-timing-function=\"step-end\"
  75% opacity=0.75 animation-timing-function=\"step-end\"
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
      text \"Saving…\" animation=\"tick 1s infinite\"
      button press=close
        text \"Close\"
"),
};
