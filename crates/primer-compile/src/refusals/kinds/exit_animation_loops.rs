#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 438;

pub const EXIT_ANIMATION_LOOPS: Kind = Kind {
    id: "exit-animation.loops",
    unit: Unit::Place,
    rule: "An exit animation plays once as the element leaves and never repeats or reverses: `-primer-exit-animation=` does not take `infinite` or `alternate`.",
    fix: "Remove `infinite` or `alternate` from `-primer-exit-animation=` so the exit plays once.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes fade_out
  0% opacity=1
  100% opacity=0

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
  state open = true
  view
    column
      if open
        text \"Leaving\" -primer-exit-animation=\"fade_out 300ms infinite\"
      button press=close
        text \"Close\"
"), "infinite", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes fade_out
  0% opacity=1
  100% opacity=0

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
  state open = true
  view
    column
      if open
        text \"Leaving\" -primer-exit-animation=\"fade_out 300ms\"
      button press=close
        text \"Close\"
"),
};
