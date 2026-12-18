#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 284;
pub(crate) const WRITTEN: &[&str] = &["TagMissing"];

/// A tag a library brings in that is not given an attribute its library
/// declares as not optional, refused at the tag.
pub const TAG_MISSING: Kind = Kind {
    id: "tag.missing",
    unit: Unit::Place,
    rule: "A tag a library brings in is given each attribute its library declares that is not optional.",
    fix: "Give the tag the attribute, as its library declares it.",
    wrong: wrong(main!(tag_home!("use text-motion, text-range from \"nux/text\"\n", "      text-motion target=\"hello\" y=12 opacity=0\n        text-range offset=0.5\n")), "text-range", 1, Stage::Checking),
    right: TAG_RIGHT,
};
