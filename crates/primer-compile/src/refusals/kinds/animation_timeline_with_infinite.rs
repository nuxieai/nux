#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 391;

pub const ANIMATION_TIMELINE_WITH_INFINITE: Kind = Kind {
    id: "animation-timeline.with_infinite",
    unit: Unit::Place,
    rule: "An animation driven by `animation-timeline=` follows scroll or drag position instead of time, so it does not loop, alternate or end: `infinite`, `alternate` and `animationend=` are not written beside it.",
    fix: "Leave `infinite`, `alternate` and `animationend=` out of an animation driven by `animation-timeline=`; react to a drag's release through `swiperight=` or `swipeleft=`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box animation=\"shrink linear infinite\" animation-timeline=\"--plans\"\n        text \"Choose a plan\"",
            "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
        )),
        "infinite",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box animation=\"shrink linear\" animation-timeline=\"--plans\"\n        text \"Choose a plan\"",
        "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
