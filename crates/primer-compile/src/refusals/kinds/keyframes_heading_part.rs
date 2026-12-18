#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 354;
pub(crate) const WRITTEN: &[&str] = &["HeadingPart"];

/// A heading that names a part of a drawing, in a block played above the
/// part's `svg`.
pub const KEYFRAMES_HEADING_PART: Kind = Kind {
    id: "keyframes.heading_part",
    unit: Unit::Place,
    rule: "A heading names a part of an `svg` only in a block played on that `svg` or on a part that holds the part.",
    fix: "Name the part in a block that `animation=` plays on the `svg` that draws it, and keep this block for the elements outside the drawing.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes draw\n  \"dot\"\n    0ms opacity=0\n    300ms opacity=1\n",
            "      column animation=\"draw\"\n        svg viewBox=\"0 0 24 24\" width=24\n          circle cx=12 cy=12 r=10 fill=#f97316 id=\"dot\"\n"
        )),
        "\"draw\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes draw\n  \"dot\"\n    0ms opacity=0\n    300ms opacity=1\n",
        "      column\n        svg viewBox=\"0 0 24 24\" width=24 animation=\"draw\"\n          circle cx=12 cy=12 r=10 fill=#f97316 id=\"dot\"\n"
    )),
};
