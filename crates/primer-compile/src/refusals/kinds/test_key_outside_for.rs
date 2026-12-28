#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 512;
pub(crate) const WRITTEN: &[&str] = &["KeyOutsideFor"];

/// `key=...` written on a test step whose target element is not inside any `for` loop.
pub const TEST_KEY_OUTSIDE_FOR: Kind = Kind {
    id: "test.key_outside_for",
    unit: Unit::Place,
    rule: "`key=...` selects a row inside a `for` loop and is only written when the targeted element sits inside a `for`.",
    fix: "Remove `key=...` from this test step, or move the targeted element inside a keyed `for` loop.",
    wrong: wrong_in(tested!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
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
test \"key outside for\"
  event started
  tap \"close\" key=\"a\"
  expect ended
"), "main.test", "\"a\"", 0, Stage::Checking),
    right: tested!("\
routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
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
test \"plain tap\"
  event started
  tap \"close\"
  expect ended
"),
};
