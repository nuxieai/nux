#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 110;

/// `expect saved` naming anything but a root state saved as the person
/// goes: the checker refuses a name that is no state of the root, and the
/// emitter, once the plan is finished, a state that neither mark saves.
pub const TEST_SAVED: Kind = Kind {
    id: "test.saved",
    unit: Unit::Place,
    rule: "`expect saved` reads a root state that is saved as the person goes: one marked `persist`, or one a task's `when` reads.",
    fix: "Mark the state `persist`, or read it with `expect state`.",
    wrong: wrong_in(tested!("\
event client started()

component App
  state goal = \"\"
  on started
    pick
  action pick
    goal = \"calm\"
", "\
test \"it is saved\"
  event started
  expect saved goal == \"calm\"
"), "main.test", "goal", 0, Stage::Writing),
    right: tested!("\
event client started()

component App
  state goal = \"\"  persist
  on started
    pick
  action pick
    goal = \"calm\"
", "\
test \"it is saved\"
  event started
  expect saved goal == \"calm\"
"),
};
