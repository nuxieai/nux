#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 421;
pub(crate) const WRITTEN: &[&str] = &["StepPacingWord"];

/// A pacing word (`hold=`, `duration=`, `from=`, `at=`) written on a
/// step it means nothing to, or written twice on the same step.
pub const STEP_PACING_WORD: Kind = Kind {
    id: "step.pacing_word",
    unit: Unit::Place,
    rule: "Each pacing word applies only to steps that use it, and may be written at most once on a step: `hold=` on `tap` and `press`, `duration=` on `swipe`, `flick`, `scroll`, `drag`, `pull sheet` and `type`, `from=` on steps that put a finger on an element, and `at=` on any step of a `take`.",
    fix: "Remove the pacing word or replace it with one this step takes.",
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
  tap \"close\" duration=300ms
  expect ended
"), "duration=300ms", 0, Stage::Checking),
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
  tap \"close\" hold=300ms
  expect ended
"),
};
