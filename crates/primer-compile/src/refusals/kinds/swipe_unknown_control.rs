#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 322;
pub(crate) const WRITTEN: &[&str] = &["SwipeUnknownOwn", "SwipeUnknownPress"];

pub const SWIPE_UNKNOWN_CONTROL: Kind = Kind {
    id: "swipe.unknown_control",
    unit: Unit::Place,
    rule: "`swipe=` names a control by its `id`: a swipe presses the control with that `id` on the page showing, and the row's own component has one.",
    fix: "`Paywall` has these controls: `buy`, `dismiss`. Write one of them, or give the button that closes it `id=\"close\"`.",
    wrong: wrong(main!(router_row!("Paywall(close=close)  presentation=\"sheet\" swipe=\"shut\"")), "\"shut\"", 0, Stage::Checking),
    right: main!(router_row!("Paywall(close=close)  presentation=\"sheet\" swipe=\"close\"")),
};
