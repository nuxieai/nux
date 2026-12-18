#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 336;

pub const TEST_NAVIGATE_UNHEARD: Kind = Kind {
    id: "test.navigate_unheard",
    unit: Unit::Place,
    rule: "A `navigate` step hands an address to the root's `on navigate` line, and this root has none.",
    fix: "Add `on navigate` with an action that takes a `Location`, or take out the step.",
    wrong: wrong_in(tested!(navigate_root!("", "", "", ""), navigate_test!("navigate \"/plans\"")), "main.test", "navigate \"/plans\"", 0, Stage::Checking),
    right: tested!(navigate_root!("", navigate_hears!()), navigate_test!("navigate \"/plans\"")),
};
