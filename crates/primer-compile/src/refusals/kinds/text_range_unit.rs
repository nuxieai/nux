#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 287;

/// A `text-range`'s `unit=` that is none of the units it counts by,
/// refused at the value, with the unit spelled near it when there is one.
pub const TEXT_RANGE_UNIT: Kind = Kind {
    id: "text-range.unit",
    unit: Unit::Place,
    rule: "A `text-range`'s `unit=` is what it counts the words of its `text` by: `\"word\"`, `\"letter\"`, `\"letter-no-spaces\"` or `\"line\"`. A space is a letter; `\"letter-no-spaces\"` skips the spaces.",
    fix: "Write one of the units in quotes, such as `unit=\"word\"`.",
    wrong: wrong(main!(tag_home!("use text-motion, text-range from \"nux/text\"\n", "      text-motion target=\"hello\" y=12 opacity=0\n        text-range unit=\"words\" offset=0.5\n")), "\"words\"", 0, Stage::Checking),
    right: TAG_RIGHT,
};
