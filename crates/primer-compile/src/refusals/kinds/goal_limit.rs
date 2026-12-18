#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 444;

pub const GOAL_LIMIT: Kind = Kind {
    id: "goal.limit",
    unit: Unit::Place,
    rule: "A goal's time limit must be greater than zero and at most 90 days.",
    fix: "Write a time limit between `1m` and `90d`, such as `goal \"$purchase_completed\" within 14d`.",
    wrong: wrong(
        main!("\
use app_opened from \"nux/app\"

goal \"$purchase_completed\" within 91d

component App
  on app_opened
    begin
  action begin
    exit
"),
        "91d",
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
