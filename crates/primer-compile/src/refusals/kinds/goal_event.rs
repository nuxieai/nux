#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 446;

pub const GOAL_EVENT: Kind = Kind {
    id: "goal.event",
    unit: Unit::Place,
    rule: "A goal must name an event; the event name cannot be empty.",
    fix: "Write the event name in quotes, such as `goal \"$purchase_completed\" within 14d`.",
    wrong: wrong(
        main!("\
use app_opened from \"nux/app\"

goal \"\" within 14d

component App
  on app_opened
    begin
  action begin
    exit
"),
        "\"\"",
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
