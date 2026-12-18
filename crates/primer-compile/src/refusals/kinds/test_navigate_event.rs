#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 337;

pub const TEST_NAVIGATE_EVENT: Kind = Kind {
    id: "test.navigate_event",
    unit: Unit::Place,
    rule: "A test hands an opened link's address with the `navigate` step, which matches it the way the app does.",
    fix: "Write `navigate \"/plans\"`.",
    wrong: wrong_in(tested!(navigate_root!("", navigate_hears!()), navigate_test!("event navigate")), "main.test", "navigate", 0, Stage::Checking),
    right: tested!(navigate_root!("", navigate_hears!()), navigate_test!("navigate \"/plans\"")),
};
