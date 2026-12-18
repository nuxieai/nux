#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 399;

pub const TRANSITION_SPRING: Kind = Kind {
    id: "transition.spring",
    unit: Unit::Place,
    rule: "`-primer-spring` takes one number, its bounce from -1 to 1, 0 with no overshoot, and fills the duration written; or three, its stiffness, damping and mass, each above 0, and runs until it rests, with no duration or delay.",
    fix: "Write `scale 400ms -primer-spring(0.3)` (with a delay after the duration if you want one), or `scale -primer-spring(170, 26, 1)` with no duration or delay.",
    wrong: wrong(main!(eased_home!("", "      button press=choose scale=(chosen ? 1.04 : 1) transition=\"scale 400ms -primer-spring(170, 26, 1)\"")), "400ms", 0, Stage::Checking),
    right: main!(eased_home!("", "      button press=choose scale=(chosen ? 1.04 : 1) transition=\"scale -primer-spring(170, 26, 1)\"")),
};
