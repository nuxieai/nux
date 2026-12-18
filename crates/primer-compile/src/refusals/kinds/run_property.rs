#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 46;
pub(crate) const WRITTEN: &[&str] = &["HeadingRun"];

/// An attribute on a run of a paragraph that only a paragraph or box
/// takes. Refused at the attribute or `class=`, or at an animation that
/// names the run in a heading.
pub const RUN_PROPERTY: Kind = Kind {
    id: "run.property",
    unit: Unit::Place,
    rule: "A run takes `color`, `font-weight`, `font-style`, `font-family` and `press`, beside `id` and `class`; its paragraph holds its size, line height, spacing and box. A run takes its paragraph's looks where it gives none of its own.",
    fix: "Put it on the paragraph, the `text` above the runs, or make this a `text` of its own beside the paragraph.",
    wrong: wrong(MAIN_RUN_PROPERTY, "font-size", 0, Stage::Checking),
    right: MAIN_PARAGRAPH,
};
