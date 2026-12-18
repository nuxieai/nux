#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 34;
pub(crate) const WRITTEN: &[&str] = &["SvgStretchedStroke"];

/// A length, color, `points`, opacity, transform or keyword a part does
/// not read (UNIV-7784).
pub const SVG_VALUE: Kind = Kind {
    id: "svg.value",
    unit: Unit::Place,
    rule: "A part's lengths are numbers of the `viewBox`'s units, written bare or in `px`, or a percent of the `viewBox`; a color is a token of the theme, `#` and hex, a CSS color name, `rgb()`, `hsl()`, `currentColor` or `none`; `points` is pairs of numbers; an opacity is from 0 to 1; and each keyword is one SVG reads.",
    fix: "Write a number of the `viewBox`'s units, such as `r=10`, or a value the attribute reads.",
    wrong: wrong(main!(svg_home!("", "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=\"1em\" fill=#f97316\n")), "\"1em\"", 0, Stage::Checking),
    right: SVG_RIGHT,
};
