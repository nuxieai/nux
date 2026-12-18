#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 366;

/// `d` keyed on an element that is not a `path` (UNIV-7802).
pub const KEYFRAMES_D_ON_SHAPE: Kind = Kind {
    id: "keyframes.d_on_shape",
    unit: Unit::Place,
    rule: "A frame's `d` keys a `path`'s path data, and only a `path` has one: a `circle`, a `rect`, a `g`, an `svg` and a box are keyed by their other properties.",
    fix: "Draw the part as a `path` whose `d` draws the same shape, and key that `path`'s `d`. To grow or move a shape, key its `scale` or `translate` instead.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes swell\n  from d=\"M4 4 H20 V20 H4 Z\"\n  to d=\"M2 2 H22 V22 H2 Z\"\n",
            "      svg viewBox=\"0 0 24 24\" width=24\n        rect x=4 y=4 width=16 height=16 fill=#16a34a animation=\"swell 1s infinite alternate\"\n"
        )),
        "\"swell 1s infinite alternate\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes swell\n  from d=\"M4 4 H20 V20 H4 Z\"\n  to d=\"M2 2 H22 V22 H2 Z\"\n",
        "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M4 4 H20 V20 H4 Z\" fill=#16a34a animation=\"swell 1s infinite alternate\"\n"
    )),
};
