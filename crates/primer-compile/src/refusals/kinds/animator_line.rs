#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 406;
pub(crate) const READER: bool = true;

/// A line of an `animator` that is no layer, of a layer that is no
/// `entry`, `any` or state, or beneath one that is no move.
pub const ANIMATOR_LINE: Kind = Kind {
    id: "animator.line",
    unit: Unit::Place,
    rule: "An `animator`'s lines are layers, as `layer body`. A layer's lines are `entry`, `any` and `state name`, each with its moves beneath it, as `to idle`.",
    fix: "Write the line as the `layer`, `entry`, `any`, `state` or `to` line it stands for, or move it out of the `animator`.",
    wrong: wrong(
        main!(animated_home!(
            "",
            "  animator
    layer body
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      blend cheer animation=\"cheer\" entered=cheered
"
        )),
        "blend cheer animation=\"cheer\" entered=cheered",
        0,
        Stage::Checking
    ),
    right: ANIMATOR_RIGHT,
};
