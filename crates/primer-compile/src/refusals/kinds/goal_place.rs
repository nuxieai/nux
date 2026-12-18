#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 441;
pub(crate) const WRITTEN: &[&str] = &["GoalPlaceComponent", "GoalPlaceFile", "GoalPlaceSecond", "GoalPlaceTestFile"];

pub const GOAL_PLACE: Kind = Kind {
    id: "goal.place",
    unit: Unit::Place,
    rule: "An Experience has at most one `goal` line, written at the top of the root file.",
    fix: "Keep one `goal \"<event>\" within <duration>` line at the top of the root file, and remove any others.",
    wrong: wrong(
        main!("\
use app_opened from \"nux/app\"

goal \"$purchase_completed\" within 14d
goal \"trial_started\" within 7d

component App
  on app_opened
    begin
  action begin
    exit
"),
        "goal \"trial_started\" within 7d",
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
