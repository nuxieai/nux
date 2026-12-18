#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 369;

pub const ANIMATION_UNKNOWN: Kind = Kind {
    id: "animation.unknown",
    unit: Unit::Place,
    rule: "`animation=` names a `keyframes` block declared in the Experience, then how it plays.",
    fix: "Declare the block with `keyframes`, its name and its frames, or name a block that is declared.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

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
"), "breathe", 0, Stage::Checking),
    right: main!("\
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
  view
    column
      text \"Saving…\" animation=\"breathe 1.6s ease-in-out infinite\"
      button press=close
        text \"Close\"
"),
};
