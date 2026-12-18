#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 442;

pub const GOAL_SEGMENT: Kind = Kind {
    id: "goal.segment",
    unit: Unit::Place,
    rule: "A goal measures an event, not a segment: segment goals are not supported.",
    fix: "Name the event to measure at the top of the root file instead: `goal \"$purchase_completed\" within 14d`.",
    wrong: wrong(
        main!("\
use app_opened from \"nux/app\"

goal segment \"pro\" within 14d

component App
  on app_opened
    begin
  action begin
    exit
"),
        "goal segment \"pro\" within 14d",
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
