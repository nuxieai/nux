#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 189;
pub(crate) const READER: bool = true;

/// PROPOSED: a line of a test that is no step.
pub const TEST_UNKNOWN_STEP: Kind = Kind {
    id: "test.unknown_step",
    unit: Unit::Place,
    rule: "Each step of a test starts with `given`, `clock`, `event`, `tap`, `type`, `app`, `offline`, `online`, `on`, `expect`, `call`, `swipe`, `size`, `prefer` or `text-size`, or answers a send the program made: `create_contact answers id=\"c_1\"`, `create_contact fails \"timeout\"`.",
    fix: "Start the step with one of the test's words, or name a send and write `answers` or `fails` after it.",
    wrong: wrong_in(tested!("\
routes nav
  home \"/\"

event client started()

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
    button id=\"close\" press=close
      text \"Close\"
", "\
test \"it closes\"
  event started
  click \"close\"
"), "main.test", "click \"close\"", 0, Stage::Checking),
    right: tested!("\
routes nav
  home \"/\"

event client started()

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
    button id=\"close\" press=close
      text \"Close\"
", "\
test \"it closes\"
  event started
  tap \"close\"
"),
};
