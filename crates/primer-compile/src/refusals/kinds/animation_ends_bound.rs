#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 382;

pub const ANIMATION_ENDS_BOUND: Kind = Kind {
    id: "animation.ends_bound",
    unit: Unit::Place,
    rule: "An animation that plays once gives each property it keys back to the element's own value at its end, so that value is written out.",
    fix: "Write `infinite`, or write the property's value out on the element.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  0% opacity=0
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
      text \"Saving…\" opacity=(busy ? 1 : 0.8) animation=\"rise 300ms\"
      button press=close
        text \"Close\"
"), "\"rise 300ms\"", 0, Stage::Writing),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  0% opacity=0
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
      text \"Saving…\" opacity=1 animation=\"rise 300ms\"
      button press=close
        text \"Close\"
"),
};
