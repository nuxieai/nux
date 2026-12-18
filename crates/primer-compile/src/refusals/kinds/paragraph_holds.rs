#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 44;

/// A line beneath a paragraph (a `text` with no words of its own) that
/// is not a `text` run. Refused at that line.
pub const PARAGRAPH_HOLDS: Kind = Kind {
    id: "paragraph.holds",
    unit: Unit::Place,
    rule: "A `text` with no words of its own is a paragraph: each line beneath it is a run, a `text` with its words, and the runs draw one after another as one sentence that wraps as one. It holds nothing else.",
    fix: "Make each line beneath it a `text` with its words, or move the line out of the paragraph, beside it in what holds it.",
    wrong: wrong(MAIN_PARAGRAPH_HOLDS, "box", 0, Stage::Checking),
    right: MAIN_PARAGRAPH,
};
