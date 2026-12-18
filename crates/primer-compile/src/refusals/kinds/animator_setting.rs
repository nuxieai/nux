#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 413;

/// A setting a line of an `animator` does not take, one written twice, a
/// value not of its kind, a delay in a state's animation, or an exit time
/// beneath a line that plays nothing.
pub const ANIMATOR_SETTING: Kind = Kind {
    id: "animator.setting",
    unit: Unit::Place,
    rule: "A `state` line plays a block with `animation=`, with no delay, or with none plays nothing, and may name its action. A `to` line takes `when=`, a condition, `duration=`, a time, and `exit-time=`, a percent or a time, the last beneath a state that plays a block.",
    fix: "Write each setting once, on the line that takes it, with a value of its kind.",
    wrong: wrong(
        main!(animated_home!(
            "",
            "  animator
    layer body
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=fast
      state cheer animation=\"cheer\" entered=cheered
"
        )),
        "fast",
        0,
        Stage::Checking
    ),
    right: ANIMATOR_RIGHT,
};
