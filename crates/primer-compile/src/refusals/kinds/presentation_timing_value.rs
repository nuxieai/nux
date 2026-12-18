#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 467;

pub const PRESENTATION_TIMING_VALUE: Kind = Kind {
    id: "presentation.timing_value",
    unit: Unit::Place,
    rule: "`presentation-timing=` takes a duration and optional CSS curve or `-primer-spring(bounce)` (e.g. `\"380ms -primer-spring(0.2)\"`), or a 3-argument `-primer-spring(stiffness, damping, mass)` with no duration; separate asymmetric enter and exit halves with `/`.",
    fix: "Write a positive duration with a valid curve or `-primer-spring(...)`, such as `presentation-timing=\"380ms -primer-spring(0.2) / 260ms ease-in\"`.",
    wrong: wrong(main!(router_row!("Paywall(close=close)  presentation=\"custom\" presentation-timing=\"0ms\"")), "\"0ms\"", 0, Stage::Checking),
    right: main!(router_row!("Paywall(close=close)  presentation=\"custom\" presentation-timing=\"320ms ease-out\"")),
};
