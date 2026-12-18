#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 74;

/// `once` where it does not limit how often an Experience starts: on a
/// task whose `when` reads only state, around an `after` or `every`
/// schedule's action, or as a line of an action.
pub const ONCE_INSIDE: Kind = Kind {
    id: "once.inside",
    unit: Unit::Place,
    rule: "`once` limits how often an Experience starts. It goes around the action beneath an `on` line, or in `change` on a root task whose `when` reads something known with no Experience open.",
    fix: "Inside an Experience, keep a state: `state offered = false`, and `if not offered` in the action.",
    wrong: wrong(main!("\
component App
  state due = false
  state offered = false  persist
  task offer  when due
    change(once(begin))
  action begin
    offered = true
"), "once", 0, Stage::Checking),
    right: main!("\
component App
  state due = false
  state offered = false  persist
  task offer  when due
    change(begin)
  action begin
    if not offered
      offered = true
"),
};
