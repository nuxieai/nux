#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 33;

/// A `path`'s `d` that SVG does not read, refused at the place it stops
/// reading (UNIV-7784).
pub const SVG_PATH_DATA: Kind = Kind {
    id: "svg.path_data",
    unit: Unit::Place,
    rule: "A `path`'s `d` is SVG's path data in quotes: each command letter, `M`, `L`, `H`, `V`, `C`, `S`, `Q`, `T`, `A` or `Z`, followed by its numbers, upper case for a point of the drawing and lower case for one from the last point.",
    fix: "Write the commands from the place the refusal names as SVG reads them, as `d=\"M4 12 L20 12\"`.",
    wrong: wrong(main!(svg_home!("", "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M4 12 X20 12\" stroke=#f97316\n")), "X20", 0, Stage::Checking),
    right: main!(svg_home!("", "      svg viewBox=\"0 0 24 24\" width=24\n        path d=\"M4 12 L20 12\" stroke=#f97316\n")),
};
