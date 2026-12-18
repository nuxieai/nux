#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 394;

pub const TRANSITION_BOUND: Kind = Kind {
    id: "transition.bound",
    unit: Unit::Place,
    rule: "`transition=` is quoted text written out, CSS's shorthand: each property a change eases, with its duration, a curve and a delay. What changes as the view runs is the property's own value.",
    fix: "Write the transition in quotes, as `transition=\"opacity 200ms ease-out\"`, and bind the property itself.",
    wrong: wrong(main!(eased_home!("", "      button press=choose opacity=(chosen ? 1 : 0.6) transition=opacity")), "opacity", 1, Stage::Checking),
    right: main!(eased_home!("", "      button press=choose opacity=(chosen ? 1 : 0.6) transition=\"opacity 200ms ease-out\"")),
};
