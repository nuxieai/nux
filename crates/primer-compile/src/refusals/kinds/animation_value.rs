#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 377;

pub const ANIMATION_VALUE: Kind = Kind {
    id: "animation.value",
    unit: Unit::Place,
    rule: "`animation=` is the block's name, then any of a duration, a curve, a delay, `infinite` and `alternate`, separated by spaces; the first time is the duration and the second the delay.",
    fix: "Write the block's name, then a duration such as `1.6s`, a curve such as `ease-in-out`, a delay such as `200ms`, `infinite` and `alternate`, each at most once.",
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
  view
    column
      text \"Saving…\" animation=\"breathe 1.6s paused infinite\"
      button press=close
        text \"Close\"
"), "paused", 0, Stage::Checking),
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
      text \"Saving…\" animation=\"breathe 1.6s infinite\"
      button press=close
        text \"Close\"
"),
};
