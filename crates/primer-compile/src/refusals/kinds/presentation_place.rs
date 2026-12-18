#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 315;
pub(crate) const WRITTEN: &[&str] = &["PresentationPlace"];

pub const PRESENTATION_PLACE: Kind = Kind {
    id: "presentation.place",
    unit: Unit::Place,
    rule: "`presentation=` is read on a row of the stack, where a host shows the component.",
    fix: "Move it to the row in the root's view that shows this: `Paywall() presentation=\"sheet\"`.",
    wrong: wrong(
        main!(concat!(
            router_top!(),
            router_open!(),
            router_close!(),
            router_view!(),
            "\ncomponent Paywall\n  props\n    close: action\n  view\n    button id=\"close\" press=close presentation=\"cover\"\n      text \"Close\"\n"
        )),
        "presentation",
        0,
        Stage::Checking,
    ),
    right: main!(router_row!("Paywall(close=close)  presentation=\"cover\"")),
};
