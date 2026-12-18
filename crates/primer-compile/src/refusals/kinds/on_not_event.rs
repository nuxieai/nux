#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 67;

/// An `on` line whose name no `event` line declares.
pub const ON_NOT_EVENT: Kind = Kind {
    id: "on.not_event",
    unit: Unit::Place,
    rule: "`on` hears an event: a name an `event` line declares, in this file or one it uses.",
    fix: "Declare it, `event client signed_up()`, or `use` it from the library that does.",
    wrong: wrong(main!("\
component App
  state seen = false
  on signed_up
    begin
  action begin
    seen = true
"), "signed_up", 0, Stage::Checking),
    right: main!("\
event client signed_up()

component App
  state seen = false
  on signed_up
    begin
  action begin
    seen = true
"),
};
