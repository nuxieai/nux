#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 39;

pub const KEYFRAMES_DASH_NOT_KEYABLE: Kind = Kind {
    id: "keyframes.dash_not_keyable",
    unit: Unit::Place,
    rule: "A keyed `stroke-dasharray` or `stroke-dashoffset` draws one line on from its start: at every frame one dash and one gap, the offset from 0 to the dash's length, the gap reaching past the line's end.",
    fix: "Write `stroke-dasharray` as one length at least the line's, and key `stroke-dashoffset` from it to 0, as `from stroke-dashoffset=24` and `to stroke-dashoffset=0`. Draw each line as a part of its own.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes draw\n  from stroke-dashoffset=24\n  to stroke-dashoffset=0\n",
            "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M5 12 L10 17 L19 7 M5 21 L19 21\" fill=\"none\" stroke=#16a34a stroke-width=2 stroke-dasharray=24 animation=\"draw 600ms ease-out\"\n"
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
