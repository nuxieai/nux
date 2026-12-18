#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 40;

pub const KEYFRAMES_DASH_STROKE_KEYED: Kind = Kind {
    id: "keyframes.dash_stroke_keyed",
    unit: Unit::Place,
    rule: "A keyed `stroke-dasharray` or `stroke-dashoffset` dashes the stroke a part draws as written: its `stroke` a color and its `stroke-width` above 0, not a stroke a key brings in.",
    fix: "Write the stroke on the part, as `stroke=#16a34a` and `stroke-width=2`, and key the dashes alone, from `stroke-dashoffset` at the dash's length, where the line has not yet started.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes draw\n  from stroke=\"none\" stroke-dashoffset=24\n  to stroke=#16a34a stroke-dashoffset=0\n",
            "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M5 12 L10 17 L19 7\" fill=\"none\" stroke=\"none\" stroke-width=2 stroke-dasharray=24 animation=\"draw 600ms ease-out\"\n"
        )),
        "\"draw 600ms ease-out\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes draw\n  from stroke-dashoffset=24\n  to stroke-dashoffset=0\n",
        "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M5 12 L10 17 L19 7\" fill=\"none\" stroke=#16a34a stroke-width=2 stroke-dasharray=24 animation=\"draw 600ms ease-out\"\n"
    )),
};
