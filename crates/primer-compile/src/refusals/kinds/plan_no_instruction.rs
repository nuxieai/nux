#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 179;

/// PROPOSED: values the checker accepts that no instruction of the plan
/// takes as they are, and that no other sequence of instructions turns
/// into what one takes. Today that is a duration scaled by a number
/// (`delay * 2`, `delay / 2`): the machine multiplies and divides numbers
/// only, and has no instruction that turns a duration into a number or
/// back. It is a gap in the plan, refused at compile time so no plan
/// loads and then faults when it runs.
pub const PLAN_NO_INSTRUCTION: Kind = Kind {
    id: "plan.no_instruction",
    unit: Unit::Place,
    rule: "A length of time is added to or taken from another length of time or a moment, and is never multiplied or divided by a number: it is written as the length it should be.",
    fix: "Write the length it should be, such as `4s` in place of `delay * 2`.",
    wrong: wrong(main!("\
event client started()

component App
  state delay = 2s
  on started
    slower
  action slower
    delay = delay * 2
"), "delay * 2", 0, Stage::Writing),
    right: main!("\
event client started()

component App
  state delay = 2s
  on started
    slower
  action slower
    delay = 4s
"),
};
