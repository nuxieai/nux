#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 387;

pub const SCROLL_TIMELINE_VALUE: Kind = Kind {
    id: "scroll-timeline.value",
    unit: Unit::Place,
    rule: "`scroll-timeline=` takes quoted text with a name starting with `--`, unique in its component, and an optional axis (`block`, `y`, `inline`, or `x`), such as `scroll-timeline=\"--plans y\"`.",
    fix: "Write a quoted name starting with `--`, unique in this component, with an optional axis (`y`, `block`, `x`, or `inline`) such as `scroll-timeline=\"--plans y\"`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box\n        text \"Choose a plan\"",
            "      scroll flex=1 scroll-timeline=\"plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
        )),
        "\"plans y\"",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box\n        text \"Choose a plan\"",
        "      scroll flex=1 scroll-timeline=\"--plans y\"\n        column\n          text \"Annual\"\n          button press=close\n            text \"Close\""
    )),
};
