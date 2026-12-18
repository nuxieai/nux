#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 350;

/// A block of frames with a heading among them, or of headings with a
/// frame under none.
pub const KEYFRAMES_HEADINGS_MIXED: Kind = Kind {
    id: "keyframes.headings_mixed",
    unit: Unit::Place,
    rule: "A `keyframes` block's lines are all frames, which key the element that plays it, or all headings, each the quoted `id` of an element with its frames beneath it.",
    fix: "Put the bare frames under a heading of their own that names, by its `id`, the element that plays the block.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes arrive\n  0ms opacity=0\n  300ms opacity=1\n  \"title\"\n    0ms translate=\"0 12\"\n    300ms translate=\"0 0\"\n",
            "      column animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n"
        )),
        "\"title\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes arrive\n  \"card\"\n    0ms opacity=0\n    300ms opacity=1\n  \"title\"\n    0ms translate=\"0 12\"\n    300ms translate=\"0 0\"\n",
        "      column id=\"card\" animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n"
    )),
};
