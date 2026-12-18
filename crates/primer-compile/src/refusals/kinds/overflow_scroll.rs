#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 363;

/// `overflow="scroll"` or `overflow="auto"`, CSS's way to make a box scroll.
pub const OVERFLOW_SCROLL: Kind = Kind {
    id: "overflow.scroll",
    unit: Unit::Place,
    rule: "`overflow` takes `\"visible\"` or `\"hidden\"`; it clips what spills past a box and never scrolls it. Scrolling is the `scroll` element.",
    fix: "Write `overflow=\"hidden\"` to clip without scrolling, or put the content in a `scroll` element with a height to scroll.",
    wrong: wrong(
        main!(svg_home!("", "      column height=200 overflow=\"scroll\"\n        text \"Line\"\n")),
        "\"scroll\"",
        0,
        Stage::Checking
    ),
    right: main!(svg_home!("", "      scroll height=200\n        column\n          text \"Line\"\n")),
};
