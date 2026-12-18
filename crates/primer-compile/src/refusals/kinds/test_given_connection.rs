#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 108;
pub(crate) const WRITTEN: &[&str] = &["GivenConnection"];

/// A `given` of whether the person's device has a connection,
/// `nux/app`'s `device` whole or a field of it: the steps `offline` and
/// `online` set it, and also cut and restore what the device can send, so
/// one fact has one way in (UNIV-7068).
pub const TEST_GIVEN_CONNECTION: Kind = Kind {
    id: "test.given_connection",
    unit: Unit::Place,
    rule: "Whether the person's device has a connection is set in a test by the steps `offline` and `online`, which also cut and restore what the device can send.",
    fix: "Write `offline` or `online` as its own step in place of `given device.onLine = …`.",
    wrong: wrong_in(tested!("\
use device from \"nux/app\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    start
  action start
    if device.onLine
      nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
", "\
test \"with no connection nothing opens\"
  given device.onLine = false
  event opened
  expect route none
"), "main.test", "device.onLine", 0, Stage::Checking),
    right: tested!("\
use device from \"nux/app\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    start
  action start
    if device.onLine
      nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
", "\
test \"with no connection nothing opens\"
  offline
  event opened
  expect route none
"),
};
