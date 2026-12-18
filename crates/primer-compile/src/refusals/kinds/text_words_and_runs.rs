#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 47;

/// A `text` that has both its own words and lines beneath it. Refused
/// at its tag.
pub const TEXT_WORDS_AND_RUNS: Kind = Kind {
    id: "text.words_and_runs",
    unit: Unit::Place,
    rule: "A `text` shows its own words, or is a paragraph of runs with no words of its own: each line beneath a paragraph is a run.",
    fix: "Move its words into a first run beneath it: `text` alone on its line, then `text \"…\"` for each run.",
    wrong: wrong(MAIN_WORDS_AND_RUNS, "text", 0, Stage::Checking),
    right: MAIN_PARAGRAPH,
};
