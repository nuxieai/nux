#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 401;

pub const KEYFRAMES_CUE_TWICE: Kind = Kind {
    id: concat!("keyframes.", crate::cue_word!(), "_twice"),
    unit: Unit::Place,
    rule: concat!(
        "A block holds one `",
        crate::cue_word!(),
        "=`, the named time inside it where the element that plays it runs its `",
        crate::animation_cue_word!(),
        "=` action."
    ),
    fix: concat!("Keep one `", crate::cue_word!(), "=` in the block, or split it into two blocks with one each."),
    wrong: wrong(
        coin!(
            concat!(
                "  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" ",
                crate::cue_word!(),
                "=\"landed\"\n  600ms ",
                crate::cue_word!(),
                "=\"settled\"\n  750ms translate=\"0 0\"\n"
            ),
            concat!(" ", crate::animation_cue_word!(), "=add_ten")
        ),
        crate::cue_word!(),
        1,
        Stage::Checking,
    ),
    right: coin!(
        concat!("  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" ", crate::cue_word!(), "=\"landed\"\n  750ms translate=\"0 0\"\n"),
        concat!(" ", crate::animation_cue_word!(), "=add_ten")
    ),
};
