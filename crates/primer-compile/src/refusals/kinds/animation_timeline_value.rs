#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 388;

pub const ANIMATION_TIMELINE_VALUE: Kind = Kind {
    id: "animation-timeline.value",
    unit: Unit::Place,
    rule: "`animation-timeline=` takes quoted text naming a scroll or drag timeline declared in the same component, starting with `--`, such as `animation-timeline=\"--plans\"`.",
    fix: "Write a quoted timeline name starting with `--`, such as `animation-timeline=\"--plans\"`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box animation=\"shrink linear\" animation-timeline=\"plans\"\n        text \"Choose a plan\"",
            "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
        )),
        "\"plans\"",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box animation=\"shrink linear\" animation-timeline=\"--plans\"\n        text \"Choose a plan\"",
        "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
