#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 112;

/// PROPOSED: no document has an id for a test with more devices than the
/// test runner plays. The runner's devices are a fixed array of
/// [`MAX_TEST_DEVICES`](crate::limits::MAX_TEST_DEVICES).
pub const TEST_DEVICES: Kind = Kind {
    id: "test.devices",
    unit: Unit::Place,
    rule: concat!(
        "A test plays one person on at most ",
        crate::limits::max_test_devices!(),
        " devices, the most the test runner plays: the one its first steps act on, and each one an `on` line names."
    ),
    fix: "Write a name the test already has for a device the person comes back to, or tell the other devices' story in a test of its own.",
    wrong: wrong_in(tested!(two_devices!(), "\
test \"it opens on every device\"
  event app_opened
  on ipad
  app opens
  on laptop
  app opens
  on tv
  app opens
  on watch
  app opens
  expect route none
"), "main.test", "watch", 0, Stage::Checking),
    right: tested!(two_devices!(), "\
test \"it opens on every device\"
  event app_opened
  on ipad
  app opens
  on laptop
  app opens
  on tv
  app opens
  expect route none
"),
};
