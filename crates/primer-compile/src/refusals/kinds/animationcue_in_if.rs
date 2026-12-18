#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 404;

pub const ANIMATIONCUE_IN_IF: Kind = Kind {
    id: concat!(crate::animation_cue_word!(), ".in_if"),
    unit: Unit::Place,
    rule: concat!(
        "An element an `if` or a `match` shows plays its animation forever from when its component is shown, whether the element is shown or not, so it runs no action at a `",
        crate::cue_word!(),
        "=`: the action would run while the element is hidden."
    ),
    fix: concat!(
        "Put the element with `",
        crate::animation_cue_word!(),
        "=` outside the `if` or `match`, or leave out `",
        crate::animation_cue_word!(),
        "=`."
    ),
    wrong: wrong(shown_coin!(concat!(" ", crate::animation_cue_word!(), "=add_ten")), crate::animation_cue_word!(), 0, Stage::Checking),
    right: shown_coin!(""),
};
