#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 37;

/// A property an `animation=` keys that its element does not take: a
/// box's look on a part of a drawing, or a part's paint or move on a box
/// (UNIV-7827).
pub const SVG_PART_PROPERTY: Kind = Kind {
    id: "svg.part_property",
    unit: Unit::Place,
    rule: "A part of an `svg` is keyed by SVG's names, as `opacity`, `fill`, `stroke-width`, `stroke-dashoffset`, `rotate` and a `path`'s `d`; a box of the view by the look's. A part's paint is `fill`, `stroke` and `stroke-width`, and a box's is `background-color`, `border-color` and `border-width`.",
    fix: "Key the property the element takes, in a block of its own if another element plays this one; the refusal names it.",
    wrong: wrong(
        main!(svg_keyed!(
            "keyframes glow\n  0% background-color=#f97316\n  100% background-color=#16a34a\n",
            "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#f97316 animation=\"glow 1s infinite\"\n"
        )),
        "\"glow 1s infinite\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes glow\n  0% fill=#f97316\n  100% fill=#16a34a\n",
        "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#f97316 animation=\"glow 1s infinite\"\n"
    )),
};
