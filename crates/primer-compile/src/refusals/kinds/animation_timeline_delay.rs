#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 392;

pub const ANIMATION_TIMELINE_DELAY: Kind = Kind {
    id: "animation-timeline.delay",
    unit: Unit::Place,
    rule: "An animation driven by `animation-timeline=` follows scroll or drag position instead of time, so a time delay in `animation=` has no effect: set where it starts with `animation-range=`.",
    fix: "Remove the delay from `animation=` and set where it starts with `animation-range=`, such as `animation-range=\"40 160\"`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box animation=\"shrink 1s 200ms linear\" animation-timeline=\"--plans\"\n        text \"Choose a plan\"",
            "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
        )),
        "200ms",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"40 160\"\n        text \"Choose a plan\"",
        "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
