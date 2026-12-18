#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 18;
pub(crate) const WRITTEN: &[&str] = &["SetMutation"];

pub const ACTION_NOT_STATE: Kind = Kind {
    id: "action.not_state",
    unit: Unit::Place,
    rule: "An action writes only a `state` of its own component. A `derive`, a prop and what the action receives are read, never written; to change what a parent holds, call an `action` prop it hands in.",
    fix: "Write a `state` of this component. To change what a parent holds, take an `action` prop and call it.",
    wrong: wrong(main!("\
component App
  derive doubled = 2
  action set
    doubled = 4
"), "doubled", 1, Stage::Checking),
    right: main!("\
component App
  state doubled = 2
  action set
    doubled = 4
"),
};
