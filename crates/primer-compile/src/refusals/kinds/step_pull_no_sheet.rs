#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 427;

/// `pull sheet by <x> <y>` when no route in the program can present a
/// sheet.
pub const STEP_PULL_NO_SHEET: Kind = Kind {
    id: "step.pull_no_sheet",
    unit: Unit::Place,
    rule: "`pull sheet by <x> <y>` pulls a presented sheet, and no route row in this program presents one with `presentation=\"sheet\"`.",
    fix: "Remove `pull sheet`, or add a route row with `presentation=\"sheet\"`.",
    wrong: wrong(main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(close=exit)

component Home
  props
    close: action
  view
    column
      button id=\"close\" press=close
        text \"Close\"

take pulling
  event started
  pull sheet by 0 180
  tap \"close\"
  expect ended
"), "pull sheet by 0 180", 0, Stage::Checking),
    right: main!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(close=exit)  presentation=\"sheet\" swipe=\"close\"

component Home
  props
    close: action
  view
    column
      button id=\"close\" press=close
        text \"Close\"

take pulling
  event started
  pull sheet by 0 180
  tap \"close\"
  expect ended
"),
};
