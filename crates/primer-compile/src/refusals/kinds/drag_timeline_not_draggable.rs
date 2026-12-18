#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const WRITTEN: &[&str] = &["DragTimelineOnInput", "DragTimelineOnSvgPart"];

pub const DRAG_TIMELINE_NOT_DRAGGABLE: Kind = Kind {
    id: "drag-timeline.not_draggable",
    unit: Unit::Place,
    rule: "`-primer-drag-timeline=` names a drag timeline driven by a swipe gesture, so it goes on an element with `swiperight=` or `swipeleft=` (and never on a `scroll`).",
    fix: "Add `swiperight=` or `swipeleft=` naming an action to make the element draggable, or use `scroll-timeline=` on a `scroll`.",
    wrong: wrong(
        main!(scroll_home!(
            "      box -primer-drag-timeline=\"--swipe x\"\n        text \"Offer\"",
            "      button press=close\n        text \"Close\""
        )),
        "-primer-drag-timeline",
        0,
        Stage::Checking,
    ),
    right: main!(scroll_home!(
        "      box swiperight=close -primer-drag-timeline=\"--swipe x\"\n        text \"Offer\"",
        "      button press=close\n        text \"Close\""
    )),
};
