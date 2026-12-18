#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 45;

/// A run of a paragraph with lines beneath it. Refused at the first
/// line beneath it.
pub const RUN_HOLDS: Kind = Kind {
    id: "run.holds",
    unit: Unit::Place,
    rule: "A run is a `text` beneath a paragraph, its words after `text`; it holds nothing beneath it.",
    fix: "Write the run's words after its `text`. For part of them in another look, split it into runs side by side, each with its own look.",
    wrong: wrong(MAIN_RUN_HOLDS, "text", 2, Stage::Checking),
    right: MAIN_PARAGRAPH,
};
