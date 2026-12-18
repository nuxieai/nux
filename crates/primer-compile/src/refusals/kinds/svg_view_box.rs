#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 32;

/// An `svg`'s `viewBox` that is not four numbers with a width and height
/// above 0 (UNIV-7784).
pub const SVG_VIEW_BOX: Kind = Kind {
    id: "svg.view_box",
    unit: Unit::Place,
    rule: "An `svg`'s `viewBox` is four numbers in quotes, its left, top, width and height, the width and height above 0: the numbers its parts are drawn in.",
    fix: "Write the drawing's four numbers, as `viewBox=\"0 0 24 24\"`.",
    wrong: wrong(main!(svg_home!("", "      svg viewBox=\"0 0 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#f97316\n")), "\"0 0 24\"", 0, Stage::Checking),
    right: SVG_RIGHT,
};
