#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 471;

pub const PRESENTATION_TIMING_PLACE: Kind = Kind {
    id: "presentation.timing_place",
    unit: Unit::Place,
    rule: "`presentation-timing=` applies only to in-scene presentations (`\"custom\"` or `\"fade\"`), not platform-driven `\"push\"`, `\"sheet\"`, `\"cover\"`, or instant `\"none\"`.",
    fix: "Remove `presentation-timing=`, or change `presentation=` to `\"custom\"` or `\"fade\"`.",
    wrong: wrong(main!(router_row!("Paywall(close=close)  presentation=\"push\" presentation-timing=\"320ms ease-out\"")), "presentation-timing", 0, Stage::Checking),
    right: main!(router_row!("Paywall(close=close)  presentation=\"custom\" presentation-timing=\"320ms ease-out\"")),
};
