#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 347;

pub const KEYFRAMES_MIXED: Kind = Kind {
    id: "keyframes.mixed",
    unit: Unit::Place,
    rule: "A block's frames, under every heading, are all percents of its length or all times from its start, never both; `from` is `0%` and `to` is `100%`.",
    fix: "Write every frame of the block as a percent, or every frame as a time.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  0% opacity=0
  300ms opacity=1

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
      text \"Welcome\" animation=\"rise\"
      button press=close
        text \"Close\"
"), "300ms", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

keyframes rise
  0ms opacity=0
  300ms opacity=1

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
      text \"Welcome\" animation=\"rise\"
      button press=close
        text \"Close\"
"),
};
