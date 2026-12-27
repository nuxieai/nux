#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 98;

/// PROPOSED: no document has an id for a resource whose `when` or
/// arguments read the resource itself, directly or through derives. The
/// fix list of UNIV-6793 asks for this refusal: a resource's status is
/// worked out from its `when` and arguments, so they come first.
pub const RESOURCE_CYCLE: Kind = Kind {
    id: "resource.cycle",
    unit: Unit::Place,
    rule: "A `resource`'s `when` and arguments are worked out before anything that reads the resource, so they never read it, directly or through derives: not its answer, and not `pending`, `current` or `failed` of it.",
    fix: "Make the `when` and the arguments read values that do not lead back to the resource. A resource asks once for each change of its arguments by itself, so it needs no `when` to wait for its own answer.",
    wrong: wrong(main!("\
shape Free
  ok: boolean

source check(name: string): Free  needs server

component App
  state name = \"ada\"
  resource free = check(name=name)  when not pending(free)
"), "free", 1, Stage::Checking),
    right: main!("\
shape Free
  ok: boolean

source check(name: string): Free  needs server

component App
  state name = \"ada\"
  resource free = check(name=name)  when name != \"\"
"),
};
