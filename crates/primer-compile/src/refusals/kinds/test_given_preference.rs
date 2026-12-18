#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 109;
pub(crate) const WRITTEN: &[&str] = &["GivenPreference"];

/// A `given` of whether the person asked the device for less motion,
/// `nux/app`'s `device.prefersReducedMotion`: `prefer prefers-reduced-motion`
/// sets it, so one preference has one way in.
pub const TEST_GIVEN_PREFERENCE: Kind = Kind {
    id: "test.given_preference",
    unit: Unit::Place,
    rule: "Whether the person asked the device for less motion is set in a test by `prefer prefers-reduced-motion reduce` and `prefer prefers-reduced-motion no-preference`.",
    fix: "Write `prefer prefers-reduced-motion reduce` or `prefer prefers-reduced-motion no-preference` in place of `given device.prefersReducedMotion = …`.",
    wrong: wrong_in(tested!("\
use device from \"nux/app\"

routes nav
  home \"/\"

event client opened()

component App
  derive calm = device.prefersReducedMotion
  on opened
    start
  action start
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(calm=calm)

component Home
  props
    calm: boolean
  view
    text (calm ? \"Still\" : \"Moving\") id=\"status\"
", "\
test \"less motion\"
  given device.prefersReducedMotion = true
  event opened
  expect text \"status\" == \"Still\"
"), "main.test", "device.prefersReducedMotion", 0, Stage::Checking),
    right: tested!("\
use device from \"nux/app\"

routes nav
  home \"/\"

event client opened()

component App
  derive calm = device.prefersReducedMotion
  on opened
    start
  action start
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(calm=calm)

component Home
  props
    calm: boolean
  view
    text (calm ? \"Still\" : \"Moving\") id=\"status\"
", "\
test \"less motion\"
  prefer prefers-reduced-motion reduce
  event opened
  expect text \"status\" == \"Still\"
"),
};
