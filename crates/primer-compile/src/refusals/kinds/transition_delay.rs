#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 398;

pub const TRANSITION_DELAY: Kind = Kind {
    id: "transition.delay",
    unit: Unit::Place,
    rule: "A transition's delay is the time from a change to the start of its easing, `0ms` or more: the second time it names.",
    fix: "Write a delay of `0ms` or more, or leave it out.",
    wrong: wrong(main!(eased_home!("", "      button press=choose opacity=(chosen ? 1 : 0.6) transition=\"opacity 200ms ease-out -100ms\"")), "-100ms", 0, Stage::Checking),
    right: main!(eased_home!("", "      button press=choose opacity=(chosen ? 1 : 0.6) transition=\"opacity 200ms ease-out 100ms\"")),
};
