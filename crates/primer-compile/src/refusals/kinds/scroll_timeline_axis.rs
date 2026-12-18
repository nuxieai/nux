#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 460;
pub(crate) const WRITTEN: &[&str] = &["ScrollTimelineAxis"];

/// `scroll-timeline=` names an axis that does not match the `scroll`'s declared `axis=`.
pub const SCROLL_TIMELINE_AXIS: Kind = Kind {
    id: "scroll-timeline.axis",
    unit: Unit::Place,
    rule: "`scroll-timeline=` must follow an axis its `scroll` scrolls along: `y` / `block` for `axis=\"y\"` (the default), `x` / `inline` for `axis=\"x\"`, or either for `axis=\"both\"`.",
    fix: "Match the axis in `scroll-timeline=` to the `scroll`'s `axis=`, or set `axis=\"x\"` / `axis=\"both\"` on the `scroll`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box\n        text \"Choose a plan\"",
            "      scroll flex=1 scroll-timeline=\"--plans x\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
        )),
        "\"--plans x\"",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box\n        text \"Choose a plan\"",
        "      scroll flex=1 axis=\"x\" scroll-timeline=\"--plans x\"\n        row\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
