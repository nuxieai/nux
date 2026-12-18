#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 379;
pub(crate) const WRITTEN: &[&str] = &["MissingFrame"];

pub const KEYFRAMES_MISSING_FRAME: Kind = Kind {
    id: "keyframes.missing_frame",
    unit: Unit::Place,
    rule: "A block's first and last frame hold the element's own value of each property they leave out, which is written out; where the element's value is worked out as the view runs, the block writes those frames itself.",
    fix: "Add the block's first or last frame for the property, with the value it starts or ends at.",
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
  state busy = true
  view
    column
      text \"Saving…\" opacity=(busy ? 1 : 0.8) animation=\"breathe 1.6s infinite\"
      button press=close
        text \"Close\"
"), "\"breathe 1.6s infinite\"", 0, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  0% opacity=1
  50% opacity=0.4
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
  state busy = true
  view
    column
      text \"Saving…\" opacity=(busy ? 1 : 0.8) animation=\"breathe 1.6s infinite\"
      button press=close
        text \"Close\"
"),
};
