#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 361;

/// `visibility="collapse"`, CSS's way to take an element out of the
/// layout.
pub const VISIBILITY_COLLAPSE: Kind = Kind {
    id: "visibility.collapse",
    unit: Unit::Place,
    rule: "`visibility` is `visible` or `hidden`; a hidden element keeps its place and is not drawn, tapped or read. An element that leaves the layout, so the elements around it close up, is written inside an `if`.",
    fix: "Write `visibility=\"hidden\"` to keep its place, or put the element inside an `if` to take it out of the layout.",
    wrong: wrong(main!(svg_home!("", "      text \"Save 40%\" visibility=\"collapse\"\n")), "\"collapse\"", 0, Stage::Checking),
    right: main!(svg_home!("", "      text \"Save 40%\" visibility=\"hidden\"\n")),
};
