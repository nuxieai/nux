#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 409;

/// A `to` line that names no state of its layer.
pub const ANIMATOR_STATE_UNKNOWN: Kind = Kind {
    id: "animator.state_unknown",
    unit: Unit::Place,
    rule: "A `to` line names a state of its own layer: the state the layer moves to.",
    fix: "Name a state of this layer, or add a `state` line of that name to it.",
    wrong: wrong(
        main!(animated_home!(
            "",
            "  animator
    layer body
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to chear when=bought duration=200ms
      state cheer animation=\"cheer\" entered=cheered
"
        )),
        "chear",
        0,
        Stage::Checking
    ),
    right: ANIMATOR_RIGHT,
};
