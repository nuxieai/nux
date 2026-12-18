#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 367;

/// A dashed `path` whose `d` is keyed, its dashes written or keyed
/// (UNIV-7802).
pub const KEYFRAMES_D_DASHED: Kind = Kind {
    id: "keyframes.d_dashed",
    unit: Unit::Place,
    rule: "A `path` keys its `d` or its dashes, not both, and a `path` whose `d` is keyed draws its stroke whole: a dashed stroke's dashes, written by `stroke-dasharray` or keyed, are measured along the resting `d` when the file compiles, so they would not fit the path as it changes shape.",
    fix: "Key the `path`'s `d` or its dashes, not both: remove `stroke-dasharray` and any keyed `stroke-dashoffset` from the `path`, or draw the dashes as a second `path` whose `d` is not keyed.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes wave\n  from d=\"M2 12 Q12 4 22 12\"\n  to d=\"M2 12 Q12 20 22 12\"\n",
            "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M2 12 Q12 4 22 12\" fill=\"none\" stroke=#16a34a stroke-width=2 stroke-dasharray=\"2 2\" animation=\"wave 1s infinite alternate\"\n"
        )),
        "\"wave 1s infinite alternate\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes wave\n  from d=\"M2 12 Q12 4 22 12\"\n  to d=\"M2 12 Q12 20 22 12\"\n",
        "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M2 12 Q12 4 22 12\" fill=\"none\" stroke=#16a34a stroke-width=2 animation=\"wave 1s infinite alternate\"\n"
    )),
};
