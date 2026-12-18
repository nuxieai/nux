#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 448;

pub const GOAL_REMOVED: Kind = Kind {
    id: "goal.removed",
    unit: Unit::Place,
    rule: "`nuxie/goals` and `goal(...)` calls were removed; an Experience's goal is one line at the top of the root file.",
    fix: "Remove `use goal from \"nuxie/goals\"` and any `goal(...)` calls, and write `goal \"$purchase_completed\" within 14d` at the top of the root file.",
    wrong: wrong(
        main!("\
use app_opened from \"nux/app\"
use goal from \"nuxie/goals\"

component App
  on app_opened
    begin
  action begin
    goal(\"purchased\", event=\"$purchase_completed\", within=14d)
    exit
"),
        "\"nuxie/goals\"",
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
