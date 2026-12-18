#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 403;

pub const ANIMATIONCUE_NO_CUE: Kind = Kind {
    id: concat!(crate::animation_cue_word!(), ".no_", crate::cue_word!()),
    unit: Unit::Place,
    rule: concat!(
        "`",
        crate::animation_cue_word!(),
        "=` names the action an element runs when the animation it plays reaches its block's `",
        crate::cue_word!(),
        "=`, so it goes on an element whose `animation=` plays a block with one."
    ),
    fix: concat!(
        "Write `",
        crate::cue_word!(),
        "=\"landed\"` on the block's frame at the time the action runs, or leave out `",
        crate::animation_cue_word!(),
        "=`."
    ),
    wrong: wrong(
        coin!("  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\"\n  750ms translate=\"0 0\"\n", concat!(" ", crate::animation_cue_word!(), "=add_ten")),
        crate::animation_cue_word!(),
        0,
        Stage::Checking,
    ),
    right: coin!(
        concat!("  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" ", crate::cue_word!(), "=\"landed\"\n  750ms translate=\"0 0\"\n"),
        concat!(" ", crate::animation_cue_word!(), "=add_ten")
    ),
};
