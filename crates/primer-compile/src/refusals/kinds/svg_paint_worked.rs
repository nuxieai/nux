#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 41;
pub(crate) const WRITTEN: &[&str] = &["SvgPaintWorked"];

pub const SVG_PAINT_WORKED: Kind = Kind {
    id: "svg.paint_worked",
    unit: Unit::Place,
    rule: "A part's keyed paint (`fill`, `stroke`, `stroke-width`) is written in the frame as the value itself: a color, a theme token, or a number. A part's `rotate`, `scale` and `translate` may be worked out.",
    fix: "Write the value itself, as `fill=#16a34a` or `stroke-width=2`, with the color or number the function gives.",
    wrong: wrong(
        main!(svg_keyed!(
            "fn leaf(): string = \"#16a34a\"\n\nkeyframes glow\n  from fill=#ffffff\n  to fill=leaf()\n",
            "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=8 fill=#ffffff animation=\"glow 1s infinite alternate\"\n"
        )),
        "leaf()",
        1,
        Stage::Checking
    ),
    right: main!(svg_keyed!(
        "keyframes glow\n  from fill=#ffffff\n  to fill=#16a34a\n",
        "      svg viewBox=\"0 0 24 24\" width=24\n        circle cx=12 cy=12 r=8 fill=#ffffff animation=\"glow 1s infinite alternate\"\n"
    )),
};
