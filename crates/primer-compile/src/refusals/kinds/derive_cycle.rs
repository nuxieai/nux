#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 97;

/// PROPOSED: no document has an id for a `derive` in a component that
/// reads itself, directly or through others. `fact.cycle` is the same
/// refusal for a derive outside any component (UNIV-6445).
pub const DERIVE_CYCLE: Kind = Kind {
    id: "derive.cycle",
    unit: Unit::Place,
    rule: "A `derive` in a component never reads itself, directly or through other derives: each is worked out from values that do not lead back to it.",
    fix: "Break the loop.",
    wrong: wrong(main!("\
component App
  derive early = late
  derive late = early
"), "early", 1, Stage::Checking),
    right: main!("\
component App
  derive early = 1
  derive late = early
"),
};
