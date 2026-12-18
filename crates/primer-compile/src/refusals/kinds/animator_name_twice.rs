#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 408;

/// Two layers of one `animator`, or two states of one layer, with one
/// name.
pub const ANIMATOR_NAME_TWICE: Kind = Kind {
    id: "animator.name_twice",
    unit: Unit::Place,
    rule: "Each layer of an `animator` has a name of its own, and so does each state of a layer: a `to` line names the state it moves to.",
    fix: "Rename one of the two.",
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
    layer body
      entry
        to still
      state still animation=\"cheer infinite\"
"
        )),
        "body",
        1,
        Stage::Checking
    ),
    right: main!(animated_home!(
        "",
        "  animator
    layer body
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      state cheer animation=\"cheer\" entered=cheered
    layer glow
      entry
        to still
      state still animation=\"cheer infinite\"
"
    )),
};
