#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 66;

/// One event heard on two `on` lines.
pub const ON_TWICE: Kind = Kind {
    id: "on.twice",
    unit: Unit::Place,
    rule: "An event is heard once.",
    fix: "Keep one `on signed_up`, and do both things in the action beneath it.",
    wrong: wrong(main!("\
event client signed_up()

component App
  state seen = false
  on signed_up
    begin
  on signed_up
    note
  action begin
    exit
  action note
    seen = true
"), "on signed_up", 1, Stage::Checking),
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
