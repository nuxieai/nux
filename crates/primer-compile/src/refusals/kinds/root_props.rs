#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 159;

/// PROPOSED: the program's root declares props. Nothing presents the root,
/// so nothing gives them.
pub const ROOT_PROPS: Kind = Kind {
    id: "root.props",
    unit: Unit::Place,
    rule: "The root declares no `props`: nothing shows the root, so nothing gives them. What the root holds is its `state`.",
    fix: "Make them states of the root, or move them to a component a row of the stack shows.",
    wrong: wrong(main!("\
event client started()

component App
  props
    limit: number
  on started
    leave
  action leave
    exit
"), "limit: number", 0, Stage::Writing),
    right: main!("\
event client started()

component App
  state limit = 0
  on started
    leave
  action leave
    exit
"),
};
