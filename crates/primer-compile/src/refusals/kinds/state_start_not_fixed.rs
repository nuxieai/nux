#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 99;

/// PROPOSED: no document has an id for a state whose starting value reads
/// what is not fixed when the plan is made. A component's state may start
/// from a prop, and the machine's loader refuses a slot whose start reads
/// state (`primer-plan`, its load checks) (UNIV-6445).
pub const STATE_START_NOT_FIXED: Kind = Kind {
    id: "state.start_not_fixed",
    unit: Unit::Place,
    rule: "A `state` starts from values fixed when the plan is made (literals, enum values, lists and shapes of them), and in a component other than the root also from its props. It changes only in an action.",
    fix: "Start it from fixed values, or in a component from its props, and set it from an action.",
    wrong: wrong(main!("\
component App
  state first = 1
  state second = first + 1
"), "first", 1, Stage::Checking),
    right: main!("\
component App
  state first = 1
  state second = 2
"),
};
