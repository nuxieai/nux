#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 355;
pub(crate) const WRITTEN: &[&str] = &["HeadingOverlap"];

/// A property of an element keyed by two blocks: its own animation and a
/// heading in another block, or headings in two other blocks.
pub const KEYFRAMES_HEADING_OVERLAP: Kind = Kind {
    id: "keyframes.heading_overlap",
    unit: Unit::Place,
    rule: "An element's property is keyed by one block. Its own `animation=` and the headings that name it in other blocks may key different properties of it, never the same one.",
    fix: "Key the property in one of the two blocks.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes arrive\n  \"badge\"\n    0ms opacity=0\n    300ms opacity=1\n\nkeyframes pulse\n  0ms opacity=1\n  600ms opacity=0.6\n",
            "      column animation=\"arrive\"\n        text \"New\" id=\"badge\" animation=\"pulse infinite alternate\"\n"
        )),
        "\"arrive\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes arrive\n  \"badge\"\n    0ms opacity=0\n    300ms opacity=1\n\nkeyframes pulse\n  0ms scale=1\n  600ms scale=1.1\n",
        "      column animation=\"arrive\"\n        text \"New\" id=\"badge\" animation=\"pulse infinite alternate\"\n"
    )),
};
