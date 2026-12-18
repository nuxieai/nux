#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 397;

pub const TRANSITION_DURATION: Kind = Kind {
    id: "transition.duration",
    unit: Unit::Place,
    rule: "A transition lasts its duration, a time such as `200ms`, written after its property; one of no duration does nothing. A spring of three numbers runs until it rests and takes none.",
    fix: "Write a duration, as `opacity 200ms ease-out`.",
    wrong: wrong(main!(eased_home!("", "      button press=choose opacity=(chosen ? 1 : 0.6) transition=\"opacity ease-out\"")), "opacity ease-out", 0, Stage::Checking),
    right: main!(eased_home!("", "      button press=choose opacity=(chosen ? 1 : 0.6) transition=\"opacity 200ms ease-out\"")),
};
