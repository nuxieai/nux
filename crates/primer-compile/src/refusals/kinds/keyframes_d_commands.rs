#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 365;

/// A `path`'s `d` keyed to path data of other commands than its own, or
/// that draws another number of points (UNIV-7802).
pub const KEYFRAMES_D_COMMANDS: Kind = Kind {
    id: "keyframes.d_commands",
    unit: Unit::Place,
    rule: "A `path`'s `d` is keyed between paths of the same commands: each frame's `d` has the letters of the `path`'s own in the same order, absolute or relative alike, and each arc turns through as many quarters of its ellipse, so each point moves to its own place.",
    fix: "Write each frame's `d` with the commands of the `path`'s own. To give one shape a point the other lacks, add it to the other as a line of no length.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes morph\n  from d=\"M4 12 L12 4 L20 12 Z\"\n  to d=\"M4 12 C4 2 20 2 20 12 Z\"\n",
            "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M4 12 L12 4 L20 12 Z\" fill=#16a34a animation=\"morph 1s infinite alternate\"\n"
        )),
        "\"morph 1s infinite alternate\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes morph\n  from d=\"M4 12 L12 4 L20 12 Z\"\n  to d=\"M4 12 L12 2 L20 12 Z\"\n",
        "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M4 12 L12 4 L20 12 Z\" fill=#16a34a animation=\"morph 1s infinite alternate\"\n"
    )),
};
