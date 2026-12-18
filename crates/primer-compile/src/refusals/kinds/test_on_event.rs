#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 113;
pub(crate) const WRITTEN: &[&str] = &["OnHeardEvent"];

/// PROPOSED: no document has an id for the root's `on` line written as a
/// step of a test. In a test `on` names a device; an author who has just
/// written `on signed_up` in the root may write it there.
pub const TEST_ON_EVENT: Kind = Kind {
    id: "test.on_event",
    unit: Unit::Place,
    rule: "In a test, `on` names one of the person's devices, `on ipad`. An event the root hears happens with a step of its own: `event` and the event's name, `event signed_up`, with its values by name.",
    fix: "Write the event as a step of its own: `event` and its name, `event signed_up`, with its values by name.",
    wrong: wrong_in(tested!("\
event client signed_up()

component App
  state seen = false
  on signed_up
    begin
  action begin
    seen = true
    exit
", "\
test \"it ends\"
  on signed_up
  expect ended
"), "main.test", "on signed_up", 0, Stage::Checking),
    right: tested!("\
event client signed_up()

component App
  state seen = false
  on signed_up
    begin
  action begin
    seen = true
    exit
", "\
test \"it ends\"
  event signed_up
  expect ended
"),
};
