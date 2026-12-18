#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 19;
pub(crate) const WRITTEN: &[&str] = &["HidesState"];

/// PROPOSED: a value an action receives, named like a state of its
/// component, written as if it were that state.
pub const NAME_HIDES_STATE: Kind = Kind {
    id: "name.hides_state",
    unit: Unit::Place,
    rule: "Inside an action, a name reaches what the action receives before a member of its component, so a value named like a state hides that state there, and the action cannot write it. Name what an action receives apart from every state.",
    fix: "Rename the value the action receives, and read it by its new name.",
    wrong: wrong(main!("\
component App
  state discount = 0
  action apply(discount: number)
    discount = discount
"), "discount", 2, Stage::Checking),
    right: main!("\
component App
  state discount = 0
  action apply(amount: number)
    discount = amount
"),
};
