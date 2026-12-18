#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 447;

pub const GOAL_SYSTEM_EVENT: Kind = Kind {
    id: "goal.system_event",
    unit: Unit::Place,
    rule: "A goal cannot measure an internal lifecycle event that Nuxie writes for itself (`$experience_started`, `$experiment_exposure`, `$journey_leg_*`).",
    fix: "Measure an app or SDK outcome event instead, such as `goal \"$purchase_completed\" within 14d`.",
    wrong: wrong(
        main!("\
use app_opened from \"nux/app\"

goal \"$experiment_exposure\" within 14d

component App
  on app_opened
    begin
  action begin
    exit
"),
        "\"$experiment_exposure\"",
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
