#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 411;

/// A state that plays a block of frames alone, with no headings.
pub const ANIMATOR_FLAT_BLOCK: Kind = Kind {
    id: "animator.flat_block",
    unit: Unit::Place,
    rule: "A state's block moves elements of the component's view, each named by a heading, its quoted `id`, with that element's frames beneath it.",
    fix: "Put the block's frames under a heading that names the element they move, as `\"mascot\"`.",
    wrong: wrong(
        main!(animated_home!(
            "keyframes pulse
  0% opacity=1
  100% opacity=0.6

",
            "  animator
    layer body
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      state cheer animation=\"pulse 300ms\" entered=cheered
"
        )),
        "\"pulse 300ms\"",
        0,
        Stage::Checking
    ),
    right: main!(animated_home!(
        "keyframes pulse
  \"mascot\"
    0% opacity=1
    100% opacity=0.6

",
        "  animator
    layer body
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
        to cheer when=bought duration=200ms
      state cheer animation=\"pulse 300ms\" entered=cheered
"
    )),
};
