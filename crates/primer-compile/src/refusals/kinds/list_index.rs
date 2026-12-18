#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 239;
pub(crate) const WRITTEN: &[&str] = &["ListIndex"];

/// An item of a list read with brackets, `plans[0]`: a list is read with
/// `first(plans)` or `plans.at(i)`, each an option.
pub const LIST_INDEX: Kind = Kind {
    id: "list.index",
    unit: Unit::Place,
    rule: "An item of a list may be missing, so it is read as an option: `first(plans)` is the first item, and `plans.at(i)` the item at `i`. Brackets read a map by its key.",
    fix: "Write `first(xs)` for `xs[0]`, and `xs.at(i)` for any other place.",
    wrong: wrong(main!("\
component App
  state plans = [\"annual\", \"monthly\"]
  derive top = plans[0]
"), "plans[0]", 0, Stage::Checking),
    right: main!("\
component App
  state plans = [\"annual\", \"monthly\"]
  derive top = first(plans)
"),
};
