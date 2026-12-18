#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 111;

/// PROPOSED: no document has an id for an `on` line nothing acts after.
/// The build plan's job D: `on <name>` with no step after it that acts or
/// expects does nothing.
pub const TEST_ON_ALONE: Kind = Kind {
    id: "test.on_alone",
    unit: Unit::Place,
    rule: "`on` names the device the steps after it act on, so a step that acts on that device or expects something of it follows before the next `on` or the end of the test. `clock` moves the person's clock, not a device.",
    fix: "Write what happens on that device after the line, such as `app opens`, or remove the line.",
    wrong: wrong_in(tested!(two_devices!(), "\
test \"closed on her phone, her iPad does not ask\"
  event app_opened
  tap \"close\"
  on ipad
"), "main.test", "on ipad", 0, Stage::Checking),
    right: tested!(two_devices!(), "\
test \"closed on her phone, her iPad does not ask\"
  event app_opened
  tap \"close\"
  on ipad
  app opens
  event app_opened
  expect route none
"),
};
