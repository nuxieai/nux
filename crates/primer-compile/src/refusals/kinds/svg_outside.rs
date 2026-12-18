#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 29;

/// A part of a drawing written outside any `svg`: refused at its tag
/// (UNIV-7784).
pub const SVG_OUTSIDE: Kind = Kind {
    id: "svg.outside",
    unit: Unit::Place,
    rule: "A drawing's parts, `g`, `path`, `circle`, `ellipse`, `rect`, `line`, `polyline` and `polygon`, are written inside an `svg`, whose `viewBox` gives the numbers they are drawn in.",
    fix: "Put the part inside an `svg` with a `viewBox`, as `svg viewBox=\"0 0 24 24\" width=24` with the part indented under it; to show an icon by its name, write `symbol \"close\"`.",
    wrong: wrong(main!(svg_home!("", "      circle cx=12 cy=12 r=10 fill=#f97316\n")), "circle", 0, Stage::Checking),
    right: SVG_RIGHT,
};
