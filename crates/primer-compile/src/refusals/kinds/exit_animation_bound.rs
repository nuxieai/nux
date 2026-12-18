#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 439;

pub const EXIT_ANIMATION_BOUND: Kind = Kind {
    id: "exit-animation.bound",
    unit: Unit::Place,
    rule: "`-primer-exit-animation=` is quoted text written out: the one-shot animation an element plays as it leaves.",
    fix: "Write `-primer-exit-animation=` as quoted text; to pick between exits, put each one on its own side of an `if` or `match`.",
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
  state fast = false
  view
    column
      if open
        text \"Leaving\" -primer-exit-animation=(fast ? \"fade_out 150ms\" : \"fade_out 300ms\")
      button press=close
        text \"Close\"
"), "fast ? \"fade_out 150ms\" : \"fade_out 300ms\"", 0, Stage::Checking),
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
  state fast = false
  view
    column
      if open
        text \"Leaving\" -primer-exit-animation=\"fade_out 300ms\"
      button press=close
        text \"Close\"
"),
};
