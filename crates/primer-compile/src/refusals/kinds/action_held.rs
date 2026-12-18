#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 21;

pub const ACTION_HELD: Kind = Kind {
    id: "action.held",
    unit: Unit::Place,
    rule: "Only a prop holds an action. An action is run by its name on a line, handed on to a prop or an event, and named as a mutation's `then`; it is never compared, stored, listed or read as a value.",
    fix: "Only a prop holds an action. Hand it on as a prop or an event's action, and call it by its name.",
    wrong: wrong(main!("\
shape Task
  run: action

component App
"), "action", 0, Stage::Checking),
    right: main!("\
shape Task
  run: string

component App
"),
};
