#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 407;

/// A second `animator` in one component.
pub const ANIMATOR_TWICE: Kind = Kind {
    id: "animator.twice",
    unit: Unit::Place,
    rule: "A component has one `animator`, its one state machine. Parts that play apart are layers of it.",
    fix: "Move this `animator`'s layers into the first one, and remove this one.",
    wrong: wrong(
        main!(animated_home!(
            "",
            "  animator
    layer body
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      state cheer animation=\"cheer\" entered=cheered
  animator
    layer glow
      entry
        to idle
      state idle animation=\"idle infinite\"
"
        )),
        "animator",
        1,
        Stage::Checking
    ),
    right: ANIMATOR_RIGHT,
};
