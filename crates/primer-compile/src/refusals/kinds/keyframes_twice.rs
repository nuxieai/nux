#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 346;

pub const KEYFRAMES_TWICE: Kind = Kind {
    id: "keyframes.twice",
    unit: Unit::Place,
    rule: "A `keyframes` block has a name no other block of the Experience has: `animation=` names it from any file.",
    fix: "Rename one of the two blocks, and the `animation=` that plays it.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4

keyframes breathe
  50% opacity=0.6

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
"), "breathe", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4

keyframes fade
  50% opacity=0.6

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
