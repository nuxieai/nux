#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 420;

/// Pacing (`wait`, `hold=`, `duration=`, `at=`, `from=`) written in a
/// test file rather than in a `take`.
pub const STEP_PACING_IN_TEST: Kind = Kind {
    id: "step.pacing_in_test",
    unit: Unit::Place,
    rule: "A test's steps take no time: `wait`, `hold=`, `duration=`, `at=` and `from=` belong only in a `take`.",
    fix: "Remove the pacing word or `wait` step; to move the person's clock in a test write `clock +1s`, or put the steps in a `take`.",
    wrong: wrong_in(tested!(router_base!(), "test \"it closes\"\n  event started\n  wait 1s\n  tap \"close\"\n  expect ended\n"), "main.test", "wait 1s", 0, Stage::Checking),
    right: tested!(router_base!(), "test \"it closes\"\n  event started\n  clock +1s\n  tap \"close\"\n  expect ended\n"),
};
