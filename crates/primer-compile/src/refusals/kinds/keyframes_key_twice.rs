#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 349;

pub const KEYFRAMES_KEY_TWICE: Kind = Kind {
    id: "keyframes.key_twice",
    unit: Unit::Place,
    rule: "A property of an element has one value at each time of a block; two frames at one time may key other properties.",
    fix: "Remove one of the two keys, or move it to another time.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4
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
"), "opacity", 1, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes breathe
  50% opacity=0.4
  75% opacity=0.6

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
