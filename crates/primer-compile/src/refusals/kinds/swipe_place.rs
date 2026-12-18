#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 316;

pub const SWIPE_PLACE: Kind = Kind {
    id: "swipe.place",
    unit: Unit::Place,
    rule: "`swipe=` is read on a `\"sheet\"`, `\"push\"`, `\"custom\"` or `\"fade\"` row. A `\"cover\"` or `\"none\"` row has no swipe.",
    fix: "Remove `swipe=`; or set `presentation=` to `\"sheet\"`, `\"push\"`, `\"custom\"`, or `\"fade\"`.",
    wrong: wrong(main!(router_row!("Paywall(close=close)  presentation=\"cover\" swipe=\"close\"")), "swipe", 0, Stage::Checking),
    right: main!(router_row!("Paywall(close=close)  presentation=\"sheet\" swipe=\"close\"")),
};
