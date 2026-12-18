#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 351;

/// Two headings of one block that name one element.
pub const KEYFRAMES_HEADING_TWICE: Kind = Kind {
    id: "keyframes.heading_twice",
    unit: Unit::Place,
    rule: "A block names each element once: every frame of that element goes under its one heading.",
    fix: "Move these frames under the first heading of that `id`, and remove this one.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes arrive\n  \"title\"\n    0ms opacity=0\n    300ms opacity=1\n  \"title\"\n    300ms scale=0.9\n    450ms scale=1\n",
            "      column animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n"
        )),
        "\"title\"",
        1,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes arrive\n  \"title\"\n    0ms opacity=0\n    300ms opacity=1 scale=0.9\n    450ms scale=1\n",
        "      column animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n"
    )),
};
