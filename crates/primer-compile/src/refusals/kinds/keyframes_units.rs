#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 380;

pub const KEYFRAMES_UNITS: Kind = Kind {
    id: "keyframes.units",
    unit: Unit::Place,
    rule: "A length an animation keys eases from one key to the next in one unit: every key in points or every key as a percent, with the element's own value where a frame is left to it.",
    fix: "Write every key of the property in points, or every key as a percent, and the element's own value in that unit where the block leaves a frame to it.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes slide
  0% padding-left=10
  100% padding-left=\"50%\"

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
      text \"Saving…\" animation=\"slide 300ms infinite\"
      button press=close
        text \"Close\"
"), "\"slide 300ms infinite\"", 0, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes slide
  0% padding-left=10
  100% padding-left=60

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
      text \"Saving…\" animation=\"slide 300ms infinite\"
      button press=close
        text \"Close\"
"),
};
