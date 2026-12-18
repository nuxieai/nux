#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 20;

pub const ACTION_RECURSIVE: Kind = Kind {
    id: "action.recursive",
    unit: Unit::Place,
    rule: "An action never runs itself again, directly, through actions it runs on its lines, or through the `then` of a mutation it sends into: an action has no loops.",
    fix: "An action has no loops. Write each state once, from the values the action started with.",
    wrong: wrong(main!("\
component App
  action ping
    ping
"), "ping", 1, Stage::Checking),
    right: main!("\
component App
  action ping
    exit
"),
};
