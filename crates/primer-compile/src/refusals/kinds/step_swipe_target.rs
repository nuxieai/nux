#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 424;
pub(crate) const WRITTEN: &[&str] = &["StepSwipeTarget"];

/// `swipe "<id>" left` or `swipe "<id>" right` targeting an element
/// that has no `swipeleft=` or `swiperight=` handler.
pub const STEP_SWIPE_TARGET: Kind = Kind {
    id: "step.swipe_target",
    unit: Unit::Place,
    rule: "`swipe \"<id>\" right` runs that element's `swiperight=`, and `swipe \"<id>\" left` runs its `swipeleft=`; the named element must have that handler.",
    fix: "Add `swiperight=<action>` or `swipeleft=<action>` to the element, or remove the swipe step.",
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
      box id=\"card\"
        text \"Offer\"
      button id=\"close\" press=close
        text \"Close\"

take swiping
  event started
  swipe \"card\" right
  tap \"close\"
  expect ended
"), "\"card\"", 1, Stage::Checking),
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
      Home(close=exit)

component Home
  props
    close: action
  view
    column
      box id=\"card\" swiperight=close
        text \"Offer\"
      button id=\"close\" press=close
        text \"Close\"

take swiping
  event started
  swipe \"card\" right
  expect ended
"),
};
