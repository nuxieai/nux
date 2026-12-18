#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 360;

/// A heading's `from=` or `to=` that gives no stretch of its block, one
/// written where no heading is, or a key of `visibility` outside it.
pub const KEYFRAMES_RANGE: Kind = Kind {
    id: "keyframes.range",
    unit: Unit::Place,
    rule: "A heading's `from=` and `to=` give the stretch of the block its element is drawn in; outside it the element keeps its place and is not drawn or tapped. Each is written as the block's frames are, within the block, `from` before `to`, and a frame keys `visibility` only inside it.",
    fix: "Write `from=` and `to=` on the element's heading, within the block and as its frames are, `from` first, and key `visibility` only between them.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes arrive\n  \"title\"\n    0ms opacity=0\n    300ms opacity=1\n  \"badge\" from=200ms to=100ms\n    0ms opacity=0.5\n    300ms opacity=1\n",
            "      column animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n        text \"Save 40%\" id=\"badge\"\n"
        )),
        "100ms",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes arrive\n  \"title\"\n    0ms opacity=0\n    300ms opacity=1\n  \"badge\" from=100ms to=200ms\n    0ms opacity=0.5\n    300ms opacity=1\n",
        "      column animation=\"arrive\"\n        text \"Welcome\" id=\"title\"\n        text \"Save 40%\" id=\"badge\"\n"
    )),
};
