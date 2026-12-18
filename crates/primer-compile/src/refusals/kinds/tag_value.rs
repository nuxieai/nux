#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 285;

/// A setting of a tag a library brings in not written out as its library
/// declares it: a number that is not written out, or quoted text where a
/// number goes. Refused at the value.
pub const TAG_VALUE: Kind = Kind {
    id: "tag.value",
    unit: Unit::Place,
    rule: "A setting of a tag a library brings in is written out as its library declares it: a number written out for a number, and quoted text for a word.",
    fix: "Write the value out as the tag's library declares it, such as `offset=0.5`; `nux explain` and the tag's name gives each attribute's type.",
    wrong: wrong(main!(tag_home!("use text-motion, text-range from \"nux/text\"\n", "      text-motion target=\"hello\" y=\"12px\" opacity=0\n        text-range unit=\"word\" offset=0.5\n")), "\"12px\"", 0, Stage::Checking),
    right: TAG_RIGHT,
};
