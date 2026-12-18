#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 35;
pub(crate) const WRITTEN: &[&str] = &["SvgTwoTones", "SvgIfInside", "SvgTitleWords"];

/// A value of a drawing worked out as the view runs, a paint that is one
/// color in light and another in dark, or an `if`, a `for` or a `match`
/// inside an `svg` (UNIV-7784).
pub const SVG_NOT_WRITTEN_OUT: Kind = Kind {
    id: "svg.not_written_out",
    unit: Unit::Place,
    rule: "A drawing is drawn when the file compiles: every value of its parts, its `viewBox` and its `preserveAspectRatio` is written out, and a part's paint is one color in light and in dark.",
    fix: "Write the value out; for a drawing that changes as the view runs, write an `svg` under each side of an `if`; for a color that follows the view, write `fill=\"currentColor\"` on the part and give the `svg` that `color`, and for two such colors, draw each in an `svg` of its own, the two in a `stack`.",
    wrong: wrong(main!(svg_home!("  state size = 10\n", "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=size fill=#f97316\n")), "size", 1, Stage::Checking),
    right: main!(svg_home!("  state size = 10\n", "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=10 fill=#f97316\n")),
};
