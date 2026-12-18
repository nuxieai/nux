#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 386;

pub const SCROLL_TIMELINE_NOT_SCROLL: Kind = Kind {
    id: "scroll-timeline.not_scroll",
    unit: Unit::Place,
    rule: "`scroll-timeline=` names a scroll timeline that drives an animation, so it goes on a `scroll` element.",
    fix: "Move `scroll-timeline=` to the `scroll` element whose scroll drives the animation, or use `-primer-drag-timeline=` on an element with `swiperight=` or `swipeleft=`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box scroll-timeline=\"--plans y\"\n        text \"Annual\"",
            "      button press=close\n        text \"Close\""
        )),
        "scroll-timeline",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box animation=\"shrink linear\" animation-timeline=\"--plans\"\n        text \"Choose a plan\"",
        "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
