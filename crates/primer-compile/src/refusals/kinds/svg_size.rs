#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 36;
pub(crate) const WRITTEN: &[&str] = &["SvgUnsized", "SvgNoViewBox"];

/// An `svg` that writes no sizing attributes at all (`SvgUnsized`), or omits
/// `viewBox` without giving both fixed point `width` and `height`
/// (`SvgNoViewBox`). Responsive sizing with a `viewBox` (such as `%`, `flex`,
/// or bound expressions) fits at runtime via `ViewBoxFit` (UNIV-7324).
pub const SVG_SIZE: Kind = Kind {
    id: "svg.size",
    unit: Unit::Place,
    rule: "An `svg` needs either a `viewBox` with a sizing attribute (such as `width=48`, `width=\"100%\" height=\"100%\"`, or `flex=1`) or both fixed point `width` and `height`.",
    fix: "Add a `viewBox` (such as `viewBox=\"0 0 24 24\"`) with a size (`width=48`, `width=\"100%\" height=\"100%\"`, or `flex=1`), or write both `width` and `height` as point numbers.",
    wrong: wrong(main!(svg_home!("", "      svg width=24\n        circle cx=12 cy=12 r=10 fill=#f97316\n")), "svg", 0, Stage::Checking),
    right: SVG_RIGHT,
};
