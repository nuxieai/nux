#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 48;

/// PROVISIONAL, waiting for approval: `fit=` given a value worked out, not
/// `"cover"`, `"contain"` or `"fill"` written out.
pub const FIT_VALUE: Kind = Kind {
    id: "fit.value",
    unit: Unit::Place,
    rule: "`fit=\"cover\"`, `fit=\"contain\"` or `fit=\"fill\"` on an `image` or `video` says how it fills its box; with none it is `\"fill\"`. How it fills is fixed when the plan is made, so it takes one of those words, written out in quotes.",
    fix: "Write `fit=\"cover\"`, `fit=\"contain\"` or `fit=\"fill\"`.",
    wrong: wrong_with(MAIN_FIT_READ, PICTURES, "filled", 1, Stage::Checking),
    right: MAIN_COVER,
};
