#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 445;

pub const GOAL_MINUTE: Kind = Kind {
    id: "goal.minute",
    unit: Unit::Place,
    rule: "A goal's time limit must be a whole number of minutes.",
    fix: "Write the limit in whole minutes, hours, or days, such as `15m`, `24h`, or `14d`.",
    wrong: wrong(
        main!("\
use app_opened from \"nux/app\"

goal \"$purchase_completed\" within 30s

component App
  on app_opened
    begin
  action begin
    exit
"),
        "30s",
        0,
        Stage::Checking,
    ),
    right: main!("\
use app_opened from \"nux/app\"

goal \"$purchase_completed\" within 15m

component App
  on app_opened
    begin
  action begin
    exit
"),
};
