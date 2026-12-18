#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 393;

pub const ANIMATION_RANGE_VALUE: Kind = Kind {
    id: "animation-range.value",
    unit: Unit::Place,
    rule: "`animation-range=` goes beside `animation-timeline=` and takes quoted text with `normal`, two different lengths in points (`\"0 120\"` or `\"0px 120px\"`) or two different percents (`\"0% 50%\"`).",
    fix: "Write `\"normal\"`, two different lengths in points such as `animation-range=\"0 120\"`, or two different percents such as `animation-range=\"0% 50%\"`, beside `animation-timeline=`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"120 120\"\n        text \"Choose a plan\"",
            "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
        )),
        "\"120 120\"",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0 120\"\n        text \"Choose a plan\"",
        "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
