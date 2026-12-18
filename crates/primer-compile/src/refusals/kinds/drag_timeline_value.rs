#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub const DRAG_TIMELINE_VALUE: Kind = Kind {
    id: "drag-timeline.value",
    unit: Unit::Place,
    rule: "`-primer-drag-timeline=` takes quoted text with a name starting with `--`, unique in its component, followed by axis `x` or `y` matching the element's swipe handlers, such as `-primer-drag-timeline=\"--swipe x\"`.",
    fix: "Write a quoted name starting with `--`, unique in this component, followed by `x` or `y`, such as `-primer-drag-timeline=\"--swipe x\"`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box swiperight=close -primer-drag-timeline=\"--swipe\"\n        text \"Offer\"",
            "      button press=close\n        text \"Close\""
        )),
        "\"--swipe\"",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box swiperight=close -primer-drag-timeline=\"--swipe x\"\n        text \"Offer\"",
        "      button press=close\n        text \"Close\""
    )),
};
