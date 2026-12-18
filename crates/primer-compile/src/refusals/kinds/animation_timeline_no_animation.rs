#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 390;

pub const ANIMATION_TIMELINE_NO_ANIMATION: Kind = Kind {
    id: "animation-timeline.no_animation",
    unit: Unit::Place,
    rule: "`animation-timeline=` drives an element's `animation=` from a scroll or drag timeline, so it goes beside `animation=`.",
    fix: "Add `animation=` naming the `keyframes` block to drive, or remove `animation-timeline=`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box animation-timeline=\"--plans\"\n        text \"Choose a plan\"",
            "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
        )),
        "animation-timeline",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box animation=\"shrink linear\" animation-timeline=\"--plans\"\n        text \"Choose a plan\"",
        "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
