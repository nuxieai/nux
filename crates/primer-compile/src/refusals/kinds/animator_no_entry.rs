#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 410;

/// A layer with no `entry` line, or an `entry` with no move, or a second.
pub const ANIMATOR_NO_ENTRY: Kind = Kind {
    id: "animator.no_entry",
    unit: Unit::Place,
    rule: "A layer has one `entry` line, and the `to` lines beneath it say the state the layer starts in.",
    fix: "Give the layer one `entry` line, with `to` and the state it starts in beneath it, as `to idle`.",
    wrong: wrong(
        main!(animated_home!(
            "",
            "  animator
    layer body
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      state cheer animation=\"cheer\" entered=cheered
"
        )),
        "body",
        0,
        Stage::Checking
    ),
    right: ANIMATOR_RIGHT,
};
