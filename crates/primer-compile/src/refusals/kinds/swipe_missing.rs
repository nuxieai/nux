#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 321;
pub(crate) const WRITTEN: &[&str] = &["SwipeMissing"];

pub const SWIPE_MISSING: Kind = Kind {
    id: "swipe.missing",
    unit: Unit::Place,
    rule: "A sheet's row says what a swipe down does: it presses a control, or the sheet cannot be swiped away.",
    fix: "Write `swipe=\"close\"`, the `id` of the control whose `press` closes it; or `swipe=none`.",
    wrong: wrong(main!(router_row!("Paywall(close=close)  presentation=\"sheet\"")), "presentation=\"sheet\"", 0, Stage::Checking),
    right: main!(router_row!("Paywall(close=close)  presentation=\"sheet\" swipe=\"close\"")),
};
