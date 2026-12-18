#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 389;

pub const ANIMATION_TIMELINE_UNKNOWN: Kind = Kind {
    id: "animation-timeline.unknown",
    unit: Unit::Place,
    rule: "`animation-timeline=` names a scroll or drag timeline declared by `scroll-timeline=` on a `scroll` or `-primer-drag-timeline=` on a swipeable element in the same component.",
    fix: "Declare that `--name` with `scroll-timeline=` on a `scroll` or `-primer-drag-timeline=` on a swipeable element in this component and match it in `animation-timeline=`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box animation=\"shrink linear\" animation-timeline=\"--missing\"\n        text \"Choose a plan\"",
            "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
        )),
        "\"--missing\"",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box animation=\"shrink linear\" animation-timeline=\"--plans\"\n        text \"Choose a plan\"",
        "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
