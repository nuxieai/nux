#[allow(unused_imports)]
use super::super::{Example, File, Kind, Mark, Stage, Unit};
#[allow(unused_imports)]
use super::super::helpers::*;

pub(crate) const ORDER: u32 = 282;
pub(crate) const WRITTEN: &[&str] = &["TagInsideBeneath", "TagInsideHolds", "TagInsideSide"];

/// A tag a library brings in that stands where its library does not say
/// it does: one with `inside=` not directly beneath a tag it names, or a
/// line beneath a tag that is no tag whose `inside=` names it, or a tag
/// on a side of an `if` or a `match`. Refused at the tag, or at the line
/// beneath it.
pub const TAG_INSIDE: Kind = Kind {
    id: "tag.inside",
    unit: Unit::Place,
    rule: "A tag a library brings in stands where its library says, directly beneath the tags it names, outside any `if` or `match`, and holds only the tags its library declares inside it.",
    fix: "Move it beneath a tag it stands in, as its library declares; `nux explain` and the tag's name says where.",
    wrong: wrong(main!(tag_home!("use text-motion, text-range from \"nux/text\"\n", "      text-motion target=\"hello\" y=12 opacity=0\n      text-range unit=\"word\" offset=0.5\n")), "text-range", 1, Stage::Checking),
    right: TAG_RIGHT,
};
