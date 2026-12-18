#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 353;
pub(crate) const WRITTEN: &[&str] = &["HeadingOutside"];

/// A heading that names an element outside the one that plays the block.
pub const KEYFRAMES_HEADING_OUTSIDE: Kind = Kind {
    id: "keyframes.heading_outside",
    unit: Unit::Place,
    rule: "A block that names elements plays on an element that holds them: each heading names that element or one beneath it, and the block keys them all on its one clock.",
    fix: "Put `animation=` on an element that holds every element the block names.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes arrive\n  \"title\"\n    0ms opacity=0\n    300ms opacity=1\n  \"note\"\n    0ms opacity=0\n    450ms opacity=1\n",
            "      text \"Welcome\" id=\"title\" animation=\"arrive\"\n      text \"Saved\" id=\"note\"\n"
        )),
        "\"arrive\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes arrive\n  \"title\"\n    0ms opacity=0\n    300ms opacity=1\n  \"note\"\n    0ms opacity=0\n    450ms opacity=1\n",
        "      column animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n        text \"Saved\" id=\"note\"\n"
    )),
};
