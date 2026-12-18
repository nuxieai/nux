#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 395;

pub const TRANSITION_VALUE: Kind = Kind {
    id: "transition.value",
    unit: Unit::Place,
    rule: "A transition is a property, a duration, a curve and a delay, in any order, the first time the duration and the second the delay, and a comma starts the next. Its curve is one of CSS's, `ease` when none is written, or `-primer-spring(…)`.",
    fix: "Write each transition as `opacity 200ms ease-out`, a comma between two, with a curve that eases.",
    wrong: wrong(main!(eased_home!("", "      button press=choose opacity=(chosen ? 1 : 0.6) transition=\"opacity 200ms steps(4)\"")), "steps(4)", 0, Stage::Checking),
    right: main!(eased_home!("", "      button press=choose opacity=(chosen ? 1 : 0.6) transition=\"opacity 200ms ease-out\"")),
};
