#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 30;
pub(crate) const WRITTEN: &[&str] = &["SvgTagText", "SvgTagImage", "SvgTagReuse", "SvgTagMotion", "SvgTagPaint", "SvgTagCut", "SvgTagMarker", "SvgTagFilter", "SvgTagStyle", "SvgTagBeside"];

/// A tag inside an `svg` or a `g` that is no part of a drawing, nor a
/// `title` or a `desc` (UNIV-7784).
pub const SVG_TAG: Kind = Kind {
    id: "svg.tag",
    unit: Unit::Place,
    rule: "An `svg` and a `g` hold `g`, `path`, `circle`, `ellipse`, `rect`, `line`, `polyline` and `polygon`, which draw, and `title` and `desc`, which are read and not drawn.",
    fix: "Write the drawing with those tags; the refusal of each other tag says what to write in its place.",
    wrong: wrong(main!(svg_home!("", "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#f97316\n        stop\n")), "stop", 0, Stage::Checking),
    right: SVG_RIGHT,
};
