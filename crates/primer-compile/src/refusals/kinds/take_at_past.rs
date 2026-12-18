#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 423;
pub(crate) const WRITTEN: &[&str] = &["TakeAtPast"];

/// `at=<time>` earlier than the moment the take's own clock has
/// already reached by that step.
pub const TAKE_AT_PAST: Kind = Kind {
    id: "take.at_past",
    unit: Unit::Place,
    rule: "`at=` places a step at a moment on the take's own clock that is no earlier than the moment the previous steps have already reached.",
    fix: "Write a moment at or after the time the take has reached, or remove `at=`.",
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

take closing
  event started
  wait 2s
  tap \"close\" at=1s
  expect ended
"), "at=1s", 0, Stage::Checking),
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
      button id=\"close\" press=close
        text \"Close\"

take closing
  event started
  wait 2s
  tap \"close\" at=2s
  expect ended
"),
};
