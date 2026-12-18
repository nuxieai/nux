#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 402;

pub const KEYFRAMES_CUE_PAST_END: Kind = Kind {
    id: concat!("keyframes.", crate::cue_word!(), "_past_end"),
    unit: Unit::Place,
    rule: concat!(
        "A block's `",
        crate::cue_word!(),
        "=` is at a time the block plays: at or before its last frame, and from its `work-start=` to its `work-end=` when it has them."
    ),
    fix: concat!("Move the `", crate::cue_word!(), "=` to a time at or before the block's last frame, inside the part of it that plays."),
    wrong: wrong(
        coin!(
            concat!("  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\"\n  750ms translate=\"0 0\"\n  900ms ", crate::cue_word!(), "=\"landed\"\n"),
            concat!(" ", crate::animation_cue_word!(), "=add_ten")
        ),
        "900ms",
        0,
        Stage::Checking,
    ),
    right: coin!(
        concat!("  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" ", crate::cue_word!(), "=\"landed\"\n  750ms translate=\"0 0\"\n"),
        concat!(" ", crate::animation_cue_word!(), "=add_ten")
    ),
};
