#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 36;
pub(crate) const WRITTEN: &[&str] = &["SvgPadding", "SvgUnsized", "SvgNoViewBox"];

/// An `svg`'s `width` or `height` the compiler cannot work out to a
/// number of points, as `symbol.size` has them, or an `svg` that writes
/// neither, or one side and no `viewBox` (UNIV-7784; a drawing that
/// follows its box is UNIV-7324).
pub const SVG_SIZE: Kind = Kind {
    id: "svg.size",
    unit: Unit::Place,
    rule: "An `svg` is drawn at a number of points the compiler can work out, such as `width=48`; with one side written the other follows the `viewBox`'s shape, and at least one side is written.",
    fix: "Write the size as a number, a style's number or a `calc()` of numbers, such as `width=48`; for a size that changes as the view runs, write an `svg` under each side of an `if`.",
    wrong: wrong(main!(svg_home!("", "      svg viewBox=\"0 0 24 24\" width=\"50%\"\n        circle cx=12 cy=12 r=10 fill=#f97316\n")), "width=\"50%\"", 0, Stage::Checking),
    right: SVG_RIGHT,
};
