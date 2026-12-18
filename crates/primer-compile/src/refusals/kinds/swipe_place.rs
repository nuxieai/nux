#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 316;

pub const SWIPE_PLACE: Kind = Kind {
    id: "swipe.place",
    unit: Unit::Place,
    rule: "`swipe=` is read on a sheet's row or a push's: a sheet is swiped down and a pushed page from the edge. A cover has no swipe. A `\"fade\"`, `\"none\"` or `\"move\"` row is inside the page beneath it, and that page's row says its swipe.",
    fix: "Remove it; or, for a sheet, write `presentation=\"sheet\"` on this row.",
    wrong: wrong(main!(router_row!("Paywall(close=close)  presentation=\"cover\" swipe=\"close\"")), "swipe", 0, Stage::Checking),
    right: main!(router_row!("Paywall(close=close)  presentation=\"sheet\" swipe=\"close\"")),
};
