#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 422;

/// A pacing duration of zero (`wait 0s`, `hold=0ms`, `duration=0ms`),
/// a `tap` held as long as a long press or a `press` held shorter
/// (`take_clock::PRESS_HOLD_MS`), a `from=` share outside `0` to `1`, or
/// a `swipe` share outside `(0, 1]`.
pub const STEP_PACING_VALUE: Kind = Kind {
    id: "step.pacing_value",
    unit: Unit::Place,
    rule: "`wait`, `hold=` and `duration=` take a length of time above zero; a `tap` lifts before a long press, 500ms, and a `press` holds at least that long; `from=` takes two shares from 0 to 1; a `swipe` share is above 0 and at most 1.",
    fix: "Write a length of time above zero for `wait`, `hold=` and `duration=`, under 500ms for a `tap`'s `hold=` (write `press` for longer) and at least 500ms for a `press`'s, two numbers from 0 to 1 for `from=`, and a share above 0 up to 1 for `swipe`.",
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
  wait 0s
  tap \"close\"
  expect ended
"), "0s", 0, Stage::Checking),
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
  wait 500ms
  tap \"close\"
  expect ended
"),
};
