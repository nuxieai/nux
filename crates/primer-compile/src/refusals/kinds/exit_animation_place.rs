#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 440;

pub const EXIT_ANIMATION_PLACE: Kind = Kind {
    id: "exit-animation.place",
    unit: Unit::Place,
    rule: "`-primer-exit-animation=` plays when an element leaves the view, so it goes on an element inside an `if`, `match` or `for`, or at the root of a used non-route component. For route enter/exit choreography, use `animation-timeline=\"-primer-presentation\"`.",
    fix: "Put `-primer-exit-animation=` on an element inside an `if`, `match` or `for`, or at the root of a used component; for route enter/exit choreography, drive `animation=` with `animation-timeline=\"-primer-presentation\"`.",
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
      text \"Always here\" -primer-exit-animation=\"fade_out 300ms\"
      button press=close
        text \"Close\"
"), "\"fade_out 300ms\"", 0, Stage::Checking),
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
