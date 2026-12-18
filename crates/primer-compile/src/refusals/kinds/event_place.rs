#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 68;

/// An `event` with no side written after the word.
pub const EVENT_PLACE: Kind = Kind {
    id: "event.place",
    unit: Unit::Place,
    rule: "An `event` line says where it happens, first and once: `event client`, `event server`, or `event web`.",
    fix: "Write `event client signed_up()` for an event the app sends, `event server` for one the server receives, or `event web` for hosted web URL entry.",
    wrong: wrong(main!("\
event signed_up()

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
