#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 443;

pub const GOAL_WITHIN: Kind = Kind {
    id: "goal.within",
    unit: Unit::Place,
    rule: "A `goal` line requires `within` and a time limit after the event name.",
    fix: "Add `within` and a duration after the event name: `goal \"$purchase_completed\" within 14d`.",
    wrong: wrong(
        main!("\
use app_opened from \"nux/app\"

goal \"$purchase_completed\"

component App
  on app_opened
    begin
  action begin
    exit
"),
        "goal \"$purchase_completed\"",
        0,
        Stage::Checking,
    ),
    right: main!("\
use app_opened from \"nux/app\"

goal \"$purchase_completed\" within 14d

component App
  on app_opened
    begin
  action begin
    exit
"),
};
