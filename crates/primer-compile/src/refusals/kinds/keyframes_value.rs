#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 357;

pub const KEYFRAMES_VALUE: Kind = Kind {
    id: "keyframes.value",
    unit: Unit::Place,
    rule: "A frame's values are worked out when the file compiles: each is written out, or worked out from values written out, such as a call of a `fn`, and a color is one color in light and in dark.",
    fix: "Write the value out, as `opacity=0.4`, or work it out from values written out, as `opacity=faint()`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

derive faint = 0.4

keyframes breathe
  50% opacity=faint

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
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"
      button press=close
        text \"Close\"
"), "faint", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

fn faint(): number = 0.4

keyframes breathe
  50% opacity=faint()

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
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"
      button press=close
        text \"Close\"
"),
};
