#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 115;
pub(crate) const WRITTEN: &[&str] = &["EventValueUnknown", "EventValueTwice", "EventValueMissing"];

/// A test's `event` step that names no event the root hears, or that
/// gives the event's values otherwise than by name.
pub const TEST_UNKNOWN_EVENT: Kind = Kind {
    id: "test.unknown_event",
    unit: Unit::Place,
    rule: "A test's `event` step names an event the root hears, with that event's values by name.",
    fix: "Hear it in the root, `on signed_up` with its action beneath, or name an event the root hears.",
    wrong: wrong_in(tested!("\
event client signed_up(plan: string)

component App
  state chosen = \"\"
  on signed_up
    begin
  action begin(plan: string)
    chosen = plan
    exit
", "\
test \"it starts\"
  event finished plan=\"free\"
  expect ended
"), "main.test", "finished", 0, Stage::Checking),
    right: tested!("\
event client signed_up(plan: string)

component App
  state chosen = \"\"
  on signed_up
    begin
  action begin(plan: string)
    chosen = plan
    exit
", "\
test \"it starts\"
  event signed_up plan=\"free\"
  expect ended
"),
};
