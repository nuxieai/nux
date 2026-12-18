#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 412;

/// A state's action named on an `entry` or an `any` line.
pub const ANIMATOR_ACTION_PLACE: Kind = Kind {
    id: "animator.action_place",
    unit: Unit::Place,
    rule: "A state's action runs each time the state starts. `entry` and `any` play nothing and start nothing, so they name no action.",
    fix: "Move the action to the line of the state that runs it.",
    wrong: wrong(
        main!(animated_home!(
            "",
            "  animator
    layer body
      entry entered=cheered
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      state cheer animation=\"cheer\"
"
        )),
        "entered",
        0,
        Stage::Checking
    ),
    right: ANIMATOR_RIGHT,
};
