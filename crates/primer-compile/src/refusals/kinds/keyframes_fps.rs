#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 359;

pub const KEYFRAMES_FPS: Kind = Kind {
    id: "keyframes.fps",
    unit: Unit::Place,
    rule: "`fps=` on a `keyframes` line is the block's frame rate, a whole number of frames a second of 1 or more, such as `fps=12`: its times land on whole frames of it. `quantize=` is `true` or `false`.",
    fix: "Write `fps=` as a whole number of 1 or more, such as `fps=12`, or leave it off for a frame a millisecond.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes wobble fps=12.5 quantize=true
  0ms rotate=-4
  250ms rotate=4
  500ms rotate=-4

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
      text \"Welcome\" animation=\"wobble infinite\"
      button press=close
        text \"Close\"
"), "12.5", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes wobble fps=12 quantize=true
  0ms rotate=-4
  250ms rotate=4
  500ms rotate=-4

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
      text \"Welcome\" animation=\"wobble infinite\"
      button press=close
        text \"Close\"
"),
};
