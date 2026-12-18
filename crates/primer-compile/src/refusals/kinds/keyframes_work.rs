#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 358;

pub const KEYFRAMES_WORK: Kind = Kind {
    id: "keyframes.work",
    unit: Unit::Place,
    rule: "A `keyframes` line takes `work-start=` and `work-end=`, the part of the block that plays: each a time such as `200ms` or a percent such as `25%`, within the block, the start before the end.",
    fix: "Write `work-start=` and `work-end=` as times or percents within the block, the start first; a `keyframes` line takes only those, `fps=` and `quantize=`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes rise work-start=400ms
  0ms opacity=0
  300ms opacity=1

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
      text \"Welcome\" animation=\"rise\"
      button press=close
        text \"Close\"
"), "400ms", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes rise work-start=100ms
  0ms opacity=0
  300ms opacity=1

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
      text \"Welcome\" animation=\"rise\"
      button press=close
        text \"Close\"
"),
};
