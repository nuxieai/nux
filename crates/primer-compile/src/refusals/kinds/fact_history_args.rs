#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 96;
pub(crate) const WRITTEN: &[&str] = &["CountArgument", "HostAskedWritten"];

// The machine document's id (section 4, "What reads history is handed in").
/// The checker gives it for what a host is asked that is not fixed when the
/// plan is made; the emitter gives it for a value the checker counts fixed
/// and the plan cannot hold as a constant.
pub const FACT_HISTORY_ARGS: Kind = Kind {
    id: "fact.history_args",
    unit: Unit::Place,
    rule: "What a host is asked about the person's history is fixed when the plan is made: its values are literals and enum values. To vary the question, write one call for each case and choose between them.",
    fix: "Give it fixed values: literals and enum values. To vary the question, write one value per case and choose between them.",
    wrong: wrong(main!("\
use count from \"nuxie/person\"

component App
  state name = \"opened\"
  resource opened = count(name)
"), "name", 1, Stage::Checking),
    right: main!("\
use count from \"nuxie/person\"

component App
  state name = \"opened\"
  resource opened = count(\"opened\")
"),
};
