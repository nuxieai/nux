#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 340;
pub(crate) const WRITTEN: &[&str] = &["SwipeAllNone"];

pub const TEST_SWIPE_NO_SHEET: Kind = Kind {
    id: "test.swipe_no_sheet",
    unit: Unit::Place,
    rule: "`swipe` swipes a sheet down, and no sheet of this program can be swiped: a sheet's row says `swipe=\"<id>\"` for that.",
    fix: "Remove the step; to press a control write `tap \"close\"`.",
    wrong: wrong_in(tested!(router_base!(), "test \"it closes\"\n  event started\n  swipe\n  expect ended\n"), "main.test", "swipe", 0, Stage::Checking),
    right: tested!(router_base!(), "test \"it closes\"\n  event started\n  tap \"close\"\n  expect ended\n"),
};
